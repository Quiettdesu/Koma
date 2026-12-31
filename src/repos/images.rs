//! Caché de miniaturas remotas (portadas de Explorar/Biblioteca e iconos de
//! extensiones): memoria LRU de texturas + caché en disco de los bytes
//! originales, con cola priorizada (visibles antes que prefetch) y cancelación
//! por época al cambiar de pestaña, búsqueda o filtro.

use std::collections::{HashMap, VecDeque};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use eframe::egui::{ColorImage, Context, TextureHandle, TextureOptions};
use image::RgbaImage;

use crate::core::cache::{DiskCache, cleanup_stale_temp_files};
use crate::reader::source::decode_rgba;
use crate::repos::suwayomi::{get_absolute_bytes, image_client};

/// Tiempo antes de reintentar una miniatura que falló (por ejemplo si el
/// servidor aún estaba arrancando). Evita martillear la red cada frame.
const FAILED_RETRY_DELAY: Duration = Duration::from_secs(10);

/// Prioridad de una petición de imagen. Las visibles siempre se atienden antes
/// que las de prefetch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ImagePriority {
    Prefetch,
    Visible,
}

/// Clave de memoria para portadas 2:3 de un tamaño dado.
pub fn remote_cover_key(url: &str, max_edge: u32) -> String {
    format!("cover:{max_edge}:{url}")
}

/// Clave de memoria para iconos cuadrados de extensiones.
pub fn remote_icon_key(url: &str, max_edge: u32) -> String {
    format!("icon:{max_edge}:{url}")
}

struct ThumbRequest {
    id: u64,
    epoch: u64,
    key: String,
    url: String,
    max_edge: u32,
    /// Si es `Some((w, h))`, recorta al centro con esa relación antes de
    /// redimensionar (portadas verticales 2:3).
    crop_ratio: Option<(u32, u32)>,
}

struct ThumbResult {
    epoch: u64,
    id: u64,
    key: String,
    result: Result<RgbaImage, String>,
}

#[derive(Default)]
struct QueueState {
    high: VecDeque<ThumbRequest>,
    low: VecDeque<ThumbRequest>,
    /// Clave -> (id de petición vigente, prioridad). Permite promover una
    /// petición de prefetch a visible y descartar peticiones obsoletas.
    active: HashMap<String, (u64, ImagePriority)>,
    epoch: u64,
    next_id: u64,
    closed: bool,
}

struct ImageQueue {
    state: Mutex<QueueState>,
    wake: Condvar,
}

impl ImageQueue {
    fn new(epoch: u64) -> Self {
        Self {
            state: Mutex::new(QueueState {
                epoch,
                ..Default::default()
            }),
            wake: Condvar::new(),
        }
    }

    /// Encola o promueve una petición. Devuelve el id vigente si quedó
    /// registrada o `None` si ya existía con igual o mayor prioridad.
    fn enqueue(&self, mut request: ThumbRequest, priority: ImagePriority) -> Option<u64> {
        let mut state = self.state.lock().ok()?;
        if state.closed || request.epoch != state.epoch {
            return None;
        }
        if let Some(&(_, existing_priority)) = state.active.get(&request.key)
            && existing_priority >= priority
        {
            return None;
        }
        state.next_id = state.next_id.wrapping_add(1);
        request.id = state.next_id;
        let id = request.id;
        state
            .active
            .insert(request.key.clone(), (request.id, priority));
        match priority {
            ImagePriority::Visible => state.high.push_back(request),
            ImagePriority::Prefetch => state.low.push_back(request),
        }
        self.wake.notify_one();
        Some(id)
    }

    fn cancel(&self, new_epoch: u64) {
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        state.epoch = new_epoch;
        state.high.clear();
        state.low.clear();
        state.active.clear();
    }

    fn close(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.closed = true;
            self.wake.notify_all();
        }
    }

    /// Espera hasta que haya una petición vigente. Devuelve `None` al cerrar.
    fn pop(&self) -> Option<ThumbRequest> {
        let Ok(mut state) = self.state.lock() else {
            return None;
        };
        loop {
            if state.closed {
                return None;
            }
            let candidate = state.high.pop_front().or_else(|| state.low.pop_front());
            let Some(request) = candidate else {
                state = self.wake.wait(state).ok()?;
                continue;
            };
            // Puede haber quedado obsoleta si fue promovida o cancelada.
            if state.active.get(&request.key).map(|(id, _)| *id) == Some(request.id) {
                return Some(request);
            }
        }
    }

    fn finish(&self, key: &str, id: u64) {
        if let Ok(mut state) = self.state.lock()
            && state.active.get(key).map(|(active_id, _)| *active_id) == Some(id)
        {
            state.active.remove(key);
        }
    }
}

/// Estado visible de una miniatura remota.
pub enum RemoteImageState {
    Ready(TextureHandle),
    Failed(String),
}

struct Entry {
    state: RemoteImageState,
    last_used: u64,
    /// Si el estado es `Failed`, momento a partir del cual se reintenta.
    retry_after: Option<Instant>,
}

/// Caché de miniaturas con hilos propios, LRU en memoria, caché en disco
/// compartida y cola de prioridad cancelable.
pub struct RemoteImageCache {
    entries: HashMap<String, Entry>,
    pending: HashMap<String, (u64, ImagePriority)>,
    capacity: usize,
    clock: u64,
    next_texture: u64,
    epoch: u64,
    queue: Arc<ImageQueue>,
    results: Receiver<ThumbResult>,
}

impl RemoteImageCache {
    pub fn new(capacity: usize, workers: usize, ctx: &Context, disk: Arc<DiskCache>) -> Self {
        cleanup_stale_temp_files(disk.dir());
        let queue = Arc::new(ImageQueue::new(0));
        let (result_tx, result_rx) = mpsc::channel::<ThumbResult>();

        for index in 0..workers.max(1) {
            let queue = Arc::clone(&queue);
            let result_tx: Sender<ThumbResult> = result_tx.clone();
            let disk = Arc::clone(&disk);
            let ctx = ctx.clone();
            let _ = thread::Builder::new()
                .name(format!("koma-image-{index}"))
                .spawn(move || {
                    let http = image_client().ok();
                    while let Some(request) = queue.pop() {
                        let result =
                            match &http {
                                Some(client) => fetch_and_thumbnail_cached(
                                    client,
                                    &disk,
                                    &request.url,
                                    request.max_edge,
                                    request.crop_ratio,
                                ),
                                None => Err("No se pudo inicializar el cliente HTTP de imágenes."
                                    .to_owned()),
                            };
                        queue.finish(&request.key, request.id);
                        let _ = result_tx.send(ThumbResult {
                            epoch: request.epoch,
                            id: request.id,
                            key: request.key,
                            result,
                        });
                        ctx.request_repaint();
                    }
                });
        }

        Self {
            entries: HashMap::new(),
            pending: HashMap::new(),
            capacity: capacity.max(1),
            clock: 0,
            next_texture: 0,
            epoch: 0,
            queue,
            results: result_rx,
        }
    }

    /// Encola una miniatura cuadrada (iconos) con prioridad visible.
    pub fn ensure(&mut self, key: &str, url: &str, max_edge: u32) {
        self.enqueue(key, url, max_edge, None, ImagePriority::Visible);
    }

    /// Encola una portada vertical 2:3 con recorte centrado (prioridad visible).
    pub fn ensure_cover(&mut self, key: &str, url: &str, width: u32) {
        self.enqueue(key, url, width, Some((2, 3)), ImagePriority::Visible);
    }

    /// Precarga una portada en segundo plano con prioridad baja.
    pub fn prefetch_cover(&mut self, key: &str, url: &str, width: u32) {
        self.enqueue(key, url, width, Some((2, 3)), ImagePriority::Prefetch);
    }

    fn enqueue(
        &mut self,
        key: &str,
        url: &str,
        max_edge: u32,
        crop_ratio: Option<(u32, u32)>,
        priority: ImagePriority,
    ) {
        if let Some(&(_, existing_priority)) = self.pending.get(key)
            && existing_priority >= priority
        {
            return;
        }
        if let Some(entry) = self.entries.get(key) {
            match &entry.state {
                RemoteImageState::Ready(_) => return,
                RemoteImageState::Failed(_) => {
                    if entry
                        .retry_after
                        .is_some_and(|retry| Instant::now() < retry)
                    {
                        return;
                    }
                }
            }
        }
        let request = ThumbRequest {
            id: 0,
            epoch: self.epoch,
            key: key.to_owned(),
            url: url.to_owned(),
            max_edge,
            crop_ratio,
        };
        if let Some(id) = self.queue.enqueue(request, priority) {
            self.pending.insert(key.to_owned(), (id, priority));
            if let Some(entry) = self.entries.get_mut(key) {
                entry.retry_after = Some(Instant::now() + FAILED_RETRY_DELAY);
            }
        }
    }

    /// Descarta las descargas pendientes de la vista anterior. Los resultados
    /// que ya estaban en vuelo se ignoran al llegar por su época antigua.
    pub fn cancel_pending(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.pending.clear();
        self.queue.cancel(self.epoch);
    }

    /// Procesa miniaturas terminadas y sube sus texturas (llamar en el hilo de UI).
    pub fn poll(&mut self, ctx: &Context) {
        while let Ok(result) = self.results.try_recv() {
            if result.epoch != self.epoch {
                continue;
            }
            // Ignora resultados obsoletos de una petición reemplazada.
            if self.pending.get(&result.key).map(|(id, _)| *id) != Some(result.id) {
                continue;
            }
            self.pending.remove(&result.key);
            self.clock = self.clock.wrapping_add(1);

            let (state, retry_after) = match result.result {
                Ok(image) if image.width() > 0 && image.height() > 0 => {
                    let color = ColorImage::from_rgba_unmultiplied(
                        [image.width() as usize, image.height() as usize],
                        image.as_raw(),
                    );
                    self.next_texture = self.next_texture.wrapping_add(1);
                    let state = RemoteImageState::Ready(ctx.load_texture(
                        format!("koma-remote-thumb-{}", self.next_texture),
                        color,
                        TextureOptions::LINEAR,
                    ));
                    (state, None)
                }
                Ok(_) => (
                    RemoteImageState::Failed("La miniatura remota está vacía.".to_owned()),
                    Some(Instant::now() + FAILED_RETRY_DELAY),
                ),
                Err(error) => (
                    RemoteImageState::Failed(error),
                    Some(Instant::now() + FAILED_RETRY_DELAY),
                ),
            };

            self.entries.insert(
                result.key,
                Entry {
                    state,
                    last_used: self.clock,
                    retry_after,
                },
            );
            self.evict();
        }
    }

    /// Obtiene una miniatura cacheada actualizando su marca LRU.
    pub fn get(&mut self, key: &str) -> Option<&RemoteImageState> {
        self.clock = self.clock.wrapping_add(1);
        let clock = self.clock;
        let entry = self.entries.get_mut(key)?;
        entry.last_used = clock;
        Some(&entry.state)
    }

    fn evict(&mut self) {
        while self.entries.len() > self.capacity {
            let oldest = self
                .entries
                .iter()
                .filter(|(key, _)| !self.pending.contains_key(*key))
                .min_by_key(|(_, entry)| entry.last_used)
                .map(|(key, _)| key.clone());
            match oldest {
                Some(key) => {
                    self.entries.remove(&key);
                }
                None => break,
            }
        }
    }

    #[cfg(test)]
    pub fn pending_count(&self) -> usize {
        self.pending.len()
    }
}

impl Drop for RemoteImageCache {
    fn drop(&mut self) {
        self.queue.close();
    }
}

fn fetch_and_thumbnail_cached(
    http: &reqwest::blocking::Client,
    disk: &DiskCache,
    url: &str,
    max_edge: u32,
    crop_ratio: Option<(u32, u32)>,
) -> Result<RgbaImage, String> {
    if let Some(bytes) = disk.get(url) {
        match thumbnail_from_bytes(&bytes, max_edge, crop_ratio) {
            Ok(image) => return Ok(image),
            Err(_) => disk.remove(url),
        }
    }
    let bytes = get_absolute_bytes(http, url).map_err(|error| error.to_string())?;
    if bytes.len() as u64 <= disk.max_entry_bytes() {
        disk.put(url, &bytes);
    }
    thumbnail_from_bytes(&bytes, max_edge, crop_ratio)
}

fn thumbnail_from_bytes(
    bytes: &[u8],
    max_edge: u32,
    crop_ratio: Option<(u32, u32)>,
) -> Result<RgbaImage, String> {
    let image = decode_rgba(bytes)?;
    let edge = max_edge.max(16);
    let thumbnail = match crop_ratio {
        Some((ratio_w, ratio_h)) => {
            let cropped = crop_to_ratio(&image, ratio_w.max(1), ratio_h.max(1));
            let width = edge;
            let height = ((edge as u64 * ratio_h as u64 + ratio_w as u64 / 2) / ratio_w as u64)
                .max(1) as u32;
            image::imageops::thumbnail(&cropped, width, height)
        }
        None => image::imageops::thumbnail(&image, edge, edge),
    };
    if thumbnail.width() == 0 || thumbnail.height() == 0 {
        return Err("La miniatura remota está vacía.".to_owned());
    }
    Ok(thumbnail)
}

/// Recorta al centro una imagen RGBA a la relación `ratio_w:ratio_h`.
fn crop_to_ratio(image: &RgbaImage, ratio_w: u32, ratio_h: u32) -> RgbaImage {
    let (width, height) = image.dimensions();
    if width == 0 || height == 0 {
        return image.clone();
    }
    let target = (ratio_w as f64 / ratio_h as f64) * height as f64;
    let (crop_w, crop_h) = if target <= width as f64 {
        ((target.round() as u32).max(1), height)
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

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn center_crop_matches_requested_ratio() {
        let wide = RgbaImage::from_pixel(400, 200, Rgba([1, 2, 3, 255]));
        let cropped = crop_to_ratio(&wide, 2, 3);
        assert_eq!(cropped.dimensions(), (133, 200));

        let tall = RgbaImage::from_pixel(200, 400, Rgba([1, 2, 3, 255]));
        let cropped = crop_to_ratio(&tall, 2, 3);
        assert_eq!(cropped.dimensions(), (200, 300));
    }

    #[test]
    fn disk_cache_roundtrip_avoids_decoding_source_twice() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("koma-images-test-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let disk = DiskCache::new(dir.clone(), 1024 * 1024, 512 * 1024);

        let mut png = Vec::new();
        {
            let mut cursor = std::io::Cursor::new(&mut png);
            RgbaImage::from_pixel(120, 80, Rgba([10, 20, 30, 255]))
                .write_to(&mut cursor, image::ImageFormat::Png)
                .unwrap();
        }
        assert!(disk.put("http://server/cover.png", &png));

        // La segunda lectura sale del disco y conserva el recorte 2:3.
        let cached = fetch_and_thumbnail_cached(
            &reqwest::blocking::Client::new(),
            &disk,
            "http://server/cover.png",
            200,
            Some((2, 3)),
        )
        .unwrap();
        assert_eq!(cached.dimensions(), (200, 300));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn queue_prioritizes_visible_over_prefetch_and_promotes_pending() {
        let queue = ImageQueue::new(0);
        let request = |key: &str| ThumbRequest {
            id: 0,
            epoch: 0,
            key: key.into(),
            url: format!("http://server/{key}.png"),
            max_edge: 200,
            crop_ratio: Some((2, 3)),
        };
        assert!(
            queue
                .enqueue(request("prefetch"), ImagePriority::Prefetch)
                .is_some()
        );
        assert!(
            queue
                .enqueue(request("visible"), ImagePriority::Visible)
                .is_some()
        );

        let first = queue.pop().unwrap();
        assert_eq!(first.key, "visible");
        queue.finish(&first.key, first.id);

        // Promover una petición de prefetch pendiente reemplaza su id vigente.
        let promo = ImageQueue::new(0);
        let first_id = promo
            .enqueue(request("prefetch"), ImagePriority::Prefetch)
            .unwrap();
        let promoted_id = promo
            .enqueue(request("prefetch"), ImagePriority::Visible)
            .unwrap();
        assert_ne!(promoted_id, first_id);
        let promoted = promo.pop().unwrap();
        assert_eq!(promoted.key, "prefetch");
        assert_eq!(promoted.id, promoted_id);
        promo.finish(&promoted.key, promoted.id);
        promo.close();

        // Cancelar descarta lo pendiente y cambia la época.
        assert!(
            queue
                .enqueue(request("vieja"), ImagePriority::Visible)
                .is_some()
        );
        queue.cancel(1);
        assert!(
            queue
                .enqueue(request("vieja"), ImagePriority::Visible)
                .is_none()
        );
        let queued = ImageQueue::new(1);
        assert!(
            queued
                .enqueue(
                    ThumbRequest {
                        epoch: 1,
                        ..request("nueva")
                    },
                    ImagePriority::Visible
                )
                .is_some()
        );
        assert_eq!(queued.pop().unwrap().key, "nueva");
        queue.close();
        queued.close();
    }

    #[test]
    fn cancel_pending_discards_requests_from_previous_view() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("koma-images-cancel-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let disk = Arc::new(DiskCache::new(dir.clone(), 64 * 1024, 64 * 1024));
        let ctx = Context::default();
        let mut cache = RemoteImageCache::new(8, 1, &ctx, disk);
        let url = "http://127.0.0.1:1/cover.png";
        let key = remote_cover_key(url, 260);
        cache.prefetch_cover(&key, url, 260);
        assert_eq!(cache.pending_count(), 1);
        // Visible promueve la petición pendiente sin duplicarla.
        cache.ensure_cover(&key, url, 260);
        assert_eq!(cache.pending_count(), 1);
        // Cambiar de pestaña/filtro descarta lo pendiente de la vista anterior.
        cache.cancel_pending();
        assert_eq!(cache.pending_count(), 0);
        drop(cache);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
