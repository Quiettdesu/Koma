//! Caché en memoria de texturas de páginas y portadas.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};

use eframe::egui::{
    Color32, ColorImage, Context, Painter, Pos2, Rect, TextureFilter, TextureHandle, TextureOptions,
};
use image::RgbaImage;

use crate::core::cache::DiskCache;
use crate::core::models::LibraryItem;
use crate::core::storage::path_from_storage;
use crate::core::workers::BgPool;
use crate::reader::epub::EpubDoc;
use crate::reader::page_image::PageTiles;
use crate::reader::source::{PageSource, file_stamp};

/// Altura máxima de cada tile de textura. Las tiras muy altas se dividen para
/// no superar el límite de textura de la GPU (`max_texture_side`).
pub const PAGE_TILE_HEIGHT: usize = 4096;

/// Límite blando de páginas en caché. Por encima de este valor se expulsan
/// las páginas más lejanas a la ventana visible.
const DEFAULT_SOFT_LIMIT_PAGES: usize = 28;

/// Límite blando de memoria de texturas, mipmaps incluidos (160 MiB).
const DEFAULT_SOFT_LIMIT_BYTES: usize = 160 * 1024 * 1024;

/// Radio (en páginas) alrededor de la ventana visible que nunca se expulsa.
///
/// La visible y una a cada lado: más, con páginas grandes, no entra en el límite.
pub const PROTECTED_RADIUS: usize = 1;

/// Altura máxima de una miniatura de portada (relación 2:3).
const COVER_MAX_EDGE: u32 = 480;
/// Portadas locales en caché (96 × 320×480×4 ≈ 59 MiB como máximo).
pub const DEFAULT_COVER_CAPACITY: usize = 96;
/// Caché en disco de portadas locales: 64 MiB totales, 2 MiB por miniatura.
pub const COVER_DISK_CACHE_BYTES: u64 = 64 * 1024 * 1024;
pub const COVER_DISK_ENTRY_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Debug, Clone, Copy)]
pub struct CachePolicy {
    pub soft_limit_pages: usize,
    pub soft_limit_bytes: usize,
    pub protected_radius: usize,
}

impl Default for CachePolicy {
    fn default() -> Self {
        Self {
            soft_limit_pages: DEFAULT_SOFT_LIMIT_PAGES,
            soft_limit_bytes: DEFAULT_SOFT_LIMIT_BYTES,
            protected_radius: PROTECTED_RADIUS,
        }
    }
}

struct CachedPage {
    tiles: Vec<TextureHandle>,
    tile_heights: Vec<usize>,
    image_height: usize,
    bytes: usize,
    /// Como en [`crate::reader::page_image::PageImage::target`].
    target: Option<u32>,
    last_used: u64,
}

impl CachedPage {
    /// Tiles que cubren la parte `uv` de la página: dónde se pinta cada uno
    /// dentro de `rect` y qué trozo de su textura usa.
    fn slices(&self, rect: Rect, uv: Rect) -> impl Iterator<Item = (&TextureHandle, Rect, Rect)> {
        let total = self.image_height.max(1) as f32;
        let mut end = 0;
        self.tiles
            .iter()
            .zip(&self.tile_heights)
            .filter_map(move |(tile, &height)| {
                let (first, last) = (end as f32 / total, (end + height) as f32 / total);
                end += height;
                let (top, bottom) = (first.max(uv.min.y), last.min(uv.max.y));
                if bottom <= top {
                    return None;
                }
                let y = |at: f32| rect.min.y + (at - uv.min.y) / uv.height() * rect.height();
                let v = |at: f32| (at - first) / (last - first);
                Some((
                    tile,
                    Rect::from_min_max(
                        Pos2::new(rect.min.x, y(top)),
                        Pos2::new(rect.max.x, y(bottom)),
                    ),
                    Rect::from_min_max(Pos2::new(uv.min.x, v(top)), Pos2::new(uv.max.x, v(bottom))),
                ))
            })
    }
}

#[derive(Debug, Clone, Copy)]
struct EvictionCandidate {
    page: usize,
    last_used: u64,
}

/// Caché de texturas de páginas ya cargadas.
pub struct PageCache {
    entries: HashMap<usize, CachedPage>,
    policy: CachePolicy,
    clock: u64,
    next_texture_id: u64,
}

impl Default for PageCache {
    fn default() -> Self {
        Self::new(CachePolicy::default())
    }
}

impl PageCache {
    pub fn new(policy: CachePolicy) -> Self {
        Self {
            entries: HashMap::new(),
            policy,
            clock: 0,
            next_texture_id: 0,
        }
    }

    pub fn contains(&self, page: usize) -> bool {
        self.entries.contains_key(&page)
    }

    /// Falta la página, o se hizo para otro ancho. Mientras llega la nueva
    /// se sigue mostrando la anterior.
    pub fn needs(&self, page: usize, width: u32) -> bool {
        match self.entries.get(&page) {
            Some(entry) => entry.target.is_some_and(|target| target != width),
            None => true,
        }
    }

    fn bytes_used(&self) -> usize {
        self.entries.values().map(|entry| entry.bytes).sum()
    }

    /// Sube una imagen RGBA a la GPU, dividiéndola en tiles verticales.
    ///
    /// Si la imagen es más ancha que `max_texture_side`, se reduce de forma
    /// uniforme (conservando aspecto) antes de subirla.
    pub fn insert_page(
        &mut self,
        ctx: &Context,
        page: usize,
        image: PageTiles,
        target: Option<u32>,
    ) {
        let PageTiles {
            width,
            height,
            tiles: images,
        } = image;
        if images.is_empty() {
            return;
        }

        let mut tiles = Vec::new();
        let mut tile_heights = Vec::new();
        for tile_image in images {
            self.next_texture_id += 1;
            let name = format!(
                "koma-page-{page}-tile-{}-{}",
                tiles.len(),
                self.next_texture_id
            );
            // Mipmaps: sin ellos, reducir mucho una página deja trazos dentados.
            let options = TextureOptions {
                mipmap_mode: Some(TextureFilter::Linear),
                ..TextureOptions::LINEAR
            };
            tile_heights.push(tile_image.height());
            tiles.push(ctx.load_texture(name, tile_image, options));
        }

        self.clock += 1;
        // Los mipmaps suman un tercio.
        let bytes = width.saturating_mul(height).saturating_mul(4) / 3 * 4;
        self.entries.insert(
            page,
            CachedPage {
                tiles,
                tile_heights,
                image_height: height,
                bytes,
                target,
                last_used: self.clock,
            },
        );
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Pinta en `rect` la parte `uv` (0..1) de una página, teñida con `tint`.
    ///
    /// Devuelve `false` si la página no está en caché.
    pub fn draw_page(
        &self,
        painter: &Painter,
        page: usize,
        rect: Rect,
        uv: Rect,
        tint: Color32,
    ) -> bool {
        let Some(entry) = self.entries.get(&page) else {
            return false;
        };
        if entry.tiles.is_empty() || rect.height() <= 0.0 {
            return false;
        }
        for (tile, rect, uv) in entry.slices(rect, uv) {
            painter.image(tile.id(), rect, uv, tint);
        }
        true
    }

    /// Expulsa páginas fuera de la ventana protegida si se superan los límites.
    ///
    /// Nunca expulsa páginas dentro de `[visible_first - radio, visible_last + radio]`,
    /// aunque eso implique superar temporalmente el límite blando.
    pub fn evict(&mut self, visible_first: usize, visible_last: usize) -> Vec<usize> {
        let visible_first = visible_first.min(visible_last);
        let visible_last = visible_last.max(visible_first);
        let protected_start = visible_first.saturating_sub(self.policy.protected_radius);
        let protected_end = visible_last.saturating_add(self.policy.protected_radius);
        let center_twice = visible_first.saturating_add(visible_last);
        let mut removed = Vec::new();

        loop {
            let total_pages = self.entries.len();
            let total_bytes = self.bytes_used();
            if total_pages <= self.policy.soft_limit_pages
                && total_bytes <= self.policy.soft_limit_bytes
            {
                break;
            }

            let candidates: Vec<EvictionCandidate> = self
                .entries
                .iter()
                .map(|(&page, entry)| EvictionCandidate {
                    page,
                    last_used: entry.last_used,
                })
                .collect();

            let Some(victim) =
                pick_victim(&candidates, protected_start, protected_end, center_twice)
            else {
                break;
            };

            if self.entries.remove(&victim).is_some() {
                removed.push(victim);
            }
        }

        removed
    }
}

/// Elige la página a expulsar: la más lejana al centro de la ventana visible
/// y, en empate, la usada hace más tiempo. Nunca elige páginas protegidas.
fn pick_victim(
    candidates: &[EvictionCandidate],
    protected_start: usize,
    protected_end: usize,
    center_twice: usize,
) -> Option<usize> {
    candidates
        .iter()
        .filter(|candidate| candidate.page < protected_start || candidate.page > protected_end)
        .max_by_key(|candidate| {
            let doubled_page = candidate.page.saturating_mul(2) as isize;
            let distance = (doubled_page - center_twice as isize).unsigned_abs();
            (
                distance,
                Reverse(candidate.last_used),
                Reverse(candidate.page),
            )
        })
        .map(|candidate| candidate.page)
}

/// Resultado de intentar cargar una portada.
pub enum CoverState {
    Ready(TextureHandle),
    Failed(String),
}

struct CoverEntry {
    /// `None` mientras se prepara en otro hilo.
    state: Option<CoverState>,
    last_used: u64,
}

/// Caché LRU de miniaturas de portada para la vista de Biblioteca, con
/// respaldo opcional en disco para evitar recodificar la primera página en
/// cada arranque.
pub struct CoverCache {
    entries: HashMap<String, CoverEntry>,
    capacity: usize,
    clock: u64,
    disk: Option<Arc<DiskCache>>,
    pool: BgPool,
    tx: Sender<CoverResult>,
    rx: Receiver<CoverResult>,
}

type CoverResult = (String, Result<RgbaImage, String>);

impl Default for CoverCache {
    fn default() -> Self {
        Self::new(DEFAULT_COVER_CAPACITY)
    }
}

impl CoverCache {
    pub fn new(capacity: usize) -> Self {
        Self::with_optional_disk(capacity, None)
    }

    pub fn with_disk(capacity: usize, disk: Arc<DiskCache>) -> Self {
        Self::with_optional_disk(capacity, Some(disk))
    }

    fn with_optional_disk(capacity: usize, disk: Option<Arc<DiskCache>>) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            pool: BgPool::new(2, "covers"),
            tx,
            rx,
            entries: HashMap::new(),
            capacity: capacity.max(1),
            clock: 0,
            disk,
        }
    }

    pub fn contains(&self, id: &str) -> bool {
        self.entries.contains_key(id)
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Pide la portada de un ítem; llega con [`CoverCache::poll`].
    pub fn load(&mut self, ctx: &Context, item: &LibraryItem) {
        self.clock += 1;
        self.entries.insert(
            item.id.clone(),
            CoverEntry {
                state: None,
                last_used: self.clock,
            },
        );
        let max_side = ctx.input(|input| input.max_texture_side).max(3) as u32;
        let disk = self.disk.clone();
        let (item, tx, ctx) = (item.clone(), self.tx.clone(), ctx.clone());
        self.pool.spawn(move || {
            let cover = make_cover(&item, disk.as_deref(), max_side);
            let _ = tx.send((item.id, cover));
            ctx.request_repaint();
        });

        while self.entries.len() > self.capacity {
            let Some(oldest_id) = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.last_used)
                .map(|(id, _)| id.clone())
            else {
                break;
            };
            self.entries.remove(&oldest_id);
        }
    }

    /// Sube como texturas las portadas que ya estén listas.
    pub fn poll(&mut self, ctx: &Context) {
        while let Ok((id, cover)) = self.rx.try_recv() {
            if let Some(entry) = self.entries.get_mut(&id) {
                entry.state = Some(match cover {
                    Ok(image) => CoverState::Ready(ctx.load_texture(
                        format!("koma-cover-{id}"),
                        ColorImage::from_rgba_unmultiplied(
                            [image.width() as usize, image.height() as usize],
                            image.as_raw(),
                        ),
                        TextureOptions::LINEAR,
                    )),
                    Err(error) => CoverState::Failed(error),
                });
            }
        }
    }

    /// Obtiene una portada cacheada actualizando su marca de uso.
    pub fn get(&mut self, id: &str) -> Option<&CoverState> {
        self.clock += 1;
        let clock = self.clock;
        let entry = self.entries.get_mut(id)?;
        entry.last_used = clock;
        entry.state.as_ref()
    }
}

/// Recorta al centro una imagen RGBA a la relación `ratio_w:ratio_h`.
fn crop_center_to_ratio(image: &RgbaImage, ratio_w: u32, ratio_h: u32) -> RgbaImage {
    let (width, height) = image.dimensions();
    if width == 0 || height == 0 {
        return image.clone();
    }
    let target_width = (ratio_w as f64 / ratio_h as f64) * height as f64;
    let (crop_w, crop_h) = if target_width <= width as f64 {
        ((target_width.round() as u32).max(1), height)
    } else {
        (
            width,
            ((width as f64 * ratio_h as f64 / ratio_w as f64).round() as u32).max(1),
        )
    };
    let x = (width - crop_w) / 2;
    let y = (height - crop_h) / 2;
    image::imageops::crop_imm(image, x, y, crop_w, crop_h).to_image()
}

/// Arma la miniatura 2:3 de una portada, recortada al centro (sin distorsión
/// ni franjas). Se usa en Biblioteca e Historial; corre fuera de la interfaz.
fn make_cover(
    item: &LibraryItem,
    disk: Option<&DiskCache>,
    max_side: u32,
) -> Result<RgbaImage, String> {
    let path = path_from_storage(&item.path);
    // Un EPUB no tiene páginas, solo portada.
    let source = if item.is_epub() {
        None
    } else {
        Some(PageSource::open(item)?)
    };
    let cache_key = match &source {
        Some(source) => source.cover_cache_key(item),
        None => format!("epub:{}:{}", item.id, file_stamp(&path)),
    };
    if let Some(disk) = disk
        && let Some(bytes) = disk.get(&cache_key)
    {
        match decode_cached_cover(&bytes) {
            Some(thumbnail) => return Ok(fit_cover(thumbnail, max_side)),
            None => disk.remove(&cache_key),
        }
    }

    let rgba = match &source {
        Some(source) => source.cover_rgba()?,
        None => EpubDoc::open(&path)?.cover_rgba()?,
    };
    if rgba.width() == 0 || rgba.height() == 0 {
        return Err("portada vacía".to_owned());
    }
    let target_height = COVER_MAX_EDGE.min(max_side).max(3);
    let target_width = ((u64::from(target_height) * 2 + 1) / 3).max(1) as u32;
    let cropped = crop_center_to_ratio(&rgba, 2, 3);
    let thumbnail = image::imageops::thumbnail(&cropped, target_width, target_height);
    if thumbnail.width() == 0 || thumbnail.height() == 0 {
        return Err("portada vacía".to_owned());
    }
    if let Some(disk) = disk {
        let bytes = encode_cached_cover(&thumbnail);
        disk.put(&cache_key, &bytes);
    }
    Ok(fit_cover(thumbnail, max_side))
}

fn fit_cover(mut thumbnail: RgbaImage, max_side: u32) -> RgbaImage {
    if thumbnail.width() > max_side || thumbnail.height() > max_side {
        let scale =
            (max_side as f32 / thumbnail.width().max(thumbnail.height()) as f32).clamp(0.01, 1.0);
        let width = ((thumbnail.width() as f32 * scale).round() as u32).max(1);
        let height = ((thumbnail.height() as f32 * scale).round() as u32).max(1);
        thumbnail = image::imageops::thumbnail(&thumbnail, width, height);
    }
    thumbnail
}

/// Formato de disco: ancho u32 LE, alto u32 LE y píxeles RGBA sin comprimir.
fn encode_cached_cover(image: &RgbaImage) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(8 + image.as_raw().len());
    bytes.extend_from_slice(&image.width().to_le_bytes());
    bytes.extend_from_slice(&image.height().to_le_bytes());
    bytes.extend_from_slice(image.as_raw());
    bytes
}

fn decode_cached_cover(bytes: &[u8]) -> Option<RgbaImage> {
    if bytes.len() < 8 {
        return None;
    }
    let width = u32::from_le_bytes(bytes[0..4].try_into().ok()?);
    let height = u32::from_le_bytes(bytes[4..8].try_into().ok()?);
    let pixels = width.checked_mul(height)?.checked_mul(4)? as usize;
    if width == 0 || height == 0 || bytes.len() != 8 + pixels {
        return None;
    }
    RgbaImage::from_raw(width, height, bytes[8..].to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tiles(ctx: &Context, image: RgbaImage) -> PageTiles {
        PageTiles::new(image, ctx.input(|input| input.max_texture_side))
    }
    use eframe::egui;
    use std::fs;

    fn candidate(page: usize, last_used: u64) -> EvictionCandidate {
        EvictionCandidate { page, last_used }
    }

    #[test]
    fn victim_is_never_inside_protected_window() {
        let candidates: Vec<_> = (0..40).map(|page| candidate(page, page as u64)).collect();
        // Visible = 20 → protegidas [19, 21].
        let protected_start = 20 - PROTECTED_RADIUS;
        let protected_end = 20 + PROTECTED_RADIUS;
        assert_eq!(protected_end - protected_start + 1, 3);

        let victim = pick_victim(&candidates, protected_start, protected_end, 40).unwrap();
        assert_eq!(victim, 0, "debe expulsar la página más lejana");

        let only_protected: Vec<_> = (protected_start..=protected_end)
            .map(|page| candidate(page, page as u64))
            .collect();
        assert_eq!(
            pick_victim(&only_protected, protected_start, protected_end, 40),
            None
        );
    }

    #[test]
    fn victim_tie_breaks_by_least_recently_used() {
        // Visible = 20 (centro * 2 = 40). Páginas 17 y 23 están a igual distancia.
        let candidates = vec![candidate(17, 50), candidate(23, 10)];
        let victim = pick_victim(&candidates, 13, 27, 40);
        assert_eq!(victim, None, "ambas están protegidas");

        let candidates = vec![candidate(10, 50), candidate(30, 10)];
        let victim = pick_victim(&candidates, 13, 27, 40);
        assert_eq!(victim, Some(30));
    }

    #[test]
    fn local_cover_crop_is_centered_two_by_three() {
        let wide = RgbaImage::from_pixel(400, 200, image::Rgba([1, 2, 3, 255]));
        let cropped = crop_center_to_ratio(&wide, 2, 3);
        assert_eq!(cropped.dimensions(), (133, 200));

        let tall = RgbaImage::from_pixel(200, 400, image::Rgba([1, 2, 3, 255]));
        let cropped = crop_center_to_ratio(&tall, 2, 3);
        assert_eq!(cropped.dimensions(), (200, 300));

        let square = RgbaImage::from_pixel(300, 300, image::Rgba([1, 2, 3, 255]));
        let cropped = crop_center_to_ratio(&square, 2, 3);
        assert_eq!(cropped.dimensions(), (200, 300));
    }

    #[test]
    fn local_cover_is_persisted_in_disk_cache_and_reused() {
        use crate::core::models::ItemType;
        use crate::core::storage::path_to_storage;
        use chrono::Utc;

        let dir = std::env::temp_dir().join(format!(
            "koma-local-cover-cache-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let pages = dir.join("Serie");
        fs::create_dir_all(&pages).unwrap();
        RgbaImage::from_pixel(120, 80, image::Rgba([30, 60, 90, 255]))
            .save(pages.join("1.png"))
            .unwrap();
        let item = LibraryItem {
            id: "local-cover".into(),
            title: "Serie".into(),
            path: path_to_storage(&pages),
            item_type: ItemType::Manga,
            last_chapter: None,
            last_page: 0,
            total_pages: 1,
            updated_at: Utc::now(),
            opened_at: None,
            author: None,
            chapter_permille: 0,
            stamp: None,
        };
        let disk_dir = dir.join("cache");
        let disk = Arc::new(DiskCache::new(disk_dir.clone(), 1024 * 1024, 1024 * 1024));
        let ctx = egui::Context::default();
        let input = || egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                egui::pos2(0.0, 0.0),
                egui::vec2(800.0, 600.0),
            )),
            ..Default::default()
        };

        let wait = |cache: &mut CoverCache| {
            let mut output = ctx.run_ui(input(), |ui| cache.load(ui.ctx(), &item));
            output.textures_delta.clear();
            for _ in 0..500 {
                let mut output = ctx.run_ui(input(), |ui| cache.poll(ui.ctx()));
                output.textures_delta.clear();
                if let Some(state) = cache.get(&item.id) {
                    match state {
                        CoverState::Ready(texture) => return texture.resolution(),
                        CoverState::Failed(error) => panic!("{error}"),
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            panic!("la portada no llegó");
        };

        let mut first = CoverCache::with_disk(4, Arc::clone(&disk));
        wait(&mut first);

        let files: Vec<_> = fs::read_dir(&disk_dir).unwrap().flatten().collect();
        assert_eq!(files.len(), 1, "la miniatura debe quedar en disco");
        let cached = decode_cached_cover(&fs::read(files[0].path()).unwrap()).unwrap();
        assert_eq!(cached.dimensions(), (320, 480));

        // Otra instancia de la caché reutiliza el archivo sin duplicarlo.
        let mut second = CoverCache::with_disk(4, Arc::clone(&disk));
        assert_eq!(wait(&mut second), [320, 480]);
        assert_eq!(fs::read_dir(&disk_dir).unwrap().count(), 1);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn thirty_long_strips_stay_within_the_limit() {
        let ctx = Context::default();
        let mut cache = PageCache::default();
        let strip = RgbaImage::new(800, 10_000);
        let one = 800 * 10_000 * 4 / 3 * 4;
        for page in 0..30 {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                cache.insert_page(ui.ctx(), page, tiles(ui.ctx(), strip.clone()), None);
            });
            output.textures_delta.clear();
            cache.evict(page, page);
            assert!(cache.bytes_used() <= DEFAULT_SOFT_LIMIT_BYTES + 3 * one);
            assert!(cache.contains(page));
        }
        assert!(cache.bytes_used() <= DEFAULT_SOFT_LIMIT_BYTES);
    }

    #[test]
    fn a_page_made_for_another_width_is_needed_again() {
        let ctx = Context::default();
        let mut cache = PageCache::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            cache.insert_page(
                ui.ctx(),
                0,
                tiles(ui.ctx(), RgbaImage::new(8, 8)),
                Some(768),
            );
            cache.insert_page(ui.ctx(), 1, tiles(ui.ctx(), RgbaImage::new(8, 8)), None);
        });
        output.textures_delta.clear();
        assert!(!cache.needs(0, 768));
        assert!(cache.needs(0, 1024));
        assert!(!cache.needs(1, 1024), "la original no tiene más detalle");
        assert!(cache.needs(2, 768));
    }

    #[test]
    fn page_textures_are_tiled_and_wide_pages_are_resized() {
        let ctx = Context::default();
        let mut cache = PageCache::default();
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0))),
            max_texture_side: Some(1024),
            ..Default::default()
        };

        let mut output = ctx.run_ui(input, |ui| {
            // Tira alta: 600x3000 → tiles de 1024, 1024 y 952 px de alto.
            let tall = RgbaImage::from_pixel(600, 3000, image::Rgba([10, 20, 30, 255]));
            let tall = tiles(ui.ctx(), tall);
            cache.insert_page(ui.ctx(), 0, tall, None);

            // Imagen más ancha que el límite: 2048x512 → 1024x256.
            let wide = RgbaImage::from_pixel(2048, 512, image::Rgba([40, 50, 60, 255]));
            let wide = tiles(ui.ctx(), wide);
            cache.insert_page(ui.ctx(), 1, wide, None);
        });
        output.textures_delta.clear();

        let tall = &cache.entries[&0];
        assert_eq!(tall.tiles.len(), 3);
        assert_eq!(tall.tile_heights, vec![1024, 1024, 952]);
        assert_eq!(tall.image_height, 3000);

        // Recortar un 10 % arriba y abajo no deja huecos entre tiles.
        let rect = Rect::from_min_max(Pos2::ZERO, Pos2::new(300.0, 1200.0));
        let uv = Rect::from_min_max(Pos2::new(0.0, 0.1), Pos2::new(1.0, 0.9));
        let slices: Vec<_> = tall.slices(rect, uv).collect();
        assert_eq!(slices.len(), 3);
        assert_eq!(slices[0].1.top(), 0.0);
        assert!((slices[0].2.top() - 300.0 / 1024.0).abs() < 1e-4);
        assert_eq!(slices[0].1.bottom(), slices[1].1.top());
        assert!((slices[2].1.bottom() - 1200.0).abs() < 1e-2);
        assert!((slices[2].2.bottom() - (2700.0 - 2048.0) / 952.0).abs() < 1e-4);
        // Lo que queda fuera del recorte no se pinta.
        let head = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 0.2));
        assert_eq!(tall.slices(rect, head).count(), 1);

        let wide = &cache.entries[&1];
        assert_eq!(wide.tiles.len(), 1);
        assert_eq!(wide.tiles[0].resolution(), [1024, 256]);

        // Con solo dos páginas no se supera ningún límite blando.
        assert!(cache.evict(0, 0).is_empty());
        assert_eq!(cache.entries.len(), 2);
    }
}
