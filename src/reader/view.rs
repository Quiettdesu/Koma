//! Vista del lector en modo Webtoon: columna centrada de ancho fijo (900
//! puntos al 100 %, sin pasar el ancho de la ventana), scroll vertical continuo entre capítulos remotos, navegación
//! anterior/siguiente y progreso exacto por capítulo.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::Duration;

use eframe::egui::{self, Color32, Context, Rect, Ui};
use image::RgbaImage;

use crate::core::cache::{DiskCache, cleanup_stale_temp_files};
use crate::core::models::LibraryItem;
use crate::core::pdf::OutlineEntry;
use crate::core::settings::{
    DEFAULT_READER_ZOOM, DEFAULT_SCROLL_STEP, DEFAULT_WHEEL_STEP, Language, MAX_READER_ZOOM,
    MAX_SCROLL_STEP, MAX_WHEEL_STEP, MIN_READER_ZOOM, MIN_SCROLL_STEP, MIN_WHEEL_STEP,
    PAGE_BASE_WIDTH, PageFilter, PagedPrefs, READER_ZOOM_STEP, ReaderView, normalize_reader_zoom,
};
use crate::core::workers::BgPool;
use crate::reader::cache::PageCache;
use crate::reader::highlight::{COLORS, Highlighter, Highlights, Placement, Tool, WIDTHS};
use crate::reader::keys::{Action, Keys};
use crate::reader::options::{AutoScroll, Controls, ViewExtras, overlay, view_menu};
use crate::reader::page_image::{FULL_PAGE, PageImage};
use crate::reader::source::{MAX_PAGE_BYTES, PageSource, decode_rgba};
use crate::repos::suwayomi::{SuwayomiClient, get_absolute_bytes, image_client};
use crate::ui::Palette;
use crate::ui::theme::{
    Paper, READER_BG, READER_ERROR_PLACEHOLDER, READER_MUTED, READER_PAGE_PLACEHOLDER, READER_RULE,
    READER_TEXT, paper,
};
use crate::ui::theme::{RADIUS_CARD, lerp_color};
use crate::ui::widgets::{compact_button, secondary_button};
use crate::ui::window::window_buttons;

mod paged;

/// Relación de aspecto usada cuando una página aún no tiene dimensiones reales.
const FALLBACK_ASPECT: f32 = 1.4;

/// Páginas que se precargan antes y después de la ventana visible.
const PREFETCH_BEFORE: usize = 2;
const PREFETCH_AFTER: usize = 3;
/// Cuántos ítems (páginas/separadores) se inspeccionan alrededor de lo visible
/// para precargar páginas.
const PREFETCH_ITEM_WINDOW: usize = 6;

/// Distancia (px de contenido) antes del final cargado en la que se empieza a
/// pedir el capítulo siguiente.
const NEXT_PREFETCH_DISTANCE: f32 = 520.0;

/// Altura del separador entre capítulos.
const SEPARATOR_HEIGHT: f32 = 64.0;

/// Acumulador de `Ctrl + rueda`/pinza (logaritmo natural) para aplicar pasos
/// discretos de 5 % y evitar porcentajes intermedios como 58 %.
const WHEEL_ZOOM_STEP_LN: f32 = 0.10;

/// Caché en disco de páginas remotas: 256 MiB totales, 32 MiB por página.
pub const PAGE_DISK_CACHE_BYTES: u64 = 256 * 1024 * 1024;
pub const PAGE_DISK_ENTRY_BYTES: u64 = 32 * 1024 * 1024;

/// Hilos que descargan y decodifican páginas remotas fuera del hilo de UI.
const REMOTE_PAGE_WORKERS: usize = 3;

/// Capítulo remoto tal como lo conoce Explorar/el lector.
#[derive(Debug, Clone, PartialEq)]
pub struct RemoteChapterInfo {
    pub id: i64,
    pub name: String,
    /// Número de capítulo de la fuente, si lo informa.
    pub number: Option<f32>,
}

/// Petición para abrir un capítulo remoto en el lector continuo.
#[derive(Debug, Clone)]
pub struct RemoteChapterOpen {
    pub server: String,
    pub manga_id: i64,
    pub manga_title: String,
    /// Capítulos en orden de lectura (ascendente).
    pub chapters: Vec<RemoteChapterInfo>,
    pub start_chapter_id: i64,
    pub start_chapter_name: String,
    pub pages: Vec<String>,
}

/// Progreso exacto del capítulo que está leyendo el usuario.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReaderProgress {
    /// `None` para ítems locales de la biblioteca.
    pub chapter_id: Option<i64>,
    /// Índice dentro de la lista de capítulos (0 para locales).
    pub chapter_index: usize,
    pub chapter_name: String,
    /// Página actual 0-based dentro del capítulo.
    pub page: u32,
    pub total_pages: u32,
    /// Milésimas de la página que quedaron arriba del borde (solo cascada).
    pub permille: u16,
}

/// Lo que el lector comunica a la aplicación tras dibujar un frame.
#[derive(Debug, Clone, Default)]
pub struct ReaderOutcome {
    /// Nuevo modo de lectura elegido en la barra (`Some(None)`: continuo).
    pub paged_changed: Option<Option<PagedPrefs>>,
    /// Recorte de bordes de la serie abierta, si cambió.
    pub crop_changed: Option<bool>,
    /// Progreso cuando cambia la página/capítulo activo. La primera lectura
    /// también se reporta para registrar el capítulo en el historial.
    pub progress: Option<ReaderProgress>,
    /// El usuario pidió volver a la vista anterior.
    pub back: bool,
    /// Nuevo zoom (0.50..=1.00) si el usuario lo cambió.
    pub zoom_changed: Option<f32>,
    /// Cambiaron los trazos del resaltador: hay que guardarlos.
    pub highlights_changed: bool,
    /// Error contextual (por ejemplo, al cargar el capítulo siguiente).
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum ItemSpec {
    Page(f32),
    Separator,
}

/// Distribución vertical de los ítems (páginas y separadores) para una columna
/// de ancho dado.
#[derive(Debug, Clone, Default)]
struct ReaderLayout {
    width: f32,
    specs: Vec<ItemSpec>,
    heights: Vec<f32>,
    tops: Vec<f32>,
}

impl ReaderLayout {
    /// Recalcula la altura de cada ítem. Devuelve `true` si cambió el layout.
    fn recompute(&mut self, specs: &[ItemSpec], width: f32) -> bool {
        let width = width.max(1.0);
        if (self.width - width).abs() < 0.01 && self.specs == specs && !self.tops.is_empty() {
            return false;
        }
        self.rebuild(specs, width);
        true
    }

    fn rebuild(&mut self, specs: &[ItemSpec], width: f32) {
        self.width = width;
        self.specs = specs.to_vec();
        self.heights.clear();
        self.tops.clear();
        self.tops.push(0.0);

        let mut y = 0.0_f32;
        for spec in specs {
            let height = match *spec {
                ItemSpec::Page(aspect) => (width * aspect.max(0.01)).max(1.0),
                ItemSpec::Separator => SEPARATOR_HEIGHT,
            };
            y += height;
            self.heights.push(height);
            self.tops.push(y);
        }
    }

    fn len(&self) -> usize {
        self.heights.len()
    }

    fn is_empty(&self) -> bool {
        self.heights.is_empty()
    }

    fn item_height(&self, item: usize) -> f32 {
        self.heights.get(item).copied().unwrap_or(0.0)
    }

    fn total_height(&self) -> f32 {
        self.tops.last().copied().unwrap_or(0.0)
    }

    fn item_top(&self, item: usize) -> f32 {
        self.tops.get(item).copied().unwrap_or(0.0)
    }

    fn item_bottom(&self, item: usize) -> f32 {
        self.tops
            .get(item + 1)
            .copied()
            .unwrap_or_else(|| self.total_height())
    }

    /// Ítem que contiene la coordenada vertical `y` (en coordenadas de contenido).
    fn item_at(&self, y: f32) -> usize {
        let count = self.heights.len();
        if count == 0 {
            return 0;
        }
        let max_y = (self.total_height() - 0.01).max(0.0);
        let y = y.clamp(0.0, max_y);
        let index = self.tops.partition_point(|&top| top <= y + 0.01);
        index.saturating_sub(1).min(count - 1)
    }

    /// Rango inclusivo de ítems que intersectan `[top, bottom]`.
    fn visible_range(&self, top: f32, bottom: f32) -> (usize, usize) {
        if self.heights.is_empty() {
            return (0, 0);
        }
        let top = top.max(0.0);
        let bottom = bottom.max(top + 0.01);
        let first = self.item_at(top);
        let last = self.item_at((bottom - 0.01).max(top)).max(first);
        (first, last)
    }

    /// Ancla un punto de contenido a su ítem y fracción interna.
    fn anchor_at(&self, y: f32) -> ContentAnchor {
        if self.heights.is_empty() {
            return ContentAnchor {
                item: 0,
                fraction: 0.0,
            };
        }
        let item = self.item_at(y);
        let top = self.item_top(item);
        let height = self.item_height(item).max(1.0);
        ContentAnchor {
            item,
            fraction: ((y - top) / height).clamp(0.0, 1.0),
        }
    }
}

/// Punto de contenido anclado a un ítem (para preservar la posición al cambiar
/// dimensiones, añadir capítulos o hacer zoom).
#[derive(Debug, Clone, Copy)]
struct ContentAnchor {
    item: usize,
    fraction: f32,
}

/// Ancla de zoom: qué punto del contenido debe quedar bajo `viewport_y`.
#[derive(Debug, Clone, Copy)]
struct ZoomAnchor {
    item: usize,
    fraction: f32,
    viewport_y: f32,
}

#[derive(Debug, Clone, Copy, Default)]
struct FrameInfo {
    relaid_out: bool,
}

#[derive(Debug, Clone)]
enum ReaderItem {
    Page {
        /// Clave única en la caché de páginas y en `aspects`.
        key: usize,
        chapter_pos: usize,
        page_index: usize,
    },
    Between {
        next_chapter_pos: usize,
    },
    NextChapter {
        chapter_pos: usize,
    },
}

struct ChapterSlot {
    chapter_pos: usize,
    page_keys: Vec<usize>,
}

struct ChapterFetchMsg {
    chapter_pos: usize,
    result: Result<Vec<String>, String>,
}

struct RemoteSession {
    server: String,
    chapters: Vec<RemoteChapterInfo>,
    loaded: Vec<ChapterSlot>,
    urls: HashMap<usize, String>,
    next_page_key: usize,
    pending_fetch: HashSet<usize>,
    errors: HashMap<usize, String>,
    tx: Sender<ChapterFetchMsg>,
    rx: Receiver<ChapterFetchMsg>,
    pool: BgPool,
}

/// Decodificaciones locales simultáneas. Al ser pocas, lo que pasa a ser visible
/// no espera detrás de una cola larga de precarga.
const LOCAL_IN_FLIGHT: usize = 4;

struct LoadedChapter {
    source: PageSource,
    page_keys: Vec<usize>,
    aspects: HashMap<usize, f32>,
    failed: HashMap<usize, String>,
}

enum LocalMsg {
    Page {
        key: usize,
        result: Result<PageImage, String>,
    },
    Chapter {
        chapter_pos: usize,
        result: Result<LoadedChapter, String>,
    },
}

/// Abre un capítulo local y lee las dimensiones de sus páginas para maquetar.
/// Recorre todo el archivo: llamar fuera del hilo de la interfaz.
fn prepare_local(item: &LibraryItem, first_key: usize) -> Result<LoadedChapter, String> {
    let mut aspects = HashMap::new();
    let mut failed = HashMap::new();
    let (source, page_keys) = open_local_chapter(item, first_key, &mut aspects, &mut failed)?;
    Ok(LoadedChapter {
        source,
        page_keys,
        aspects,
        failed,
    })
}

/// Apertura de un ítem local en segundo plano; soltarla la descarta.
pub struct LocalOpening {
    item: LibraryItem,
    rx: Receiver<Result<LoadedChapter, String>>,
}

impl LocalOpening {
    pub fn start(ctx: &Context, item: LibraryItem) -> Self {
        let (tx, rx) = mpsc::channel();
        let job = item.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(prepare_local(&job, 0));
            ctx.request_repaint();
        });
        Self { item, rx }
    }

    pub fn item(&self) -> &LibraryItem {
        &self.item
    }

    /// `None` mientras se sigue leyendo.
    pub fn poll(&self, ctx: &Context, zoom: f32) -> Option<Result<ReaderState, String>> {
        let result = match self.rx.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => Err("la apertura se interrumpió".to_owned()),
        };
        Some(result.map(|chapter| ReaderState::from_local(ctx, &self.item, chapter, zoom)))
    }
}

/// Ítems locales de una serie; cada uno es un capítulo.
struct LocalSession {
    chapters: Vec<LibraryItem>,
    loaded: Vec<ChapterSlot>,
    sources: HashMap<usize, Arc<PageSource>>,
    next_page_key: usize,
    /// Capítulo pedido que aún no se envió a segundo plano.
    pending: Option<usize>,
    /// Capítulo que se está abriendo. Uno a la vez: reserva `next_page_key`.
    loading: Option<usize>,
    in_flight: HashSet<usize>,
    errors: HashMap<usize, String>,
    tx: Sender<LocalMsg>,
    rx: Receiver<LocalMsg>,
    pool: BgPool,
}

enum ReaderSession {
    Local(Box<LocalSession>),
    Remote(Box<RemoteSession>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum PagePriority {
    Prefetch,
    Visible,
}

#[derive(Clone)]
struct RemotePageRequest {
    id: u64,
    key: usize,
    url: String,
}

struct RemotePageMsg {
    id: u64,
    key: usize,
    result: Result<(PageImage, (u32, u32)), String>,
}

#[derive(Default)]
struct PageQueueState {
    high: VecDeque<RemotePageRequest>,
    low: VecDeque<RemotePageRequest>,
    active: HashMap<usize, (u64, PagePriority)>,
    next_id: u64,
    closed: bool,
}

/// Cola compartida entre la UI y los hilos de páginas: las páginas visibles
/// siempre salen antes que las de prefetch y una página prefetcheada puede
/// promoverse a visible si el scroll la alcanza.
struct PageQueue {
    state: Mutex<PageQueueState>,
    wake: Condvar,
}

impl PageQueue {
    fn new() -> Self {
        Self {
            state: Mutex::new(PageQueueState::default()),
            wake: Condvar::new(),
        }
    }

    fn enqueue(&self, mut request: RemotePageRequest, priority: PagePriority) -> Option<u64> {
        let mut state = self.state.lock().ok()?;
        if state.closed {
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
        state.active.insert(request.key, (request.id, priority));
        match priority {
            PagePriority::Visible => state.high.push_back(request),
            PagePriority::Prefetch => state.low.push_back(request),
        }
        self.wake.notify_one();
        Some(id)
    }

    fn pop(&self) -> Option<RemotePageRequest> {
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
            if state.active.get(&request.key).map(|(id, _)| *id) == Some(request.id) {
                return Some(request);
            }
        }
    }

    fn finish(&self, key: usize, id: u64) {
        if let Ok(mut state) = self.state.lock()
            && state.active.get(&key).map(|(active_id, _)| *active_id) == Some(id)
        {
            state.active.remove(&key);
        }
    }

    fn cancel_prefetch(&self) -> Vec<usize> {
        let Ok(mut state) = self.state.lock() else {
            return Vec::new();
        };
        let mut removed = Vec::new();
        while let Some(request) = state.low.pop_front() {
            if state.active.get(&request.key).map(|(id, _)| *id) == Some(request.id) {
                state.active.remove(&request.key);
                removed.push(request.key);
            }
        }
        removed
    }

    fn close(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.closed = true;
            self.wake.notify_all();
        }
    }
}

struct RemotePageLoader {
    queue: Arc<PageQueue>,
    results: Receiver<RemotePageMsg>,
    pending: HashMap<usize, (u64, PagePriority)>,
}

impl RemotePageLoader {
    fn new(
        ctx: &Context,
        workers: usize,
        disk: Option<Arc<DiskCache>>,
        invert: &Arc<AtomicBool>,
    ) -> Self {
        if let Some(disk) = &disk {
            cleanup_stale_temp_files(disk.dir());
        }
        let queue = Arc::new(PageQueue::new());
        let (result_tx, result_rx) = mpsc::channel::<RemotePageMsg>();

        for index in 0..workers.max(1) {
            let queue = Arc::clone(&queue);
            let result_tx = result_tx.clone();
            let disk = disk.clone();
            let invert = Arc::clone(invert);
            let ctx = ctx.clone();
            let _ = thread::Builder::new()
                .name(format!("koma-remote-page-{index}"))
                .spawn(move || {
                    let mut http: Option<reqwest::blocking::Client> = None;
                    while let Some(request) = queue.pop() {
                        if http.is_none() {
                            match image_client() {
                                Ok(client) => http = Some(client),
                                Err(error) => {
                                    queue.finish(request.key, request.id);
                                    let _ = result_tx.send(RemotePageMsg {
                                        id: request.id,
                                        key: request.key,
                                        result: Err(error.to_string()),
                                    });
                                    ctx.request_repaint();
                                    continue;
                                }
                            }
                        }

                        let result = http
                            .as_ref()
                            .map(|client| fetch_remote_page(client, &request.url, disk.as_deref()))
                            .unwrap_or_else(|| Err("cliente HTTP no disponible".to_owned()))
                            .map(|(image, size)| {
                                (PageImage::new(image, invert.load(Ordering::Relaxed)), size)
                            });
                        queue.finish(request.key, request.id);
                        let _ = result_tx.send(RemotePageMsg {
                            id: request.id,
                            key: request.key,
                            result,
                        });
                        ctx.request_repaint();
                    }
                });
        }

        Self {
            queue,
            results: result_rx,
            pending: HashMap::new(),
        }
    }

    fn request(&mut self, key: usize, url: String, priority: PagePriority) {
        if let Some(&(_, existing_priority)) = self.pending.get(&key)
            && existing_priority >= priority
        {
            return;
        }
        let request = RemotePageRequest { id: 0, key, url };
        if let Some(id) = self.queue.enqueue(request, priority) {
            self.pending.insert(key, (id, priority));
        }
    }

    fn cancel_prefetch(&mut self) {
        for key in self.queue.cancel_prefetch() {
            self.pending.remove(&key);
        }
    }

    fn poll(&mut self) -> Vec<RemotePageMsg> {
        let mut messages = Vec::new();
        while let Ok(message) = self.results.try_recv() {
            if self.pending.get(&message.key).map(|(id, _)| *id) != Some(message.id) {
                continue;
            }
            self.pending.remove(&message.key);
            messages.push(message);
        }
        messages
    }
}

impl Drop for RemotePageLoader {
    fn drop(&mut self) {
        self.queue.close();
    }
}

fn fetch_remote_page(
    http: &reqwest::blocking::Client,
    url: &str,
    disk: Option<&DiskCache>,
) -> Result<(RgbaImage, (u32, u32)), String> {
    if let Some(disk) = disk
        && let Some(bytes) = disk.get(url)
    {
        match decode_remote_page(&bytes) {
            Ok(result) => return Ok(result),
            Err(_) => disk.remove(url),
        }
    }
    let bytes = get_absolute_bytes(http, url).map_err(|error| error.to_string())?;
    if bytes.len() as u64 > MAX_PAGE_BYTES {
        return Err(format!(
            "la página supera el límite de {} MiB",
            MAX_PAGE_BYTES / (1024 * 1024)
        ));
    }
    if let Some(disk) = disk
        && bytes.len() as u64 <= disk.max_entry_bytes()
    {
        disk.put(url, &bytes);
    }
    decode_remote_page(&bytes)
}

fn decode_remote_page(bytes: &[u8]) -> Result<(RgbaImage, (u32, u32)), String> {
    let image = decode_rgba(bytes)?;
    let dimensions = image.dimensions();
    if dimensions.0 == 0 || dimensions.1 == 0 {
        return Err("la imagen remota está vacía".to_owned());
    }
    Ok((image, dimensions))
}

/// Rueda, tecla o botón del mouse en este frame.
fn user_moved(ctx: &Context) -> bool {
    ctx.input(|input| {
        input.pointer.any_down()
            || input.events.iter().any(|event| {
                matches!(
                    event,
                    egui::Event::MouseWheel { .. } | egui::Event::Key { pressed: true, .. }
                )
            })
    })
}

/// Barra para saltar dentro del capítulo. Devuelve la página pedida (0-based).
fn progress_bar(
    ui: &mut Ui,
    progress: &ReaderProgress,
    rtl: bool,
    palette: &Palette,
) -> Option<usize> {
    let total = progress.total_pages.max(1);
    let mut number = progress.page + 1;
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(format!("{number} / {total}"))
                .monospace()
                .size(12.5)
                .color(palette.text),
        );
        ui.spacing_mut().slider_width = (ui.available_width() - 8.0).max(80.0);
        // En manga la primera página queda a la derecha.
        let range = if rtl { total..=1 } else { 1..=total };
        ui.add(
            egui::Slider::new(&mut number, range)
                .show_value(false)
                .trailing_fill(!rtl),
        )
    })
    .inner
    .changed()
    .then(|| number.saturating_sub(1) as usize)
}

/// Color por el que se multiplica la página: blanco (nada) hasta el del filtro.
fn filter_tint(filter: PageFilter, strength: f32) -> Color32 {
    let full = match filter {
        PageFilter::Off => Color32::WHITE,
        PageFilter::Dim => Color32::from_gray(150),
        PageFilter::Warm => Color32::from_rgb(235, 200, 150),
        PageFilter::Invert => Color32::from_gray(220),
    };
    lerp_color(Color32::WHITE, full, strength.clamp(0.0, 1.0))
}

/// Muestra de color del resaltador.
fn swatch(
    ui: &mut Ui,
    (r, g, b): (u8, u8, u8),
    name: &str,
    selected: bool,
    palette: &Palette,
) -> bool {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(26.0, 26.0), egui::Sense::click());
    let lit = selected || response.hovered() || response.has_focus();
    let painter = ui.painter();
    painter.circle_filled(
        rect.center(),
        if lit { 11.0 } else { 9.0 },
        Color32::from_rgb(r, g, b),
    );
    if selected || response.has_focus() {
        painter.circle_stroke(rect.center(), 12.5, egui::Stroke::new(2.0, palette.text));
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, true, selected, name.to_owned())
    });
    response
        .on_hover_text(name)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

/// Estado completo de una sesión de lectura.
pub struct ReaderState {
    /// Un capítulo remoto abierto con «Continuar» vuelve a Biblioteca.
    pub returns_to_library: bool,
    /// Solo en PDF: su índice (quizá vacío) para saltar dentro del libro.
    book: Option<Vec<OutlineEntry>>,
    /// Mientras se escribe el número de página, las teclas son del campo.
    typing_page: bool,
    item_id: String,
    title: String,
    session: ReaderSession,
    items: Vec<ReaderItem>,
    aspects: HashMap<usize, f32>,
    layout: ReaderLayout,
    cache: PageCache,
    failed_pages: HashMap<usize, String>,
    controls: Controls,
    highlighter: Highlighter,
    /// Trazos guardados; la app los presta en cada frame, como `view`.
    pub highlights: Highlights,
    /// «Borrar capítulo» pide un segundo clic.
    confirm_clear: bool,
    /// Filtro nocturno y ritmo del avance automático; la app los guarda.
    pub view: ReaderView,
    pub keys: Keys,
    auto: AutoScroll,
    /// Muestra las páginas sin sus bordes lisos.
    crop: bool,
    /// Zona con contenido de cada página ya vista. Sobrevive a la caché para
    /// que el alto de una página no cambie al volver a ella.
    crops: HashMap<usize, Rect>,
    /// Los hilos que decodifican páginas tienen que entregarlas invertidas.
    invert: Arc<AtomicBool>,
    /// Presente solo en capítulos remotos: descarga páginas en segundo plano.
    remote_loader: Option<RemotePageLoader>,
    zoom: f32,
    zoom_wheel_accum: f32,
    zoom_anchor: Option<ZoomAnchor>,
    scroll_step: f32,
    wheel_step: f32,
    /// La última rueda llegó en líneas (mouse), no en puntos (touchpad). Se
    /// recuerda porque egui reparte el desplazamiento en varios frames.
    wheel_in_lines: bool,
    /// Puntos que falta desplazar por teclado; se reparten en varios frames.
    key_scroll: f32,
    /// `Some` en modo paginado.
    paged: Option<paged::PagedState>,
    current_chapter_pos: usize,
    current_page: usize,
    current_item: Option<usize>,
    last_reported: Option<(usize, usize, usize, u16)>,
    /// Altura dentro de la página actual, en milésimas.
    permille: u16,
    /// Altura guardada a la que hay que volver; dura hasta que la página carga
    /// (antes su alto es provisorio) o el usuario mueve algo.
    restoring: Option<f32>,
    pending_scroll: Option<f32>,
    pending_jump_chapter: Option<usize>,
    pending_initial_scroll: Option<(usize, usize)>,
    initialized: bool,
    last_offset: f32,
    last_viewport_height: f32,
    last_max_offset: f32,
    last_viewport_rect: Rect,
    fullscreen: bool,
    back_requested: bool,
}

impl ReaderState {
    /// Abre un ítem local sin segundo plano.
    #[cfg(test)]
    pub fn open(ctx: &Context, item: &LibraryItem) -> Result<Self, String> {
        Self::open_with_zoom(ctx, item, DEFAULT_READER_ZOOM)
    }

    #[cfg(test)]
    pub fn open_with_zoom(ctx: &Context, item: &LibraryItem, zoom: f32) -> Result<Self, String> {
        Ok(Self::from_local(ctx, item, prepare_local(item, 0)?, zoom))
    }

    fn from_local(ctx: &Context, item: &LibraryItem, chapter: LoadedChapter, zoom: f32) -> Self {
        let LoadedChapter {
            source,
            page_keys,
            aspects,
            failed: failed_pages,
        } = chapter;
        let total = page_keys.len();
        let (tx, rx) = mpsc::channel();

        let current_page = (item.last_page as usize).min(total - 1);
        let fullscreen = ctx.input(|input| input.viewport().fullscreen.unwrap_or(false));
        let book = match &source {
            PageSource::Pdf(doc) => Some(doc.outline()),
            _ => None,
        };

        let mut reader = Self {
            returns_to_library: false,
            book,
            typing_page: false,
            item_id: item.id.clone(),
            title: item.title.clone(),
            session: ReaderSession::Local(Box::new(LocalSession {
                chapters: vec![item.clone()],
                loaded: vec![ChapterSlot {
                    chapter_pos: 0,
                    page_keys,
                }],
                sources: HashMap::from([(0, Arc::new(source))]),
                next_page_key: total,
                pending: None,
                loading: None,
                in_flight: HashSet::new(),
                errors: HashMap::new(),
                tx,
                rx,
                pool: BgPool::new(2, "reader-local"),
            })),
            items: Vec::new(),
            aspects,
            layout: ReaderLayout::default(),
            cache: PageCache::default(),
            failed_pages,
            controls: Controls::default(),
            highlighter: Highlighter::default(),
            highlights: Highlights::new(),
            confirm_clear: false,
            view: ReaderView::default(),
            keys: Keys::default(),
            auto: AutoScroll::default(),
            crop: false,
            crops: HashMap::new(),
            invert: Arc::default(),
            remote_loader: None,
            zoom: normalize_zoom(zoom),
            zoom_wheel_accum: 0.0,
            zoom_anchor: None,
            scroll_step: DEFAULT_SCROLL_STEP,
            wheel_step: DEFAULT_WHEEL_STEP,
            wheel_in_lines: false,
            key_scroll: 0.0,
            paged: None,
            permille: 0,
            restoring: None,
            current_chapter_pos: 0,
            current_page,
            current_item: None,
            last_reported: None,
            pending_scroll: None,
            pending_jump_chapter: None,
            pending_initial_scroll: Some((0, current_page)),
            initialized: false,
            last_offset: 0.0,
            last_viewport_height: 0.0,
            last_max_offset: 0.0,
            last_viewport_rect: Rect::NOTHING,
            fullscreen,
            back_requested: false,
        };
        reader.rebuild_items();
        reader.restore_offset(item.chapter_permille);
        reader
    }

    /// Vuelve a la altura guardada dentro de la página inicial. Debe llamarse
    /// antes del primer frame.
    pub fn restore_offset(&mut self, permille: u16) {
        self.permille = permille.min(1000);
        self.restoring = (permille > 0).then(|| f32::from(self.permille) / 1000.0);
    }

    /// Abre un capítulo remoto de Suwayomi con lectura continua entre capítulos.
    #[cfg(test)]
    pub fn open_remote(
        ctx: &Context,
        open: RemoteChapterOpen,
        start_page: u32,
    ) -> Result<Self, String> {
        Self::open_remote_with_zoom(ctx, open, start_page, DEFAULT_READER_ZOOM)
    }

    #[cfg(test)]
    pub fn open_remote_with_zoom(
        ctx: &Context,
        open: RemoteChapterOpen,
        start_page: u32,
        zoom: f32,
    ) -> Result<Self, String> {
        Self::open_remote_with_options(ctx, open, start_page, zoom, None)
    }

    /// Como [`Self::open_remote_with_zoom`], con caché opcional en disco para
    /// las páginas del capítulo (la app pasa la caché real de su directorio de
    /// datos; las pruebas usan `None` para no tocar datos del usuario).
    pub fn open_remote_with_options(
        ctx: &Context,
        open: RemoteChapterOpen,
        start_page: u32,
        zoom: f32,
        page_disk_cache: Option<Arc<DiskCache>>,
    ) -> Result<Self, String> {
        let pages = normalize_pages(open.pages);
        // Valida que haya páginas usando la misma fuente (sin descargarlas).
        let _ = PageSource::remote(pages.clone())?;

        let mut chapters = open.chapters;
        if chapters.is_empty() {
            chapters.push(RemoteChapterInfo {
                number: None,
                id: open.start_chapter_id,
                name: if open.start_chapter_name.trim().is_empty() {
                    "Capítulo".to_owned()
                } else {
                    open.start_chapter_name.clone()
                },
            });
        }
        let start_pos = chapters
            .iter()
            .position(|chapter| chapter.id == open.start_chapter_id)
            .unwrap_or_else(|| {
                let fallback_name = if open.start_chapter_name.trim().is_empty() {
                    "Capítulo".to_owned()
                } else {
                    open.start_chapter_name.clone()
                };
                chapters.push(RemoteChapterInfo {
                    number: None,
                    id: open.start_chapter_id,
                    name: fallback_name,
                });
                chapters.len() - 1
            });
        let mut aspects = HashMap::new();
        let mut urls = HashMap::new();
        let mut page_keys = Vec::with_capacity(pages.len());
        for (offset, url) in pages.into_iter().enumerate() {
            aspects.insert(offset, FALLBACK_ASPECT);
            urls.insert(offset, url);
            page_keys.push(offset);
        }
        let next_page_key = page_keys.len();
        let page_count = page_keys.len();
        let current_page = (start_page as usize).min(page_count.saturating_sub(1));

        let item_id = format!(
            "remote:{}:{}:{}",
            open.server, open.manga_id, open.start_chapter_id
        );
        let (tx, rx) = mpsc::channel();
        let remote = RemoteSession {
            server: open.server,
            chapters,
            loaded: vec![ChapterSlot {
                chapter_pos: start_pos,
                page_keys,
            }],
            urls,
            next_page_key,
            pending_fetch: HashSet::new(),
            errors: HashMap::new(),
            tx,
            rx,
            pool: BgPool::new(2, "reader-chapter"),
        };

        let fullscreen = ctx.input(|input| input.viewport().fullscreen.unwrap_or(false));
        let invert = Arc::default();
        let mut reader = Self {
            returns_to_library: false,
            book: None,
            typing_page: false,
            item_id,
            title: open.manga_title,
            session: ReaderSession::Remote(Box::new(remote)),
            items: Vec::new(),
            aspects,
            layout: ReaderLayout::default(),
            cache: PageCache::default(),
            failed_pages: HashMap::new(),
            controls: Controls::default(),
            highlighter: Highlighter::default(),
            highlights: Highlights::new(),
            confirm_clear: false,
            view: ReaderView::default(),
            keys: Keys::default(),
            auto: AutoScroll::default(),
            crop: false,
            crops: HashMap::new(),
            remote_loader: Some(RemotePageLoader::new(
                ctx,
                REMOTE_PAGE_WORKERS,
                page_disk_cache,
                &invert,
            )),
            invert,
            zoom: normalize_zoom(zoom),
            zoom_wheel_accum: 0.0,
            zoom_anchor: None,
            scroll_step: DEFAULT_SCROLL_STEP,
            wheel_step: DEFAULT_WHEEL_STEP,
            wheel_in_lines: false,
            key_scroll: 0.0,
            paged: None,
            permille: 0,
            restoring: None,
            current_chapter_pos: start_pos,
            current_page,
            current_item: None,
            last_reported: None,
            pending_scroll: None,
            pending_jump_chapter: None,
            pending_initial_scroll: Some((start_pos, current_page)),
            initialized: false,
            last_offset: 0.0,
            last_viewport_height: 0.0,
            last_max_offset: 0.0,
            last_viewport_rect: Rect::NOTHING,
            fullscreen,
            back_requested: false,
        };
        reader.rebuild_items();
        Ok(reader)
    }

    /// Encadena el ítem abierto con el resto de su serie (en orden de
    /// lectura). Debe llamarse antes del primer frame.
    pub fn set_series(&mut self, series: Vec<LibraryItem>) {
        let ReaderSession::Local(local) = &mut self.session else {
            return;
        };
        let Some(start) = series.iter().position(|item| item.id == self.item_id) else {
            return;
        };
        local.chapters = series;
        local.loaded[0].chapter_pos = start;
        if let Some(source) = local.sources.remove(&0) {
            local.sources.insert(start, source);
        }
        self.current_chapter_pos = start;
        self.pending_initial_scroll = Some((start, self.current_page));
        self.rebuild_items();
    }

    pub fn set_scroll_steps(&mut self, keys: f32, wheel: f32) {
        self.scroll_step = keys.clamp(MIN_SCROLL_STEP, MAX_SCROLL_STEP);
        self.wheel_step = wheel.clamp(MIN_WHEEL_STEP, MAX_WHEEL_STEP);
    }

    pub fn item_id(&self) -> &str {
        &self.item_id
    }

    /// Indica si el lector está mostrando un capítulo remoto de Suwayomi.
    pub fn is_remote(&self) -> bool {
        matches!(self.session, ReaderSession::Remote(_))
    }

    #[cfg(test)]
    pub fn zoom(&self) -> f32 {
        self.zoom
    }

    /// Página activa (0-based) dentro del capítulo actual.
    #[cfg(test)]
    pub fn current_page(&self) -> usize {
        self.current_page
    }

    /// Progreso del capítulo/página activos (útil al cerrar la ventana).
    pub fn current_progress(&self) -> ReaderProgress {
        let (chapter_id, chapter_name, total) = self.chapter_meta(self.current_chapter_pos);
        let total = total.max(1);
        ReaderProgress {
            chapter_id,
            chapter_index: self.current_chapter_pos,
            chapter_name,
            page: self.current_page.min(total - 1) as u32,
            total_pages: total as u32,
            permille: self.permille,
        }
    }

    fn slots(&self) -> &[ChapterSlot] {
        match &self.session {
            ReaderSession::Local(local) => &local.loaded,
            ReaderSession::Remote(remote) => &remote.loaded,
        }
    }

    fn chapter_meta(&self, chapter_pos: usize) -> (Option<i64>, String, usize) {
        let id = match &self.session {
            ReaderSession::Local(_) => None,
            ReaderSession::Remote(remote) => {
                remote.chapters.get(chapter_pos).map(|chapter| chapter.id)
            }
        };
        let total = self
            .slots()
            .iter()
            .find(|slot| slot.chapter_pos == chapter_pos)
            .map(|slot| slot.page_keys.len())
            .unwrap_or(0);
        (id, self.chapter_name(chapter_pos), total)
    }

    fn chapter_count(&self) -> usize {
        match &self.session {
            ReaderSession::Local(local) => local.chapters.len(),
            ReaderSession::Remote(remote) => remote.chapters.len(),
        }
    }

    fn chapter_loaded(&self, chapter_pos: usize) -> bool {
        self.slots()
            .iter()
            .any(|slot| slot.chapter_pos == chapter_pos)
    }

    fn chapter_name(&self, chapter_pos: usize) -> String {
        let name = match &self.session {
            ReaderSession::Local(local) => local
                .chapters
                .get(chapter_pos)
                .map(|item| item.title.clone()),
            ReaderSession::Remote(remote) => remote
                .chapters
                .get(chapter_pos)
                .map(|chapter| chapter.name.clone()),
        };
        name.unwrap_or_else(|| format!("Capítulo {}", chapter_pos + 1))
    }

    fn rebuild_items(&mut self) {
        let chapter_count = self.chapter_count();
        let slots = self.slots();
        let mut items = Vec::new();
        for (slot_index, slot) in slots.iter().enumerate() {
            for (page_index, &key) in slot.page_keys.iter().enumerate() {
                items.push(ReaderItem::Page {
                    key,
                    chapter_pos: slot.chapter_pos,
                    page_index,
                });
            }
            if let Some(next) = slots.get(slot_index + 1) {
                items.push(ReaderItem::Between {
                    next_chapter_pos: next.chapter_pos,
                });
            } else if slot.chapter_pos + 1 < chapter_count {
                items.push(ReaderItem::NextChapter {
                    chapter_pos: slot.chapter_pos + 1,
                });
            }
        }
        self.items = items;
        self.current_item = None;
    }

    /// Parte de la página que se muestra, en coordenadas de textura.
    fn page_uv(&self, key: usize) -> Rect {
        match self.crops.get(&key) {
            Some(content) if self.crop => *content,
            _ => FULL_PAGE,
        }
    }

    /// Alto sobre ancho de la parte de la página que se muestra.
    fn page_aspect(&self, key: usize) -> f32 {
        let uv = self.page_uv(key);
        self.aspects.get(&key).copied().unwrap_or(FALLBACK_ASPECT) * uv.height() / uv.width()
    }

    /// Las páginas de esos ítems ya se ven, o fallaron y no van a llegar.
    fn pages_ready(&self, items: std::ops::RangeInclusive<usize>) -> bool {
        items.filter_map(|item| self.items.get(item)).all(|item| {
            !matches!(item, ReaderItem::Page { key, .. }
                if !self.cache.contains(*key) && !self.failed_pages.contains_key(key))
        })
    }

    pub fn set_crop(&mut self, crop: bool) {
        if self.crop != crop {
            // Cambia el alto de todas las páginas: conservar lo que se leía.
            self.zoom_anchor = self.top_anchor();
            self.key_scroll = 0.0;
            self.crop = crop;
        }
    }

    /// Ancla de lo que está en el borde de arriba, en lectura continua.
    fn top_anchor(&self) -> Option<ZoomAnchor> {
        if self.paged.is_some() || !self.initialized || self.layout.is_empty() {
            return None;
        }
        let content = self
            .layout
            .anchor_at(self.pending_scroll.unwrap_or(self.last_offset));
        Some(ZoomAnchor {
            item: content.item,
            fraction: content.fraction,
            viewport_y: 0.0,
        })
    }

    /// Avance automático en lectura continua: espera a las páginas que faltan
    /// y se detiene al final de lo último que hay para leer.
    fn auto_step(&mut self, ctx: &Context) -> f32 {
        let height = self.last_viewport_height;
        if !self.auto.on || height <= 0.0 || self.pending_jump_chapter.is_some() {
            return 0.0;
        }
        let offset = self.last_offset;
        let (first, last) = self.layout.visible_range(offset, offset + height);
        if !self.pages_ready(first..=last) {
            return 0.0;
        }
        if offset < self.max_offset_for(height) - 1.0 {
            return self.auto.glide(ctx, height, self.view.auto_seconds);
        }
        let loading_next = matches!(self.items.last(),
            Some(ReaderItem::NextChapter { chapter_pos }) if !self.chapter_failed(*chapter_pos));
        self.auto.on = loading_next;
        0.0
    }

    fn chapter_failed(&self, chapter_pos: usize) -> bool {
        match &self.session {
            ReaderSession::Remote(remote) => remote.errors.contains_key(&chapter_pos),
            ReaderSession::Local(local) => local.errors.contains_key(&chapter_pos),
        }
    }

    fn layout_specs(&self) -> Vec<ItemSpec> {
        self.items
            .iter()
            .map(|item| match item {
                ReaderItem::Page { key, .. } => ItemSpec::Page(self.page_aspect(*key)),
                ReaderItem::Between { .. } | ReaderItem::NextChapter { .. } => ItemSpec::Separator,
            })
            .collect()
    }

    fn page_item(&self, chapter_pos: usize, page_index: usize) -> Option<usize> {
        self.items.iter().position(|item| {
            matches!(
                item,
                ReaderItem::Page {
                    chapter_pos: item_chapter,
                    page_index: item_page,
                    ..
                } if *item_chapter == chapter_pos && *item_page == page_index
            )
        })
    }

    fn first_page_item_of_chapter(&self, chapter_pos: usize) -> Option<usize> {
        self.page_item(chapter_pos, 0).or_else(|| {
            self.items.iter().position(|item| {
                matches!(
                    item,
                    ReaderItem::Page {
                        chapter_pos: item_chapter,
                        ..
                    } if *item_chapter == chapter_pos
                )
            })
        })
    }

    /// Página activa para una posición de scroll dada.
    ///
    /// Si el tope visible cae en un separador, se mantiene la última página del
    /// capítulo anterior (o la primera del siguiente si no hubiera anterior).
    fn active_page_item(&self, offset: f32, max_offset: f32) -> Option<usize> {
        if self.items.is_empty() {
            return None;
        }
        if max_offset > 1.0 && offset >= max_offset - 2.0 {
            return self
                .items
                .iter()
                .rposition(|item| matches!(item, ReaderItem::Page { .. }));
        }
        let index = self.layout.item_at(offset + 0.5).min(self.items.len() - 1);
        if matches!(self.items[index], ReaderItem::Page { .. }) {
            return Some(index);
        }
        for candidate in (0..index).rev() {
            if matches!(self.items[candidate], ReaderItem::Page { .. }) {
                return Some(candidate);
            }
        }
        (index..self.items.len())
            .find(|candidate| matches!(self.items[*candidate], ReaderItem::Page { .. }))
    }

    fn max_offset_for(&self, viewport_height: f32) -> f32 {
        (self.layout.total_height() - viewport_height).max(0.0)
    }

    fn offset_for_anchor(
        &self,
        anchor: ContentAnchor,
        viewport_height: f32,
        viewport_y: f32,
    ) -> f32 {
        if self.layout.is_empty() {
            return 0.0;
        }
        let item = anchor.item.min(self.layout.len().saturating_sub(1));
        let content_y =
            self.layout.item_top(item) + anchor.fraction * self.layout.item_height(item).max(1.0);
        (content_y - viewport_y).clamp(0.0, self.max_offset_for(viewport_height))
    }

    /// Dibuja la vista completa del lector dentro de la raíz `ui`.
    pub fn show(&mut self, ui: &mut Ui, lang: Language, palette: &Palette) -> ReaderOutcome {
        let ctx = ui.ctx().clone();
        let mut outcome = ReaderOutcome::default();

        if !self.typing_page {
            self.handle_keys(&ctx, &mut outcome);
        }
        if self.paged.is_some() {
            self.paged_wheel(&ctx);
        } else {
            self.handle_zoom_wheel(&ctx, &mut outcome);
        }

        let mut requested_zoom: Option<f32> = None;
        let mut jump_request: Option<usize> = None;
        let mut mode_request = None;
        let mut page_request: Option<usize> = None;
        let mut crop = self.crop;

        let progress = self.current_progress();
        let chapter_total = self.chapter_count();
        let active_chapter = self.current_chapter_pos;
        let chapter_pending = self.chapter_pending(active_chapter);

        let default_zoom = zoom_percent(DEFAULT_READER_ZOOM);
        // La página ocupa toda la ventana; los controles flotan encima.
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(self.paper().bg))
            .show(ui, |ui| {
                // Sin sombras en los bordes: se ve la página y nada más.
                ui.spacing_mut().scroll.fade.strength = 0.0;
                if self.paged.is_some() {
                    self.show_paged(ui, &ctx, lang, &mut outcome);
                } else {
                    self.show_pages(ui, &ctx, lang, &mut outcome);
                }
            });

        self.highlighter.finish(&ctx, &mut self.highlights);
        self.highlight_tools(&ctx, lang, palette);
        outcome.highlights_changed = std::mem::take(&mut self.highlighter.changed);

        if self.controls.update(&ctx, &self.keys, self.typing_page) {
            overlay(
                &ctx,
                "koma_reader_top_bar",
                false,
                self.view.solid_bars,
                palette,
                |ui| {
                    ui.spacing_mut().item_spacing.y = 8.0;
                    ui.horizontal(|ui| {
                        let back_label = if self.is_remote() && !self.returns_to_library {
                            lang.pick("Volver a Explorar", "Back to Explore")
                        } else {
                            lang.pick("Volver a Biblioteca", "Back to Library")
                        };
                        if ui.add(secondary_button(back_label, palette)).clicked() {
                            self.back_requested = true;
                        }
                        ui.add_space(6.0);
                        let title = truncate_chars(&self.title, 42);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            window_buttons(ui, palette, lang);
                            ui.add_space(8.0);
                            ui.label(
                                egui::RichText::new(format!(
                                    "{} / {}",
                                    progress.page + 1,
                                    progress.total_pages.max(1)
                                ))
                                .monospace()
                                .size(12.5)
                                .color(palette.text),
                            );
                            ui.add_space(6.0);
                            let pen = compact_button(lang.pick("Resaltar", "Highlight"), palette);
                            let on = self.highlighter.on();
                            if ui.add(pen.selected(on)).clicked() {
                                self.highlighter.tool = if on { Tool::Off } else { Tool::Pen };
                            }
                            view_menu(
                                ui,
                                lang,
                                palette,
                                &mut self.auto,
                                &mut self.view.auto_seconds,
                                &mut self.view.background,
                                ViewExtras::Pages(
                                    &mut crop,
                                    &mut self.view.filter,
                                    &mut self.view.filter_strength,
                                ),
                                !matches!(self.session, ReaderSession::Remote(_)),
                            );
                            // El título se queda con lo que sobra.
                            ui.with_layout(
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(title)
                                                .font(crate::ui::text::bold_font(13.0))
                                                .color(palette.text),
                                        )
                                        .truncate(),
                                    )
                                    .on_hover_text(&self.title);
                                    if progress.chapter_name != self.title {
                                        ui.add_space(4.0);
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(truncate_chars(
                                                    &progress.chapter_name,
                                                    34,
                                                ))
                                                .size(12.0)
                                                .color(palette.muted),
                                            )
                                            .truncate(),
                                        );
                                    }
                                },
                            );
                        });
                    });

                    ui.horizontal(|ui| {
                        if chapter_total > 1 {
                            let has_prev = active_chapter > 0;
                            let has_next = active_chapter + 1 < chapter_total;
                            if ui
                                .add_enabled(
                                    has_prev,
                                    compact_button(lang.pick("Anterior", "Previous"), palette)
                                        .min_size(egui::vec2(86.0, 28.0)),
                                )
                                .on_hover_text(if has_prev {
                                    self.chapter_name(active_chapter - 1)
                                } else {
                                    lang.pick("Primer capítulo", "First chapter").to_owned()
                                })
                                .clicked()
                            {
                                jump_request = Some(active_chapter - 1);
                            }
                            if ui
                                .add_enabled(
                                    has_next,
                                    compact_button(lang.pick("Siguiente", "Next"), palette)
                                        .min_size(egui::vec2(86.0, 28.0)),
                                )
                                .on_hover_text(if has_next {
                                    self.chapter_name(active_chapter + 1)
                                } else {
                                    lang.pick("Último capítulo", "Last chapter").to_owned()
                                })
                                .clicked()
                            {
                                jump_request = Some(active_chapter + 1);
                            }
                            if chapter_pending || self.pending_jump_chapter.is_some() {
                                ui.spinner();
                                ui.label(
                                    egui::RichText::new(lang.pick("Cargando…", "Loading…"))
                                        .size(11.5)
                                        .color(palette.muted),
                                );
                            }
                        }

                        if let Some(outline) = &self.book {
                            let mut number = progress.page + 1;
                            ui.label(
                                egui::RichText::new(lang.pick("Página", "Page"))
                                    .size(11.5)
                                    .color(palette.muted),
                            );
                            let field = ui.add(
                                egui::DragValue::new(&mut number)
                                    .range(1..=progress.total_pages.max(1))
                                    .update_while_editing(false),
                            );
                            self.typing_page = field.has_focus();
                            if field.changed() {
                                page_request = Some(number.saturating_sub(1) as usize);
                            }
                            if !outline.is_empty() {
                                ui.menu_button(lang.pick("Índice", "Contents"), |ui| {
                                    egui::ScrollArea::vertical()
                                        .max_height(420.0)
                                        .show(ui, |ui| {
                                            ui.set_min_width(300.0);
                                            for entry in outline {
                                                ui.horizontal(|ui| {
                                                    ui.add_space(entry.depth as f32 * 14.0);
                                                    let title = truncate_chars(&entry.title, 60);
                                                    if ui.button(title).clicked() {
                                                        page_request = Some(entry.page);
                                                        ui.close();
                                                    }
                                                });
                                            }
                                        });
                                });
                            }
                        }

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            mode_request = self.mode_controls(ui, lang, palette);
                            // El zoom solo aplica a la lectura continua.
                            if self.paged.is_some() {
                                return;
                            }
                            ui.add_space(12.0);
                            if ui
                                .add(compact_button(
                                    &format!(
                                        "{} ({default_zoom}%)",
                                        lang.pick("Restablecer", "Reset")
                                    ),
                                    palette,
                                ))
                                .clicked()
                            {
                                requested_zoom = Some(DEFAULT_READER_ZOOM);
                            }
                            if ui
                                .add_enabled(
                                    self.zoom < MAX_READER_ZOOM - 0.001
                                        && PAGE_BASE_WIDTH * self.zoom
                                            < self.last_viewport_rect.width(),
                                    compact_button("+", palette).min_size(egui::vec2(32.0, 28.0)),
                                )
                                .on_hover_text(lang.pick("Acercar", "Zoom in"))
                                .clicked()
                            {
                                requested_zoom = Some(self.zoom + READER_ZOOM_STEP);
                            }
                            if ui
                                .add_enabled(
                                    self.zoom > MIN_READER_ZOOM + 0.001,
                                    compact_button("−", palette).min_size(egui::vec2(32.0, 28.0)),
                                )
                                .on_hover_text(lang.pick("Alejar", "Zoom out"))
                                .clicked()
                            {
                                requested_zoom = Some(self.zoom - READER_ZOOM_STEP);
                            }
                            let (zoom_rect, _) = ui
                                .allocate_exact_size(egui::vec2(48.0, 20.0), egui::Sense::hover());
                            ui.painter_at(zoom_rect).text(
                                zoom_rect.center(),
                                egui::Align2::CENTER_CENTER,
                                format!("{}%", zoom_percent(self.zoom)),
                                egui::FontId::monospace(12.5),
                                palette.text,
                            );
                            ui.label(
                                egui::RichText::new(lang.pick("Zoom", "Zoom"))
                                    .size(11.5)
                                    .color(palette.muted),
                            );
                        });
                    });
                },
            );
            overlay(
                &ctx,
                "koma_reader_progress_bar",
                true,
                self.view.solid_bars,
                palette,
                |ui| {
                    let rtl = self.paged.as_ref().is_some_and(|state| state.prefs.rtl);
                    if let Some(page) = progress_bar(ui, &progress, rtl, palette) {
                        page_request = Some(page);
                    }
                },
            );
        } else {
            self.typing_page = false;
        }

        if crop != self.crop {
            self.set_crop(crop);
            outcome.crop_changed = Some(crop);
        }
        let invert = self.view.filter == PageFilter::Invert;
        if self.invert.swap(invert, Ordering::Relaxed) != invert {
            // Hay que volver a decodificar las páginas en el otro sentido.
            self.cache.clear();
        }
        if let Some(target) = requested_zoom {
            self.set_zoom_from_button(target, &mut outcome);
        }
        if let Some(mode) = mode_request {
            self.set_paged(mode);
            outcome.paged_changed = Some(mode);
        }
        if let Some(page) = page_request {
            self.jump_to_page(page);
            ctx.request_repaint();
        }
        if let Some(target_chapter) = jump_request {
            self.request_jump(target_chapter, &ctx);
        }

        if self.is_remote() && self.any_chapter_pending() {
            ctx.request_repaint_after(Duration::from_millis(350));
        }
        outcome.back = self.back_requested;
        outcome
    }

    fn chapter_pending(&self, chapter_pos: usize) -> bool {
        match &self.session {
            ReaderSession::Remote(remote) => remote.pending_fetch.contains(&chapter_pos),
            ReaderSession::Local(local) => {
                local.pending == Some(chapter_pos) || local.loading == Some(chapter_pos)
            }
        }
    }

    fn any_chapter_pending(&self) -> bool {
        match &self.session {
            ReaderSession::Remote(remote) => !remote.pending_fetch.is_empty(),
            ReaderSession::Local(_) => false,
        }
    }

    fn set_zoom_from_button(&mut self, new_zoom: f32, outcome: &mut ReaderOutcome) {
        let before = self.zoom;
        self.key_scroll = 0.0;
        let anchor = self.top_anchor();
        let clamped = normalize_zoom(new_zoom);
        if (clamped - before).abs() < 0.0005 {
            return;
        }
        self.zoom = clamped;
        self.zoom_anchor = anchor;
        outcome.zoom_changed = Some(clamped);
    }

    fn handle_zoom_wheel(&mut self, ctx: &Context, outcome: &mut ReaderOutcome) {
        let (zoom_delta, pointer) =
            ctx.input(|input| (input.zoom_delta(), input.pointer.hover_pos()));
        if (zoom_delta - 1.0).abs() < 0.0005 {
            return;
        }
        let ln = zoom_delta.ln();
        if !ln.is_finite() || ln.abs() < 0.0005 {
            return;
        }
        // Agrupa el delta suavizado de egui y aplica pasos discretos de 5 %.
        self.zoom_wheel_accum += ln;
        let steps = (self.zoom_wheel_accum / WHEEL_ZOOM_STEP_LN).trunc() as i32;
        if steps == 0 {
            // egui suaviza la rueda en varios frames: mantener el repintado
            // hasta completar el paso de 5 %.
            ctx.request_repaint();
            return;
        }
        let steps = steps.clamp(-4, 4);
        self.zoom_wheel_accum -= steps as f32 * WHEEL_ZOOM_STEP_LN;
        let new_zoom = normalize_zoom(self.zoom + steps as f32 * READER_ZOOM_STEP);
        if (new_zoom - self.zoom).abs() < 0.0005 {
            return;
        }

        let viewport_y = pointer
            .filter(|position| self.last_viewport_rect.contains(*position))
            .map(|position| position.y - self.last_viewport_rect.top());
        let anchor = if self.initialized && !self.layout.is_empty() {
            if let Some(viewport_y) = viewport_y {
                let content_y = self.last_offset + viewport_y;
                let content_anchor = self.layout.anchor_at(content_y);
                Some(ZoomAnchor {
                    item: content_anchor.item,
                    fraction: content_anchor.fraction,
                    viewport_y,
                })
            } else {
                let active = self
                    .active_page_item(self.last_offset, self.last_max_offset)
                    .unwrap_or(0);
                Some(ZoomAnchor {
                    item: active.min(self.layout.len().saturating_sub(1)),
                    fraction: 0.0,
                    viewport_y: 0.0,
                })
            }
        } else {
            None
        };

        self.zoom = new_zoom;
        self.zoom_anchor = anchor;
        outcome.zoom_changed = Some(new_zoom);
    }

    fn wheel_multiplier(&mut self, ctx: &Context) -> f32 {
        let wheel = |event: &egui::Event| matches!(event, egui::Event::MouseWheel { .. });
        if ctx.input(|input| input.events.iter().any(wheel)) {
            self.key_scroll = 0.0;
        }
        let height = self.last_viewport_height;
        wheel_multiplier(ctx, &mut self.wheel_in_lines, height, self.wheel_step)
    }

    fn request_jump(&mut self, target_chapter: usize, ctx: &Context) {
        if target_chapter >= self.chapter_count() {
            return;
        }
        if self.chapter_loaded(target_chapter) || self.request_chapter(target_chapter, ctx) {
            if let Some(loader) = self.remote_loader.as_mut() {
                loader.cancel_prefetch();
            }
            self.pending_jump_chapter = Some(target_chapter);
            if let Some(state) = self.paged.as_mut() {
                state.jump_to_last = false;
            }
            self.key_scroll = 0.0;
            self.zoom_anchor = None;
            ctx.request_repaint();
        }
    }

    fn request_chapter(&mut self, chapter_pos: usize, ctx: &Context) -> bool {
        let remote = match &mut self.session {
            ReaderSession::Remote(remote) => remote,
            ReaderSession::Local(local) => {
                if chapter_pos >= local.chapters.len() {
                    return false;
                }
                local.errors.remove(&chapter_pos);
                local.pending = Some(chapter_pos);
                ctx.request_repaint();
                return true;
            }
        };
        if remote
            .loaded
            .iter()
            .any(|slot| slot.chapter_pos == chapter_pos)
        {
            return true;
        }
        if remote.pending_fetch.contains(&chapter_pos) {
            return true;
        }
        let Some(info) = remote.chapters.get(chapter_pos).cloned() else {
            return false;
        };
        let client = match SuwayomiClient::for_api(&remote.server) {
            Ok(client) => client,
            Err(error) => {
                remote.errors.insert(chapter_pos, error.to_string());
                return false;
            }
        };
        remote.errors.remove(&chapter_pos);
        remote.pending_fetch.insert(chapter_pos);
        let tx = remote.tx.clone();
        let ctx = ctx.clone();
        remote.pool.spawn(move || {
            let result = client
                .fetch_chapter_pages(info.id)
                .map_err(|error| error.to_string());
            let _ = tx.send(ChapterFetchMsg {
                chapter_pos,
                result,
            });
            ctx.request_repaint();
        });
        true
    }

    fn handle_keys(&mut self, ctx: &Context, outcome: &mut ReaderOutcome) {
        // Se consumen antes de que egui los use para escalar toda la interfaz
        // (lo hace al final del frame), que duplicaría el zoom.
        let (zoom_in, zoom_out, zoom_reset) = ctx.input_mut(|input| {
            let mut pressed = |key| {
                input.consume_key(egui::Modifiers::COMMAND, key)
                    || input.consume_key(egui::Modifiers::NONE, key)
            };
            (
                pressed(egui::Key::Plus) | pressed(egui::Key::Equals),
                pressed(egui::Key::Minus),
                pressed(egui::Key::Num0),
            )
        });
        if self.paged.is_some() {
            // Sin zoom en modo paginado; las teclas igual se consumen.
        } else if zoom_reset {
            self.set_zoom_from_button(DEFAULT_READER_ZOOM, outcome);
        } else if zoom_in {
            self.set_zoom_from_button(self.zoom + READER_ZOOM_STEP, outcome);
        } else if zoom_out {
            self.set_zoom_from_button(self.zoom - READER_ZOOM_STEP, outcome);
        }

        let menu_open = egui::Popup::is_any_open(ctx);
        let (scroll_down, scroll_up, home, end, left, right, toggle_fullscreen, escape) = ctx
            .input_mut(|input| {
                let mut pressed = |modifiers, keys: &[egui::Key]| {
                    keys.iter()
                        .fold(false, |any, &key| input.consume_key(modifiers, key) | any)
                };
                // Primero Shift+Espacio: `NONE` también acepta Shift.
                let shift_space = pressed(egui::Modifiers::SHIFT, &[egui::Key::Space]);
                let none = egui::Modifiers::NONE;
                (
                    pressed(
                        none,
                        &[
                            self.keys.get(Action::Down),
                            egui::Key::ArrowDown,
                            egui::Key::PageDown,
                            egui::Key::Space,
                        ],
                    ),
                    pressed(
                        none,
                        &[
                            self.keys.get(Action::Up),
                            egui::Key::ArrowUp,
                            egui::Key::PageUp,
                        ],
                    ) | shift_space,
                    pressed(none, &[egui::Key::Home]),
                    pressed(none, &[egui::Key::End]),
                    pressed(none, &[egui::Key::ArrowLeft]),
                    pressed(none, &[egui::Key::ArrowRight]),
                    pressed(none, &[self.keys.get(Action::Fullscreen)]),
                    // Con un menú abierto, Escape solo lo cierra.
                    // Con el resaltador abierto, lo cierra antes que nada.
                    !menu_open && !self.highlighter.on() && pressed(none, &[egui::Key::Escape]),
                )
            });

        if !menu_open
            && self.highlighter.on()
            && ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            self.highlighter.tool = Tool::Off;
        }

        let keys = self.keys;
        self.auto
            .handle_keys(ctx, &keys, &mut self.view.auto_seconds);
        let pressed = |action| keys.pressed(ctx, action);
        if pressed(Action::Crop) {
            self.set_crop(!self.crop);
            outcome.crop_changed = Some(self.crop);
        }
        if pressed(Action::Filter) {
            self.view.filter = self.view.filter.next();
        }
        if pressed(Action::Paged) {
            let mode = self.paged.is_none().then(PagedPrefs::default);
            self.set_paged(mode);
            outcome.paged_changed = Some(mode);
        }
        if pressed(Action::Shift)
            && let Some(prefs) = self.paged.as_ref().map(|state| state.prefs)
            && prefs.double
        {
            let mode = Some(PagedPrefs {
                shift: !prefs.shift,
                ..prefs
            });
            self.set_paged(mode);
            outcome.paged_changed = Some(mode);
        }
        let next_chapter = pressed(Action::NextChapter);
        let previous_chapter = pressed(Action::PreviousChapter);

        let fullscreen = ctx.input(|input| input.viewport().fullscreen.unwrap_or(self.fullscreen));
        if toggle_fullscreen {
            self.fullscreen = !fullscreen;
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
        }

        if escape {
            if fullscreen {
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
                self.fullscreen = false;
            } else {
                self.back_requested = true;
            }
        }

        if self.pending_jump_chapter.is_some() {
            return;
        }
        if next_chapter {
            self.request_jump(self.current_chapter_pos + 1, ctx);
        } else if previous_chapter && self.current_chapter_pos > 0 {
            self.request_jump(self.current_chapter_pos - 1, ctx);
        } else if self.paged.is_some() {
            let keys = paged::PagedKeys {
                forward: scroll_down,
                back: scroll_up,
                left,
                right,
                home,
                end,
            };
            self.paged_keys(ctx, keys);
        } else if home || end {
            self.jump_to_chapter_edge(end);
            ctx.request_repaint();
        } else if scroll_down || scroll_up {
            let delta = self.last_viewport_height.max(100.0) * self.scroll_step;
            self.key_scroll += if scroll_down { delta } else { -delta };
        }
    }

    /// Vuelve a un punto marcado del capítulo que se está leyendo.
    pub fn go_to_mark(&mut self, page: u32, permille: u16) {
        let pages = self.chapter_meta(self.current_chapter_pos).2;
        let page = (page as usize).min(pages.saturating_sub(1));
        if self.paged.is_some() {
            self.jump_to_page(page);
            return;
        }
        self.key_scroll = 0.0;
        self.pending_scroll = None;
        self.current_page = page;
        self.pending_initial_scroll = Some((self.current_chapter_pos, page));
        self.initialized = false;
        self.restore_offset(permille);
    }

    pub fn is_paged(&self) -> bool {
        self.paged.is_some()
    }

    /// Salta a una página (0-based) del capítulo que se está leyendo.
    fn jump_to_page(&mut self, page: usize) {
        let pages = self.chapter_meta(self.current_chapter_pos).2;
        let page = page.min(pages.saturating_sub(1));
        self.key_scroll = 0.0;
        if let Some(state) = self.paged.as_mut() {
            self.current_page = page;
            state.offset = 0.0;
        } else if let Some(index) = self.page_item(self.current_chapter_pos, page)
            && index < self.layout.len()
        {
            let top = self.layout.item_top(index);
            self.pending_scroll = Some(top.clamp(0.0, self.last_max_offset.max(0.0)));
        }
    }

    /// Inicio o final del capítulo que se está leyendo.
    fn jump_to_chapter_edge(&mut self, end: bool) {
        let chapter = self.current_chapter_pos;
        let mut pages = self.items.iter().enumerate().filter(|(_, item)| {
            matches!(item, ReaderItem::Page { chapter_pos, .. } if *chapter_pos == chapter)
        });
        let edge = if end { pages.next_back() } else { pages.next() };
        let Some((index, _)) = edge else {
            return;
        };
        if index >= self.layout.len() {
            return;
        }
        let target = if end {
            self.layout.item_bottom(index) - self.last_viewport_height
        } else {
            self.layout.item_top(index)
        };
        self.key_scroll = 0.0;
        self.pending_scroll = Some(target.clamp(0.0, self.last_max_offset.max(0.0)));
    }

    /// Porción del desplazamiento por teclado que toca en este frame, con la
    /// misma suavidad que egui aplica a la rueda.
    fn take_key_scroll(&mut self, ctx: &Context) -> f32 {
        if self.key_scroll == 0.0 {
            return 0.0;
        }
        let dt = ctx.input(|input| input.stable_dt).min(0.1);
        let step = if self.key_scroll.abs() < 1.0 {
            self.key_scroll
        } else {
            self.key_scroll * egui::emath::exponential_smooth_factor(0.90, 0.1, dt)
        };
        self.key_scroll -= step;
        ctx.request_repaint();
        step
    }

    /// Procesa resultados de páginas remotas. Devuelve `true` si cambió algún
    /// aspecto (dimensiones reales).
    fn poll_remote_results(&mut self, ctx: &Context) -> bool {
        let messages = match self.remote_loader.as_mut() {
            Some(loader) => loader.poll(),
            None => return false,
        };

        let mut aspects_changed = false;
        for message in messages {
            match message.result {
                Ok((image, (width, height))) => {
                    if width > 0 && height > 0 {
                        let new_aspect = (height as f32 / width as f32).clamp(0.02, 200.0);
                        let aspect = self.aspects.entry(message.key).or_insert(FALLBACK_ASPECT);
                        if (*aspect - new_aspect).abs() > 0.0005 {
                            *aspect = new_aspect;
                            aspects_changed = true;
                        }
                    }
                    if image.inverted == self.invert.load(Ordering::Relaxed) {
                        let found = self.crops.insert(message.key, image.content);
                        aspects_changed |= self.crop && found != Some(image.content);
                        self.cache.insert_page(ctx, message.key, image.image);
                    }
                    self.failed_pages.remove(&message.key);
                }
                Err(error) => {
                    self.failed_pages.insert(message.key, error);
                }
            }
        }
        aspects_changed
    }

    /// Recoge páginas y capítulos locales terminados y envía el capítulo
    /// pendiente. Devuelve `true` si cambió el alto de algo ya dibujado o si se
    /// añadió un capítulo.
    fn poll_local(&mut self, ctx: &Context, lang: Language, outcome: &mut ReaderOutcome) -> bool {
        let ReaderSession::Local(local) = &mut self.session else {
            return false;
        };
        let mut added = false;
        let mut changed = false;
        while let Ok(message) = local.rx.try_recv() {
            match message {
                LocalMsg::Page { key, result } => {
                    local.in_flight.remove(&key);
                    match result {
                        // Si el filtro cambió mientras se decodificaba, se
                        // descarta y se vuelve a pedir.
                        Ok(image) if image.inverted == self.invert.load(Ordering::Relaxed) => {
                            let found = self.crops.insert(key, image.content);
                            changed |= self.crop && found != Some(image.content);
                            self.cache.insert_page(ctx, key, image.image);
                        }
                        Ok(_) => {}
                        Err(error) => {
                            self.failed_pages.insert(key, error);
                        }
                    }
                }
                LocalMsg::Chapter {
                    chapter_pos,
                    result,
                } => {
                    local.loading = None;
                    match result {
                        Ok(chapter) => {
                            local.next_page_key += chapter.page_keys.len();
                            local.sources.insert(chapter_pos, Arc::new(chapter.source));
                            local.loaded.push(ChapterSlot {
                                chapter_pos,
                                page_keys: chapter.page_keys,
                            });
                            local.loaded.sort_by_key(|slot| slot.chapter_pos);
                            self.aspects.extend(chapter.aspects);
                            self.failed_pages.extend(chapter.failed);
                            added = true;
                        }
                        Err(error) => {
                            let title = &local.chapters[chapter_pos].title;
                            outcome.error = Some(if lang == Language::Es {
                                format!("No se pudo cargar «{title}»: {error}")
                            } else {
                                format!("Could not load “{title}”: {error}")
                            });
                            local.errors.insert(chapter_pos, error);
                            if self.pending_jump_chapter == Some(chapter_pos) {
                                self.pending_jump_chapter = None;
                            }
                        }
                    }
                }
            }
        }

        if local.loading.is_none()
            && let Some(chapter_pos) = local.pending.take()
            && !local
                .loaded
                .iter()
                .any(|slot| slot.chapter_pos == chapter_pos)
        {
            local.loading = Some(chapter_pos);
            let item = local.chapters[chapter_pos].clone();
            let first_key = local.next_page_key;
            let tx = local.tx.clone();
            let ctx = ctx.clone();
            local.pool.spawn(move || {
                let result = prepare_local(&item, first_key);
                let _ = tx.send(LocalMsg::Chapter {
                    chapter_pos,
                    result,
                });
                ctx.request_repaint();
            });
        }

        if added {
            self.rebuild_items();
        }
        added || changed
    }

    /// Procesa capítulos siguientes/anterior pedidos en segundo plano.
    fn poll_chapter_fetches(&mut self, lang: Language, outcome: &mut ReaderOutcome) -> bool {
        let mut messages = Vec::new();
        if let ReaderSession::Remote(remote) = &self.session {
            while let Ok(message) = remote.rx.try_recv() {
                messages.push(message);
            }
        }
        if messages.is_empty() {
            return false;
        }

        let mut chapters_changed = false;
        for message in messages {
            let ReaderSession::Remote(remote) = &mut self.session else {
                break;
            };
            remote.pending_fetch.remove(&message.chapter_pos);
            match message.result {
                Ok(raw_pages) => {
                    let pages = normalize_pages(raw_pages);
                    if pages.is_empty() {
                        let error = lang
                            .pick(
                                "El capítulo no tiene páginas para leer.",
                                "The chapter has no pages to read.",
                            )
                            .to_owned();
                        remote.errors.insert(message.chapter_pos, error.clone());
                        if self.pending_jump_chapter == Some(message.chapter_pos) {
                            self.pending_jump_chapter = None;
                        }
                        outcome.error = Some(error);
                        continue;
                    }
                    let start_key = remote.next_page_key;
                    let mut page_keys = Vec::with_capacity(pages.len());
                    for (offset, url) in pages.into_iter().enumerate() {
                        let key = start_key + offset;
                        remote.urls.insert(key, url);
                        self.aspects.insert(key, FALLBACK_ASPECT);
                        page_keys.push(key);
                    }
                    remote.next_page_key = start_key + page_keys.len();
                    remote.errors.remove(&message.chapter_pos);
                    remote.loaded.push(ChapterSlot {
                        chapter_pos: message.chapter_pos,
                        page_keys,
                    });
                    remote.loaded.sort_by_key(|slot| slot.chapter_pos);
                    chapters_changed = true;
                }
                Err(error) => {
                    remote.errors.insert(message.chapter_pos, error.clone());
                    if self.pending_jump_chapter == Some(message.chapter_pos) {
                        self.pending_jump_chapter = None;
                    }
                    let name = remote
                        .chapters
                        .get(message.chapter_pos)
                        .map(|chapter| chapter.name.clone())
                        .unwrap_or_else(|| format!("Capítulo {}", message.chapter_pos + 1));
                    outcome.error = Some(if lang == Language::Es {
                        format!("No se pudo cargar «{name}»: {error}")
                    } else {
                        format!("Could not load “{name}”: {error}")
                    });
                }
            }
        }
        if chapters_changed {
            self.rebuild_items();
        }
        chapters_changed
    }

    fn show_pages(
        &mut self,
        ui: &mut Ui,
        ctx: &Context,
        lang: Language,
        outcome: &mut ReaderOutcome,
    ) {
        let pages_changed = self.poll_remote_results(ctx);
        let chapters_changed =
            self.poll_local(ctx, lang, outcome) || self.poll_chapter_fetches(lang, outcome);
        let content_changed = pages_changed || chapters_changed;

        // Si cambian dimensiones o se añaden capítulos, preservar el punto de
        // lectura visible (salvo que haya un salto de capítulo pendiente).
        let content_anchor = if content_changed
            && self.initialized
            && !self.layout.is_empty()
            && self.pending_jump_chapter.is_none()
            && self.zoom_anchor.is_none()
        {
            let old_offset = self.pending_scroll.unwrap_or(self.last_offset);
            Some(self.layout.anchor_at(old_offset))
        } else {
            None
        };

        // Usa el ancho real del viewport del frame anterior (en puntos lógicos)
        // como estimación; el zoom se aplica una sola vez y nunca se multiplica
        // por `pixels_per_point`/DPI. Así el primer frame tras cambiar el zoom
        // ya coincide con el ancho real y no hay saltos ni recortes de la tira.
        let estimated_viewport_width = if self.last_viewport_rect.width() > 1.0 {
            self.last_viewport_rect.width()
        } else {
            (ui.available_width() - ui.spacing().scroll.allocated_width()).max(64.0)
        };
        let specs = self.layout_specs();
        let estimated_column_width = column_width_for(estimated_viewport_width, self.zoom);
        self.layout.recompute(&specs, estimated_column_width);

        let estimated_viewport_height = if self.last_viewport_height > 10.0 {
            self.last_viewport_height
        } else {
            ui.available_height().max(100.0)
        };
        if let Some(anchor) = self.zoom_anchor {
            self.pending_scroll = Some(self.offset_for_anchor(
                ContentAnchor {
                    item: anchor.item,
                    fraction: anchor.fraction,
                },
                estimated_viewport_height,
                anchor.viewport_y,
            ));
        } else if let Some(anchor) = content_anchor {
            self.pending_scroll =
                Some(self.offset_for_anchor(anchor, estimated_viewport_height, 0.0));
        }

        if let Some(target) = self.pending_jump_chapter
            && let Some(item_index) = self.first_page_item_of_chapter(target)
        {
            self.pending_scroll = Some(self.layout.item_top(item_index));
            self.pending_jump_chapter = None;
            self.zoom_anchor = None;
        }

        if self.restoring.is_some() && (self.auto.on || user_moved(ctx)) {
            self.restoring = None;
        }
        let restore = self.restoring.and_then(|fraction| {
            let (chapter_pos, page_index) = self.pending_initial_scroll?;
            let item = self.page_item(chapter_pos, page_index)?;
            Some(ContentAnchor { item, fraction })
        });

        if !self.initialized {
            if let Some((chapter_pos, page_index)) = self.pending_initial_scroll {
                if let Some(item_index) = self.page_item(chapter_pos, page_index) {
                    self.pending_scroll = Some(self.layout.item_top(item_index));
                } else {
                    self.pending_initial_scroll = None;
                }
            }
            self.initialized = true;
        }
        if let Some(anchor) = restore {
            self.pending_scroll =
                Some(self.offset_for_anchor(anchor, estimated_viewport_height, 0.0));
        }

        let mut scroll = egui::ScrollArea::vertical()
            .id_salt("koma_reader_scroll")
            .auto_shrink([false, false])
            .content_margin(egui::Margin::ZERO)
            // Sin animación propia de egui: el teclado ya reparte su avance.
            .animated(false)
            .wheel_scroll_multiplier(egui::Vec2::splat(self.wheel_multiplier(ctx)));
        if self.highlighter.on() {
            // Arrastrar marca; se sigue avanzando con rueda, teclas y barra.
            scroll = scroll.scroll_source(egui::scroll_area::ScrollSource {
                drag: egui::scroll_area::DragScroll::Never,
                ..egui::scroll_area::ScrollSource::ALL
            });
        }
        let requested = self.pending_scroll.take();
        if let Some(offset) = requested {
            scroll = scroll.vertical_scroll_offset(offset);
        }
        // egui limita el salto con el alto que tenía la tira en el frame
        // anterior: si acaba de crecer, hay que repetirlo. Con el efecto
        // elástico, además, lo arrastraría hacia atrás.
        ui.spacing_mut().scroll.kinetic.rubber_band = false;
        let cut_short = requested.filter(|offset| *offset > self.last_max_offset + 0.5);

        let key_step = self.take_key_scroll(ctx) + self.auto_step(ctx);
        let mut frame_info = FrameInfo::default();
        let mut retry_chapter: Option<usize> = None;

        let scroll_output = scroll.show_viewport(ui, |ui, viewport| {
            let viewport_width = viewport.width().max(1.0);
            let column_width = column_width_for(viewport_width, self.zoom);
            let specs = self.layout_specs();
            let relaid_out = self.layout.recompute(&specs, column_width);
            let (first, last) = self.layout.visible_range(viewport.min.y, viewport.max.y);

            self.ensure_pages_loaded(ctx, first, last);
            self.maybe_request_next_chapter(ctx, viewport.max.y);

            let total_height = self.layout.total_height().max(1.0);
            let (_, content_rect) = ui.allocate_space(egui::vec2(viewport_width, total_height));
            let origin = content_rect.min;
            let column_left = origin.x + (viewport_width - column_width).max(0.0) * 0.5;
            let column_rect = Rect::from_min_max(
                egui::pos2(column_left, origin.y),
                egui::pos2(column_left + column_width, origin.y + total_height),
            );
            let painter = ui.painter_at(column_rect);

            for item_index in first..=last.min(self.items.len().saturating_sub(1)) {
                let top = origin.y + self.layout.item_top(item_index);
                let bottom = origin.y + self.layout.item_bottom(item_index);
                let rect = Rect::from_min_max(
                    egui::pos2(column_left, top),
                    egui::pos2(column_left + column_width, bottom),
                );

                if matches!(self.items[item_index], ReaderItem::Page { .. }) {
                    self.draw_page_marked(ui, &painter, item_index, rect, lang);
                }
                match &self.items[item_index] {
                    ReaderItem::Page { .. } => {}
                    ReaderItem::Between { next_chapter_pos } => {
                        draw_between_separator(
                            &painter,
                            rect,
                            &self.chapter_name(*next_chapter_pos),
                            self.paper(),
                            lang,
                        );
                    }
                    ReaderItem::NextChapter { chapter_pos } => {
                        let chapter_pos = *chapter_pos;
                        let response = ui.interact(
                            rect,
                            ui.make_persistent_id(("koma_next_chapter", chapter_pos)),
                            egui::Sense::click(),
                        );
                        let pending = self.chapter_pending(chapter_pos);
                        let error = match &self.session {
                            ReaderSession::Remote(remote) => remote.errors.get(&chapter_pos),
                            ReaderSession::Local(local) => local.errors.get(&chapter_pos),
                        }
                        .cloned();
                        let name = self.chapter_name(chapter_pos);
                        draw_next_separator(
                            &painter,
                            rect,
                            &name,
                            pending,
                            error.as_deref(),
                            self.paper(),
                            lang,
                            response.hovered(),
                        );
                        if response.clicked() {
                            retry_chapter = Some(chapter_pos);
                        }
                    }
                }
            }

            if key_step != 0.0 {
                ui.scroll_with_delta_animation(
                    egui::vec2(0.0, -key_step),
                    egui::style::ScrollAnimation::none(),
                );
            }

            frame_info = FrameInfo { relaid_out };
        });

        let offset = scroll_output.state.clamped_offset().y;
        let viewport_height = scroll_output.inner_rect.height();
        let max_offset = (scroll_output.content_size.y - viewport_height).max(0.0);
        self.last_offset = offset;
        self.last_viewport_height = viewport_height;
        self.last_max_offset = max_offset;
        self.last_viewport_rect = scroll_output.inner_rect;

        if let Some(chapter_pos) = retry_chapter
            && (self.chapter_loaded(chapter_pos) || self.request_chapter(chapter_pos, ctx))
        {
            self.pending_jump_chapter = Some(chapter_pos);
        }

        if frame_info.relaid_out {
            // El ancho real difería de la estimación (por ejemplo, al aparecer
            // la barra de scroll). Recolocar en el siguiente frame sin reportar
            // progreso transitorio.
            let anchor = self.zoom_anchor.map(|anchor| ContentAnchor {
                item: anchor.item,
                fraction: anchor.fraction,
            });
            let viewport_y = self
                .zoom_anchor
                .map(|anchor| anchor.viewport_y)
                .unwrap_or(0.0);

            // Si todavía no se aplicó la restauración inicial con el ancho
            // real, recalcularla sobre el layout definitivo (no usar el offset
            // estimado, que podría recortar la página inicial).
            let initial_anchor = if anchor.is_none() && content_anchor.is_none() {
                self.pending_initial_scroll
                    .and_then(|(chapter_pos, page_index)| self.page_item(chapter_pos, page_index))
                    .map(|item| self.layout.anchor_at(self.layout.item_top(item)))
            } else {
                None
            };
            let (anchor, viewport_y) = match restore.or(initial_anchor) {
                Some(anchor) => (anchor, 0.0),
                None => (
                    anchor.or(content_anchor).unwrap_or_else(|| {
                        self.layout.anchor_at(self.pending_scroll.unwrap_or(offset))
                    }),
                    viewport_y,
                ),
            };
            self.pending_scroll = Some(self.offset_for_anchor(anchor, viewport_height, viewport_y));
            ctx.request_repaint();
            return;
        }

        if let Some(target) = cut_short.map(|target| target.min(max_offset))
            && target > offset + 0.5
        {
            self.pending_scroll = Some(target);
            ctx.request_repaint();
            return;
        }

        // El layout quedó estable: el ancla de zoom y la restauración inicial ya
        // se aplicaron con el ancho real.
        self.zoom_anchor = None;
        if let Some(anchor) = restore
            && !self.pages_ready(anchor.item..=anchor.item)
        {
            // Todavía es un hueco: no pisar la posición guardada.
            return;
        }
        self.restoring = None;
        self.pending_initial_scroll = None;

        let Some(item_index) = self.active_page_item(offset, max_offset) else {
            return;
        };
        let height = self.layout.item_height(item_index).max(1.0);
        let above = (offset - self.layout.item_top(item_index)) / height;
        self.permille = (above.clamp(0.0, 1.0) * 1000.0).round() as u16;
        self.report_page(item_index, outcome);
    }

    /// Marca la página del ítem como la actual y reporta el progreso si cambió.
    fn report_page(&mut self, item_index: usize, outcome: &mut ReaderOutcome) {
        self.current_item = Some(item_index);
        let ReaderItem::Page {
            key,
            chapter_pos,
            page_index,
        } = self.items[item_index].clone()
        else {
            return;
        };
        self.current_chapter_pos = chapter_pos;
        self.current_page = page_index;
        // El progreso local se guarda en el ítem del capítulo visible.
        if let ReaderSession::Local(local) = &self.session {
            let item = &local.chapters[chapter_pos];
            self.item_id.clone_from(&item.id);
            self.title.clone_from(&item.title);
        }

        let (_, _, chapter_total) = self.chapter_meta(chapter_pos);
        let report_key = (chapter_pos, page_index, chapter_total, self.permille);
        if self.last_reported != Some(report_key) {
            self.last_reported = Some(report_key);
            let (chapter_id, chapter_name, total) = self.chapter_meta(chapter_pos);
            outcome.progress = Some(ReaderProgress {
                chapter_id,
                chapter_index: chapter_pos,
                chapter_name,
                page: page_index as u32,
                total_pages: total.max(1) as u32,
                permille: self.permille,
            });
        }

        // La ventana protegida de la caché (±7 páginas) garantiza al menos 15
        // páginas alrededor de la activa.
        self.cache
            .evict(key.saturating_sub(1), key.saturating_add(1));
    }

    /// Colores alrededor de las páginas.
    fn paper(&self) -> Paper {
        paper(self.view.background).unwrap_or(Paper {
            bg: READER_BG,
            text: READER_TEXT,
            muted: READER_MUTED,
        })
    }

    /// Dibuja la página del ítem, o su estado de carga o error.
    fn draw_page_slot(
        &self,
        painter: &egui::Painter,
        item: usize,
        rect: Rect,
        lang: Language,
    ) -> bool {
        let Some(ReaderItem::Page {
            key, page_index, ..
        }) = self.items.get(item)
        else {
            return false;
        };
        let tint = filter_tint(self.view.filter, self.view.filter_strength);
        if self
            .cache
            .draw_page(painter, *key, rect, self.page_uv(*key), tint)
        {
            return true;
        }
        let page_number = page_index + 1;
        let (fill, rounding, message, size, color) = match self.failed_pages.get(key) {
            Some(error) => (
                READER_ERROR_PLACEHOLDER,
                6.0,
                truncate_chars(
                    &format!("{} {page_number}: {error}", lang.pick("Página", "Page")),
                    140,
                ),
                15.0,
                READER_TEXT,
            ),
            None => (
                READER_PAGE_PLACEHOLDER,
                0.0,
                format!(
                    "{} {page_number}…",
                    lang.pick("Cargando página", "Loading page")
                ),
                14.0,
                READER_MUTED,
            ),
        };
        painter.rect_filled(rect, rounding, fill);
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            message,
            egui::FontId::proportional(size),
            color,
        );
        false
    }

    /// Página dibujada más su capa de resaltado.
    fn draw_page_marked(
        &mut self,
        ui: &Ui,
        painter: &egui::Painter,
        item: usize,
        rect: Rect,
        lang: Language,
    ) {
        if !self.draw_page_slot(painter, item, rect, lang) {
            return;
        }
        let Some(&ReaderItem::Page {
            key,
            chapter_pos,
            page_index,
        }) = self.items.get(item)
        else {
            return;
        };
        let Some(doc) = self.doc_key(chapter_pos) else {
            return;
        };
        let uv = self.page_uv(key);
        self.highlighter.page(
            ui,
            Placement { rect, uv },
            &doc,
            page_index as u32,
            &mut self.highlights,
        );
    }

    /// A qué título o capítulo pertenecen los trazos.
    fn doc_key(&self, chapter_pos: usize) -> Option<String> {
        match &self.session {
            ReaderSession::Local(local) => {
                local.chapters.get(chapter_pos).map(|item| item.id.clone())
            }
            ReaderSession::Remote(remote) => remote
                .chapters
                .get(chapter_pos)
                .map(|chapter| format!("remote:{}:chapter:{}", remote.server, chapter.id)),
        }
    }

    /// Barra flotante del resaltador, mientras está prendido.
    fn highlight_tools(&mut self, ctx: &Context, lang: Language, palette: &Palette) {
        if !self.highlighter.on() {
            self.confirm_clear = false;
            return;
        }
        let doc = self.doc_key(self.current_chapter_pos);
        let page = self.current_page as u32;
        let tool = &mut self.highlighter;
        egui::Area::new(egui::Id::unique("koma_highlight_tools"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, -64.0))
            .fade_in(false)
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(palette.reader_bar(self.view.solid_bars))
                    .stroke(egui::Stroke::new(1.0, palette.border_strong))
                    .corner_radius(RADIUS_CARD)
                    .inner_margin(egui::Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let names = [
                                lang.pick("Amarillo", "Yellow"),
                                lang.pick("Verde", "Green"),
                                lang.pick("Celeste", "Blue"),
                                lang.pick("Rosa", "Pink"),
                            ];
                            for (index, name) in names.into_iter().enumerate() {
                                let selected =
                                    tool.tool == Tool::Pen && usize::from(tool.color) == index;
                                if swatch(ui, COLORS[index], name, selected, palette) {
                                    tool.color = index as u8;
                                    tool.tool = Tool::Pen;
                                }
                            }
                            ui.separator();
                            let labels = [
                                lang.pick("Fino", "Thin"),
                                lang.pick("Medio", "Medium"),
                                lang.pick("Grueso", "Thick"),
                            ];
                            for (width, label) in WIDTHS.into_iter().zip(labels) {
                                let button = compact_button(label, palette);
                                if ui.add(button.selected(tool.width == width)).clicked() {
                                    tool.width = width;
                                }
                            }
                            ui.separator();
                            let slider = egui::Slider::new(&mut tool.opacity, 20..=70).suffix("%");
                            ui.add(slider)
                                .on_hover_text(lang.pick("Opacidad", "Opacity"));
                        });
                        ui.horizontal(|ui| {
                            let erasing = tool.tool == Tool::Eraser;
                            let eraser = compact_button(lang.pick("Borrador", "Eraser"), palette);
                            if ui.add(eraser.selected(erasing)).clicked() {
                                tool.tool = if erasing { Tool::Pen } else { Tool::Eraser };
                            }
                            if let Some(doc) = &doc {
                                let label = lang.pick("Borrar página", "Clear page");
                                if ui.add(compact_button(label, palette)).clicked() {
                                    tool.clear(&mut self.highlights, doc, Some(page));
                                }
                                let label = if self.confirm_clear {
                                    lang.pick("¿Borrar todo el capítulo?", "Clear whole chapter?")
                                } else {
                                    lang.pick("Borrar capítulo", "Clear chapter")
                                };
                                if ui.add(compact_button(label, palette)).clicked() {
                                    if self.confirm_clear {
                                        tool.clear(&mut self.highlights, doc, None);
                                    }
                                    self.confirm_clear = !self.confirm_clear;
                                }
                            }
                            let done = compact_button(lang.pick("Listo", "Done"), palette);
                            if ui.add(done).clicked() {
                                tool.tool = Tool::Off;
                            }
                        });
                    });
            });
    }

    /// Carga páginas visibles y precarga las cercanas.
    fn ensure_pages_loaded(&mut self, ctx: &Context, visible_first: usize, visible_last: usize) {
        if self.items.is_empty() {
            return;
        }
        let start = visible_first.saturating_sub(PREFETCH_ITEM_WINDOW.min(PREFETCH_BEFORE + 4));
        let end = visible_last
            .saturating_add(PREFETCH_ITEM_WINDOW.min(PREFETCH_AFTER + 3))
            .min(self.items.len().saturating_sub(1));

        let mut visible_keys = Vec::new();
        let mut prefetch_keys = Vec::new();
        let last_visible = visible_last.min(self.items.len() - 1);
        for item in self.items.iter().take(last_visible + 1).skip(visible_first) {
            if let ReaderItem::Page { key, .. } = item {
                visible_keys.push(*key);
            }
        }
        for (index, item) in self.items.iter().enumerate().take(end + 1).skip(start) {
            if index >= visible_first && index <= visible_last {
                continue;
            }
            if let ReaderItem::Page { key, .. } = item {
                prefetch_keys.push(*key);
            }
        }

        let mut visible_remote = Vec::new();
        let mut prefetch_remote = Vec::new();
        let mut local_keys = Vec::new();
        for (keys, is_prefetch) in [(visible_keys, false), (prefetch_keys, true)] {
            for key in keys {
                if self.cache.contains(key) || self.failed_pages.contains_key(&key) {
                    continue;
                }
                match &self.session {
                    ReaderSession::Remote(remote) => {
                        if let Some(url) = remote.urls.get(&key) {
                            if is_prefetch {
                                prefetch_remote.push((key, url.clone()));
                            } else {
                                visible_remote.push((key, url.clone()));
                            }
                        }
                    }
                    ReaderSession::Local(_) => local_keys.push(key),
                }
            }
        }

        if let Some(loader) = self.remote_loader.as_mut() {
            // Descarta prefetch viejo; lo visible entra con prioridad alta y
            // puede promover una página que ya estuviera en prefetch.
            loader.cancel_prefetch();
            for (key, url) in visible_remote {
                loader.request(key, url, PagePriority::Visible);
            }
            for (key, url) in prefetch_remote {
                loader.request(key, url, PagePriority::Prefetch);
            }
        }

        if let ReaderSession::Local(local) = &mut self.session {
            // `local_keys` trae primero las visibles.
            for key in local_keys {
                if local.in_flight.len() >= LOCAL_IN_FLIGHT {
                    break;
                }
                if local.in_flight.contains(&key) {
                    continue;
                }
                let (source, page) = match local_page(local, key) {
                    Ok((source, page)) => (Arc::clone(source), page),
                    Err(error) => {
                        self.failed_pages.insert(key, error);
                        continue;
                    }
                };
                local.in_flight.insert(key);
                let tx = local.tx.clone();
                let ctx = ctx.clone();
                let invert = Arc::clone(&self.invert);
                local.pool.spawn(move || {
                    let result = source
                        .rgba(page)
                        .map(|image| PageImage::new(image, invert.load(Ordering::Relaxed)));
                    let _ = tx.send(LocalMsg::Page { key, result });
                    ctx.request_repaint();
                });
            }
        }
    }

    /// Al acercarse al final del último capítulo cargado, pide el siguiente en
    /// segundo plano. Si falló antes, no reintenta automáticamente.
    fn maybe_request_next_chapter(&mut self, ctx: &Context, viewport_bottom: f32) {
        let Some(ReaderItem::NextChapter { chapter_pos }) = self.items.last().cloned() else {
            return;
        };
        let separator_top = self.layout.item_top(self.items.len() - 1);
        if separator_top > viewport_bottom + NEXT_PREFETCH_DISTANCE {
            return;
        }
        self.prefetch_chapter(chapter_pos, ctx);
    }

    /// Pide un capítulo que aún no está; los que fallaron no se reintentan solos.
    fn prefetch_chapter(&mut self, chapter_pos: usize, ctx: &Context) {
        if self.chapter_loaded(chapter_pos) {
            return;
        }
        let should_request = match &self.session {
            ReaderSession::Remote(remote) => {
                !remote.errors.contains_key(&chapter_pos)
                    && !remote.pending_fetch.contains(&chapter_pos)
            }
            ReaderSession::Local(local) => {
                !local.errors.contains_key(&chapter_pos)
                    && local.pending.is_none()
                    && local.loading.is_none()
            }
        };
        if should_request {
            self.request_chapter(chapter_pos, ctx);
        }
    }
}

/// Abre un ítem local y registra sus páginas con claves desde `first_key`.
fn open_local_chapter(
    item: &LibraryItem,
    first_key: usize,
    aspects: &mut HashMap<usize, f32>,
    failed_pages: &mut HashMap<usize, String>,
) -> Result<(PageSource, Vec<usize>), String> {
    let source = PageSource::open(item)?;
    if let PageSource::Pdf(doc) = &source {
        // Un PDF se lee recién acá: que el aviso diga qué le pasa.
        doc.page_count()?;
    }
    if source.len() == 0 {
        return Err("no hay páginas para mostrar".to_owned());
    }
    let mut page_keys = Vec::with_capacity(source.len());
    for page in 0..source.len() {
        let key = first_key + page;
        let aspect = match source.dimensions(page) {
            Ok((width, height)) if width > 0 && height > 0 => {
                (height as f32 / width as f32).clamp(0.02, 200.0)
            }
            Ok(_) => {
                failed_pages.insert(key, "dimensiones inválidas".to_owned());
                FALLBACK_ASPECT
            }
            Err(error) => {
                failed_pages.insert(key, error);
                FALLBACK_ASPECT
            }
        };
        aspects.insert(key, aspect);
        page_keys.push(key);
    }
    Ok((source, page_keys))
}

/// Fuente y número de página de una clave de caché local.
fn local_page(local: &LocalSession, key: usize) -> Result<(&Arc<PageSource>, usize), String> {
    local
        .loaded
        .iter()
        .find_map(|slot| {
            let page = slot.page_keys.iter().position(|&other| other == key)?;
            Some((local.sources.get(&slot.chapter_pos)?, page))
        })
        .ok_or_else(|| format!("página {key} fuera de rango"))
}

fn normalize_zoom(zoom: f32) -> f32 {
    normalize_reader_zoom(zoom)
}

fn zoom_percent(zoom: f32) -> i32 {
    (zoom * 100.0).round() as i32
}

/// Ancho lógico de la columna de lectura: `PAGE_BASE_WIDTH × zoom`, sin pasar
/// el ancho del viewport (todo en puntos lógicos de egui). No debe
/// multiplicarse por `pixels_per_point`: egui ya convierte puntos a píxeles al
/// teselar y hacerlo aquí produciría doble escala en pantallas HiDPI.
fn column_width_for(viewport_width: f32, zoom: f32) -> f32 {
    // shortcut: en ventanas angostas los pasos por encima del ancho disponible
    // no se ven; si molesta, limitar el zoom efectivo al que entra.
    (PAGE_BASE_WIDTH * normalize_zoom(zoom))
        .min(viewport_width)
        .max(64.0)
}

fn normalize_pages(pages: Vec<String>) -> Vec<String> {
    pages
        .into_iter()
        .map(|url| url.trim().to_owned())
        .filter(|url| !url.is_empty())
        .collect()
}

fn draw_between_separator(
    painter: &egui::Painter,
    rect: Rect,
    next_chapter_name: &str,
    paper: Paper,
    lang: Language,
) {
    let y = rect.center().y;
    let label = format!(
        "{} · {}",
        lang.pick("Capítulo siguiente", "Next chapter"),
        truncate_chars(next_chapter_name, 46)
    );
    let font = egui::FontId::proportional(12.0);
    let galley = painter.layout_no_wrap(label.clone(), font, paper.muted);
    let text_width = galley.size().x.min(rect.width() * 0.82);
    let gap = 14.0;
    let line_y = y;
    if rect.width() > text_width + 60.0 {
        let left_start = rect.left() + 18.0;
        let left_end = (rect.center().x - text_width * 0.5 - gap).max(left_start);
        let right_start = (rect.center().x + text_width * 0.5 + gap).min(rect.right() - 18.0);
        let right_end = rect.right() - 18.0;
        let stroke = egui::Stroke::new(1.0, READER_RULE);
        if left_end > left_start {
            painter.line_segment(
                [egui::pos2(left_start, line_y), egui::pos2(left_end, line_y)],
                stroke,
            );
        }
        if right_end > right_start {
            painter.line_segment(
                [
                    egui::pos2(right_start, line_y),
                    egui::pos2(right_end, line_y),
                ],
                stroke,
            );
        }
    }
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label.clone(),
        egui::FontId::proportional(12.0),
        paper.muted,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_next_separator(
    painter: &egui::Painter,
    rect: Rect,
    next_chapter_name: &str,
    pending: bool,
    error: Option<&str>,
    paper: Paper,
    lang: Language,
    hovered: bool,
) {
    let stroke = egui::Stroke::new(1.0, READER_RULE);
    let y = rect.center().y;
    painter.line_segment(
        [
            egui::pos2(rect.left() + 18.0, y),
            egui::pos2(rect.right() - 18.0, y),
        ],
        stroke,
    );

    let (label, color) = if let Some(error) = error {
        (
            format!(
                "{} {} · {}: {}",
                lang.pick("No se pudo cargar", "Could not load"),
                truncate_chars(next_chapter_name, 34),
                lang.pick("hacé clic para reintentar", "click to retry"),
                truncate_chars(error, 64)
            ),
            // El fondo del lector es oscuro en los dos temas.
            Palette::for_mode(true).warn,
        )
    } else if pending {
        (
            format!(
                "{} {}…",
                lang.pick("Cargando", "Loading"),
                truncate_chars(next_chapter_name, 40)
            ),
            paper.muted,
        )
    } else {
        (
            format!(
                "{} · {}",
                lang.pick("Seguir con", "Continue with"),
                truncate_chars(next_chapter_name, 44)
            ),
            if hovered { paper.text } else { paper.muted },
        )
    };

    let galley = painter.layout_no_wrap(label, egui::FontId::proportional(12.5), color);
    let text_rect =
        egui::Rect::from_center_size(rect.center(), galley.size() + egui::vec2(18.0, 6.0));
    painter.rect_filled(text_rect, 6.0, paper.bg);
    painter.galley(
        egui::pos2(
            rect.center().x - galley.size().x * 0.5,
            rect.center().y - galley.size().y * 0.5,
        ),
        galley,
        color,
    );
}

/// Factor sobre el desplazamiento de egui (40 puntos por muesca) para que
/// cada muesca avance `step` de la ventana. El touchpad no se escala.
pub(super) fn wheel_multiplier(ctx: &Context, in_lines: &mut bool, height: f32, step: f32) -> f32 {
    ctx.input(|input| {
        for event in &input.events {
            if let egui::Event::MouseWheel { unit, .. } = event {
                *in_lines = *unit == egui::MouseWheelUnit::Line;
            }
        }
    });
    if !*in_lines {
        return 1.0;
    }
    let line_speed = ctx.options(|options| options.input_options.line_scroll_speed);
    height.max(100.0) * step / line_speed.max(1.0)
}

pub(super) fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let mut truncated: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    truncated.push('…');
    truncated
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::models::ItemType;
    use crate::core::settings::PageFit;
    use crate::core::storage::path_to_storage;
    use chrono::Utc;
    use eframe::egui::{
        Event, FullOutput, Key, Modifiers, MouseWheelSource, MouseWheelUnit, Pos2, RawInput,
        TouchPhase, Vec2, ViewportCommand, ViewportId,
    };
    use image::{Rgba, RgbaImage};
    use std::fs;
    use std::io::{Cursor, Read, Write};
    use std::net::TcpListener;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn test_palette() -> Palette {
        Palette::for_mode(true)
    }

    fn temp_dir(test_name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "koma-reader-{test_name}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_pages(dir: &std::path::Path, count: usize, width: u32, height: u32) {
        let image = RgbaImage::from_pixel(width, height, Rgba([90, 110, 150, 255]));
        for page in 1..=count {
            image.save(dir.join(format!("{page}.png"))).unwrap();
        }
    }

    fn item_for(path: &std::path::Path, last_page: u32, total_pages: u32) -> LibraryItem {
        LibraryItem {
            id: "reader-test".into(),
            title: "Reader Test".into(),
            path: path_to_storage(path),
            item_type: ItemType::Manhwa,
            last_chapter: None,
            last_page,
            total_pages,
            updated_at: Utc::now(),
            opened_at: None,
            author: None,
            chapter_permille: 0,
        }
    }

    /// Pulsa una tecla y deja terminar el desplazamiento animado. Devuelve el
    /// último resultado que reportó progreso.
    fn press(ctx: &Context, reader: &mut ReaderState, event: Event) -> ReaderOutcome {
        let (mut last, _) = frame(ctx, reader, vec![event]);
        for _ in 0..40 {
            let (outcome, _) = frame(ctx, reader, Vec::new());
            if outcome.progress.is_some() {
                last = outcome;
            }
        }
        last
    }

    #[test]
    fn reading_keys_page_through_and_jump_to_chapter_ends() {
        let dir = temp_dir("keys");
        write_pages(&dir, 6, 60, 90);
        let ctx = Context::default();
        let mut reader = ReaderState::open(&ctx, &item_for(&dir, 0, 6)).unwrap();
        for _ in 0..4 {
            let _ = frame(&ctx, &mut reader, Vec::new());
        }
        let step = reader.last_viewport_height * DEFAULT_SCROLL_STEP;
        let shifted = Event::Key {
            key: Key::Space,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::SHIFT,
        };

        let _ = frame(&ctx, &mut reader, vec![key_event(Key::Space)]);
        assert!(
            reader.last_offset > 0.0 && reader.last_offset < step,
            "el salto se anima"
        );
        for _ in 0..40 {
            let _ = frame(&ctx, &mut reader, Vec::new());
        }
        assert!((reader.last_offset - step).abs() < 2.0);
        press(&ctx, &mut reader, shifted);
        assert!(reader.last_offset.abs() < 2.0);
        press(&ctx, &mut reader, key_event(Key::PageDown));
        assert!((reader.last_offset - step).abs() < 2.0);
        press(&ctx, &mut reader, key_event(Key::PageUp));
        assert!(reader.last_offset.abs() < 2.0);
        press(&ctx, &mut reader, key_event(Key::End));
        assert!((reader.last_offset - reader.last_max_offset).abs() < 2.0);
        assert_eq!(reader.current_page(), 5);
        press(&ctx, &mut reader, key_event(Key::Home));
        assert!(reader.last_offset.abs() < 2.0);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn cascade_reopens_at_the_same_height_inside_the_page() {
        let dir = temp_dir("exact-place");
        write_pages(&dir, 4, 60, 600);
        let ctx = Context::default();
        let mut item = item_for(&dir, 0, 4);
        let mut reader = ReaderState::open(&ctx, &item).unwrap();
        settle(&ctx, &mut reader);
        for _ in 0..6 {
            press(&ctx, &mut reader, key_event(Key::PageDown));
        }
        settle(&ctx, &mut reader);
        let left = reader.last_offset;
        let saved = reader.current_progress();
        assert!(saved.permille > 0, "quedó a mitad de página");

        item.set_book_progress(saved.page, saved.total_pages, saved.permille);
        let ctx = Context::default();
        let mut reader = ReaderState::open(&ctx, &item).unwrap();
        settle(&ctx, &mut reader);
        let page_height = reader.layout.item_height(saved.page as usize);
        assert!((reader.last_offset - left).abs() <= page_height / 1000.0 + 1.0);
        assert_eq!(reader.current_progress().permille, saved.permille);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn local_pages_say_loading_while_they_decode() {
        let dir = temp_dir("local-loading");
        write_pages(&dir, 3, 60, 90);
        let ctx = Context::default();
        let mut reader = ReaderState::open(&ctx, &item_for(&dir, 0, 3)).unwrap();
        let (_, output) = frame(&ctx, &mut reader, Vec::new());
        assert!(output.shapes.iter().any(|clipped| matches!(
            &clipped.shape,
            egui::Shape::Text(text) if text.galley.text().starts_with("Cargando página")
        )));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn local_items_open_in_background() {
        let dir = temp_dir("opening");
        write_pages(&dir, 3, 60, 90);
        let ctx = Context::default();
        let opening = LocalOpening::start(&ctx, item_for(&dir, 0, 3));
        let reader = loop {
            if let Some(result) = opening.poll(&ctx, DEFAULT_READER_ZOOM) {
                break result.unwrap();
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(reader.item_id(), opening.item().id);
        fs::remove_dir_all(&dir).unwrap();
    }

    fn settle(ctx: &Context, reader: &mut ReaderState) {
        for _ in 0..40 {
            frame(ctx, reader, Vec::new());
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn wheel(delta_y: f32) -> Vec<Event> {
        vec![
            Event::PointerMoved(Pos2::new(450.0, 400.0)),
            Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta: Vec2::new(0.0, delta_y),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
                modifiers: Modifiers::NONE,
            },
        ]
    }

    fn click(x: f32) -> [Vec<Event>; 2] {
        let pos = Pos2::new(x, 400.0);
        let button = |pressed| Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        [
            vec![Event::PointerMoved(pos), button(true)],
            vec![button(false)],
        ]
    }

    #[test]
    fn paged_reading_turns_by_keys_wheel_and_click_in_manga_order() {
        let dir = temp_dir("paged");
        write_pages(&dir, 6, 60, 90);
        let ctx = Context::default();
        let mut reader = ReaderState::open(&ctx, &item_for(&dir, 0, 6)).unwrap();
        reader.set_paged(Some(PagedPrefs::default()));
        settle(&ctx, &mut reader);
        assert_eq!(reader.current_page(), 0);

        // Derecha a izquierda: la flecha izquierda avanza.
        press(&ctx, &mut reader, key_event(Key::ArrowLeft));
        assert_eq!(reader.current_page(), 1);
        press(&ctx, &mut reader, key_event(Key::ArrowRight));
        assert_eq!(reader.current_page(), 0);
        press(&ctx, &mut reader, key_event(Key::Space));
        assert_eq!(reader.current_page(), 1);
        frame(&ctx, &mut reader, wheel(-1.0));
        settle(&ctx, &mut reader);
        assert_eq!(reader.current_page(), 2);
        for events in click(100.0) {
            frame(&ctx, &mut reader, events);
        }
        settle(&ctx, &mut reader);
        assert_eq!(reader.current_page(), 3);
        press(&ctx, &mut reader, key_event(Key::End));
        assert_eq!(reader.current_page(), 5);

        // Doble página: se avanza de a dos y cuenta la última visible.
        press(&ctx, &mut reader, key_event(Key::Home));
        reader.set_paged(Some(PagedPrefs {
            double: true,
            ..PagedPrefs::default()
        }));
        let turned = press(&ctx, &mut reader, key_event(Key::Space));
        assert_eq!(reader.current_page(), 1);
        assert_eq!(turned.progress.unwrap().page, 2);
        press(&ctx, &mut reader, key_event(Key::Space));
        assert_eq!(reader.current_page(), 3);

        // Volver a continuo conserva la página.
        reader.set_paged(None);
        settle(&ctx, &mut reader);
        assert_eq!(reader.current_page(), 3);

        // Si la segunda hoja resulta apaisada, la primera sigue en pantalla.
        reader.set_paged(Some(PagedPrefs {
            double: true,
            ..PagedPrefs::default()
        }));
        settle(&ctx, &mut reader);
        assert_eq!(reader.current_page(), 3);
        let wide = reader.slots()[0].page_keys[4];
        reader.aspects.insert(wide, 0.5);
        settle(&ctx, &mut reader);
        assert_eq!(reader.current_page(), 3);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn paged_fit_width_scrolls_before_turning_and_crosses_chapters_both_ways() {
        let root = temp_dir("paged-series");
        let series: Vec<LibraryItem> = ["1", "2"]
            .iter()
            .map(|name| {
                let dir = root.join(name);
                fs::create_dir_all(&dir).unwrap();
                write_pages(&dir, 2, 60, 90);
                LibraryItem {
                    id: format!("chapter-{name}"),
                    title: format!("Capítulo {name}"),
                    ..item_for(&dir, 0, 2)
                }
            })
            .collect();
        let ctx = Context::default();
        let mut reader = ReaderState::open(&ctx, &series[0]).unwrap();
        reader.set_series(series);
        reader.set_paged(Some(PagedPrefs {
            fit: PageFit::Width,
            ..PagedPrefs::default()
        }));
        settle(&ctx, &mut reader);

        // La página (casi 900×1350) no entra: primero se desplaza.
        let mut presses = 0;
        while reader.current_page() == 0 && presses < 10 {
            press(&ctx, &mut reader, key_event(Key::Space));
            presses += 1;
        }
        assert_eq!(reader.current_page(), 1);
        assert!(
            presses > 1,
            "pasó de página sin desplazarse: {presses} pulsación"
        );
        for _ in 0..10 {
            if reader.item_id() == "chapter-2" {
                break;
            }
            press(&ctx, &mut reader, key_event(Key::Space));
            settle(&ctx, &mut reader);
        }
        assert_eq!(reader.item_id(), "chapter-2");

        press(&ctx, &mut reader, key_event(Key::Home));
        press(&ctx, &mut reader, key_event(Key::K));
        settle(&ctx, &mut reader);
        assert_eq!(reader.item_id(), "chapter-1");
        assert_eq!(reader.current_page(), 1);
        let _ = fs::remove_dir_all(root);
    }

    fn key_event(key: Key) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }
    }

    fn frame(
        ctx: &Context,
        reader: &mut ReaderState,
        events: Vec<Event>,
    ) -> (ReaderOutcome, FullOutput) {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(900.0, 700.0))),
            events,
            ..Default::default()
        };
        let mut outcome = ReaderOutcome::default();
        let mut output = ctx.run_ui(input, |ui| {
            outcome = reader.show(ui, Language::Es, &test_palette());
        });
        // En una prueba sin GPU no se aplican los deltas de textura.
        output.textures_delta.clear();
        (outcome, output)
    }

    fn viewport_commands(output: &FullOutput) -> Vec<ViewportCommand> {
        output
            .viewport_output
            .get(&ViewportId::ROOT)
            .map(|viewport| viewport.commands.clone())
            .unwrap_or_default()
    }

    fn png_bytes(width: u32, height: u32) -> Vec<u8> {
        let image = RgbaImage::from_pixel(width, height, Rgba([80, 120, 160, 255]));
        let mut cursor = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image)
            .write_to(&mut cursor, image::ImageFormat::Png)
            .unwrap();
        cursor.into_inner()
    }

    fn spawn_page_server(pages: Vec<Vec<u8>>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let pages = Arc::new(pages);

        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else {
                    break;
                };
                let pages = Arc::clone(&pages);
                std::thread::spawn(move || {
                    let mut buffer = [0_u8; 4096];
                    let Ok(read) = stream.read(&mut buffer) else {
                        return;
                    };
                    let request = String::from_utf8_lossy(&buffer[..read]);
                    let path = request.split_whitespace().nth(1).unwrap_or("/");
                    let index = path
                        .trim_start_matches("/page/")
                        .trim_end_matches(".png")
                        .parse::<usize>()
                        .unwrap_or(usize::MAX);
                    let (status, body): (&str, &[u8]) = match pages.get(index) {
                        Some(body) => ("200 OK", body.as_slice()),
                        None => ("404 Not Found", b""),
                    };
                    let header = format!(
                        "HTTP/1.1 {status}\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(header.as_bytes());
                    let _ = stream.write_all(body);
                });
            }
        });

        format!("http://{address}")
    }

    #[test]
    fn reader_restores_reports_initial_navigates_fullscreen_and_goes_back() {
        let dir = temp_dir("navigation");
        write_pages(&dir, 6, 60, 30);
        let item = item_for(&dir, 1, 6);
        let ctx = Context::default();
        let mut reader = ReaderState::open(&ctx, &item).unwrap();

        // Deja estabilizar el layout y la restauración de last_page = 1.
        let mut initial_progress = None;
        for _ in 0..4 {
            let (outcome, _) = frame(&ctx, &mut reader, Vec::new());
            if initial_progress.is_none() {
                initial_progress = outcome.progress;
            }
        }
        assert_eq!(reader.current_page(), 1);
        let initial = initial_progress.expect("abrir un ítem debe registrarlo en el historial");
        assert_eq!(initial.page, 1);
        assert_eq!(initial.chapter_id, None);
        assert_eq!(initial.total_pages, 6);

        // J avanza; debe cambiar la página y reportar progreso.
        let outcome = press(&ctx, &mut reader, key_event(Key::J));
        let page_after_j = reader.current_page();
        assert!(page_after_j > 1, "J debe avanzar de página");
        assert_eq!(
            outcome.progress.as_ref().map(|p| p.page),
            Some(page_after_j as u32)
        );

        // K retrocede.
        let outcome = press(&ctx, &mut reader, key_event(Key::K));
        let page_after_k = reader.current_page();
        assert!(page_after_k < page_after_j, "K debe retroceder de página");
        assert!(
            page_after_k >= 1,
            "K no debe saltar antes de la página restaurada"
        );
        assert_eq!(
            outcome.progress.as_ref().map(|p| p.page),
            Some(page_after_k as u32)
        );

        // Flecha abajo también avanza.
        press(&ctx, &mut reader, key_event(Key::ArrowDown));
        assert!(reader.current_page() > page_after_k);

        // F activa pantalla completa.
        let (_, output) = frame(&ctx, &mut reader, vec![key_event(Key::F)]);
        assert!(
            viewport_commands(&output)
                .iter()
                .any(|command| matches!(command, ViewportCommand::Fullscreen(true)))
        );

        // Esc primero sale de pantalla completa; el segundo cierra el lector.
        let (outcome, output) = frame(&ctx, &mut reader, vec![key_event(Key::Escape)]);
        assert!(!outcome.back);
        assert!(
            viewport_commands(&output)
                .iter()
                .any(|command| matches!(command, ViewportCommand::Fullscreen(false)))
        );
        let (outcome, _) = frame(&ctx, &mut reader, vec![key_event(Key::Escape)]);
        assert!(outcome.back);

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn remote_reader_defaults_to_80_percent_and_reports_initial_progress() {
        let base = spawn_page_server(vec![png_bytes(100, 50); 6]);
        let urls = (0..6)
            .map(|page| format!("{base}/page/{page}.png"))
            .collect::<Vec<_>>();
        let ctx = Context::default();
        let open = RemoteChapterOpen {
            server: base.clone(),
            manga_id: 10,
            manga_title: "Serie".into(),
            chapters: vec![RemoteChapterInfo {
                number: None,
                id: 55,
                name: "Capítulo 1".into(),
            }],
            start_chapter_id: 55,
            start_chapter_name: "Capítulo 1".into(),
            pages: urls,
        };
        let mut reader = ReaderState::open_remote(&ctx, open, 1).unwrap();
        assert!((reader.zoom() - 0.80).abs() < 0.001, "zoom inicial 0.80x");

        let mut progress = None;
        let mut loaded = false;
        for _ in 0..250 {
            let (outcome, _) = frame(&ctx, &mut reader, Vec::new());
            if outcome.progress.is_some() {
                progress = outcome.progress;
            }
            if reader.cache.contains(0)
                && reader.cache.contains(1)
                && (reader.aspects.get(&1).copied().unwrap_or(0.0) - 0.5).abs() < 0.01
                && reader
                    .remote_loader
                    .as_ref()
                    .is_some_and(|loader| loader.pending.is_empty())
            {
                loaded = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }

        assert!(
            loaded,
            "las páginas remotas deben descargarse en segundo plano"
        );
        assert_eq!(reader.current_page(), 1, "debe restaurar la página inicial");
        let initial = progress.expect("la primera lectura remota debe reportar progreso");
        assert_eq!(initial.chapter_id, Some(55));
        assert_eq!(initial.chapter_name, "Capítulo 1");
        assert_eq!(initial.page, 1);
        assert_eq!(initial.total_pages, 6);

        // Con las páginas ya cargadas, J avanza y reporta progreso.
        let outcome = press(&ctx, &mut reader, key_event(Key::J));
        assert!(reader.current_page() > 1, "J debe avanzar en modo remoto");
        assert_eq!(
            outcome.progress.as_ref().map(|p| p.page),
            Some(reader.current_page() as u32)
        );
    }

    #[test]
    fn zoom_steps_stay_between_050_and_200() {
        let dir = temp_dir("zoom");
        write_pages(&dir, 3, 60, 90);
        let item = item_for(&dir, 0, 3);
        let ctx = Context::default();
        let mut reader = ReaderState::open(&ctx, &item).unwrap();
        for _ in 0..3 {
            frame(&ctx, &mut reader, Vec::new());
        }
        assert!((reader.zoom() - 0.80).abs() < 0.001);

        let mut outcome = ReaderOutcome::default();
        reader.set_zoom_from_button(0.95, &mut outcome);
        assert!((reader.zoom() - 0.95).abs() < 0.001);
        assert_eq!(outcome.zoom_changed, Some(0.95));

        let mut outcome = ReaderOutcome::default();
        reader.set_zoom_from_button(5.0, &mut outcome);
        assert!((reader.zoom() - 2.0).abs() < 0.001);

        let mut outcome = ReaderOutcome::default();
        reader.set_zoom_from_button(0.1, &mut outcome);
        assert!((reader.zoom() - 0.5).abs() < 0.001);

        let mut outcome = ReaderOutcome::default();
        reader.set_zoom_from_button(DEFAULT_READER_ZOOM, &mut outcome);
        assert!((reader.zoom() - 0.80).abs() < 0.001);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn layout_maps_offsets_to_pages_and_separators() {
        let mut layout = ReaderLayout::default();
        let specs = [
            ItemSpec::Page(1.0),
            ItemSpec::Page(2.0),
            ItemSpec::Separator,
            ItemSpec::Page(0.5),
        ];
        assert!(layout.recompute(&specs, 100.0));
        assert_eq!(
            layout.total_height(),
            100.0 + 200.0 + SEPARATOR_HEIGHT + 50.0
        );
        assert_eq!(layout.item_top(0), 0.0);
        assert_eq!(layout.item_top(1), 100.0);
        assert_eq!(layout.item_top(2), 300.0);
        assert_eq!(layout.item_top(3), 300.0 + SEPARATOR_HEIGHT);

        assert_eq!(layout.item_at(0.0), 0);
        assert_eq!(layout.item_at(99.9), 0);
        assert_eq!(layout.item_at(100.0), 1);
        assert_eq!(layout.item_at(299.9), 1);
        assert_eq!(layout.item_at(300.0), 2);
        assert_eq!(layout.item_at(300.0 + SEPARATOR_HEIGHT - 0.1), 2);
        assert_eq!(layout.item_at(9999.0), 3);

        assert_eq!(layout.visible_range(50.0, 150.0), (0, 1));
        let (first, last) = layout.visible_range(299.0, 300.0 + SEPARATOR_HEIGHT + 0.5);
        assert_eq!((first, last), (1, 3));

        // El mismo ancho no invalida el layout; uno distinto sí.
        assert!(!layout.recompute(&specs, 100.0));
        assert!(layout.recompute(&specs, 200.0));
        assert_eq!(layout.item_top(1), 200.0);
    }

    fn read_http_request(stream: &mut std::net::TcpStream) -> (String, Vec<u8>) {
        let mut buffer = Vec::new();
        let mut chunk = [0_u8; 4096];
        let header_end = loop {
            let read = stream.read(&mut chunk).unwrap_or(0);
            if read == 0 {
                return (String::new(), Vec::new());
            }
            buffer.extend_from_slice(&chunk[..read]);
            if let Some(position) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
                break position + 4;
            }
        };
        let headers = String::from_utf8_lossy(&buffer[..header_end]).to_string();
        let content_length = headers
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                if name.trim().eq_ignore_ascii_case("content-length") {
                    value.trim().parse::<usize>().ok()
                } else {
                    None
                }
            })
            .unwrap_or(0);
        while buffer.len() < header_end + content_length {
            let read = stream.read(&mut chunk).unwrap_or(0);
            if read == 0 {
                break;
            }
            buffer.extend_from_slice(&chunk[..read]);
        }
        (headers, buffer[header_end..].to_vec())
    }

    /// Servidor de prueba que sirve páginas PNG y responde `fetchChapterPages`
    /// por GraphQL para dos capítulos (55: 3 páginas, 56: 2 páginas).
    fn spawn_multi_chapter_server() -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else {
                    break;
                };
                std::thread::spawn(move || {
                    let (headers, body) = read_http_request(&mut stream);
                    let request_line = headers.lines().next().unwrap_or("");
                    let path = request_line.split_whitespace().nth(1).unwrap_or("/");
                    let (status, content_type, body): (&str, &str, Vec<u8>) =
                        if path.contains("graphql") {
                            let value: serde_json::Value =
                                serde_json::from_slice(&body).unwrap_or(serde_json::Value::Null);
                            let chapter_id = value
                                .pointer("/variables/input/chapterId")
                                .and_then(serde_json::Value::as_i64)
                                .unwrap_or(55);
                            let (pages, page_count) = if chapter_id == 56 {
                                (vec!["/page/3.png", "/page/4.png"], 2)
                            } else {
                                (vec!["/page/0.png", "/page/1.png", "/page/2.png"], 3)
                            };
                            let json = serde_json::json!({
                                "data": {
                                    "fetchChapterPages": {
                                        "pages": pages,
                                        "chapter": { "id": chapter_id, "pageCount": page_count }
                                    }
                                }
                            });
                            ("200 OK", "application/json", json.to_string().into_bytes())
                        } else if let Some(rest) = path.strip_prefix("/page/") {
                            let index = rest
                                .trim_end_matches(".png")
                                .parse::<usize>()
                                .unwrap_or(usize::MAX);
                            if index < 5 {
                                ("200 OK", "image/png", png_bytes(100, 50))
                            } else {
                                ("404 Not Found", "text/plain", Vec::new())
                            }
                        } else {
                            ("404 Not Found", "text/plain", Vec::new())
                        };
                    let header = format!(
                        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(header.as_bytes());
                    let _ = stream.write_all(&body);
                });
            }
        });
        format!("http://{address}")
    }

    #[test]
    fn continuous_reader_fetches_next_chapter_and_reports_its_progress() {
        let base = spawn_multi_chapter_server();
        let ctx = Context::default();
        let open = RemoteChapterOpen {
            server: base.clone(),
            manga_id: 10,
            manga_title: "Serie".into(),
            chapters: vec![
                RemoteChapterInfo {
                    number: None,
                    id: 55,
                    name: "Capítulo 1".into(),
                },
                RemoteChapterInfo {
                    number: None,
                    id: 56,
                    name: "Capítulo 2".into(),
                },
            ],
            start_chapter_id: 55,
            start_chapter_name: "Capítulo 1".into(),
            pages: (0..3)
                .map(|page| format!("{base}/page/{page}.png"))
                .collect(),
        };
        let mut reader = ReaderState::open_remote(&ctx, open, 0).unwrap();

        let mut initial_chapter = None;
        for _ in 0..6 {
            let (outcome, _) = frame(&ctx, &mut reader, Vec::new());
            if initial_chapter.is_none() {
                initial_chapter = outcome.progress.and_then(|progress| progress.chapter_id);
            }
        }
        assert_eq!(initial_chapter, Some(55));
        assert!(reader.chapter_loaded(0));
        assert!(!reader.chapter_loaded(1));
        assert!(
            reader
                .items
                .iter()
                .any(|item| matches!(item, ReaderItem::NextChapter { chapter_pos: 1 })),
            "debe mostrarse el separador de capítulo siguiente"
        );

        // Bajar hasta el final del capítulo 1 dispara la descarga del capítulo 2.
        reader.pending_scroll = Some(reader.last_max_offset);
        let mut fetched = false;
        for _ in 0..250 {
            let _ = frame(&ctx, &mut reader, Vec::new());
            if reader.chapter_loaded(1) {
                fetched = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            fetched,
            "el capítulo siguiente debe cargarse en segundo plano"
        );
        assert!(
            reader.items.iter().any(|item| matches!(
                item,
                ReaderItem::Between {
                    next_chapter_pos: 1
                }
            )),
            "el separador entre capítulos debe existir tras encadenar"
        );
        assert!(
            !reader
                .items
                .iter()
                .any(|item| matches!(item, ReaderItem::NextChapter { .. })),
            "ya no hay un tercer capítulo que cargar"
        );

        // Saltar al capítulo 2 (botón Siguiente) mueve el scroll y reporta su progreso.
        reader.request_jump(1, &ctx);
        let mut chapter_two_progress = None;
        for _ in 0..30 {
            let (outcome, _) = frame(&ctx, &mut reader, Vec::new());
            if let Some(progress) = outcome.progress
                && progress.chapter_id == Some(56)
            {
                chapter_two_progress = Some(progress);
                break;
            }
        }
        let progress = chapter_two_progress.expect("debe reportarse el capítulo 2 tras saltar");
        assert_eq!(progress.chapter_name, "Capítulo 2");
        assert_eq!(progress.page, 0);
        assert_eq!(progress.total_pages, 2);
        assert_eq!(reader.current_chapter_pos, 1);
        assert_eq!(reader.current_page(), 0);
    }

    #[test]
    fn ctrl_wheel_zoom_keeps_content_under_pointer_anchored() {
        let dir = temp_dir("wheel-zoom");
        write_pages(&dir, 6, 60, 90);
        let item = item_for(&dir, 2, 6);
        let ctx = Context::default();
        let mut reader = ReaderState::open(&ctx, &item).unwrap();
        for _ in 0..4 {
            frame(&ctx, &mut reader, Vec::new());
        }
        reader.pending_scroll = Some(400.0);
        for _ in 0..3 {
            frame(&ctx, &mut reader, Vec::new());
        }
        assert!(
            reader.last_offset > 350.0,
            "debe poder desplazarse a media página"
        );
        let pointer_y = 180.0;
        let pointer = Pos2::new(450.0, reader.last_viewport_rect.top() + pointer_y);
        let before_anchor = reader.layout.anchor_at(reader.last_offset + pointer_y);
        let before_zoom = reader.zoom();

        let ctrl = Modifiers {
            ctrl: true,
            command: true,
            ..Default::default()
        };
        let wheel = Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: Vec2::new(0.0, 24.0),
            phase: TouchPhase::Move,
            source: MouseWheelSource::Unknown,
            modifiers: ctrl,
        };
        let (_, _) = frame(
            &ctx,
            &mut reader,
            vec![
                Event::ModifiersChanged(ctrl),
                Event::PointerMoved(pointer),
                wheel,
            ],
        );
        // La rueda suavizada se acumula hasta completar el paso de 5 %.
        let mut saw_zoom = false;
        let mut stable_frames = 0;
        for _ in 0..160 {
            let zoom_before = reader.zoom();
            let _ = frame(&ctx, &mut reader, Vec::new());
            if (reader.zoom() - zoom_before).abs() >= 0.0001 {
                saw_zoom = true;
                stable_frames = 0;
            } else if reader.zoom_anchor.is_none() {
                stable_frames += 1;
                if saw_zoom && stable_frames >= 2 {
                    break;
                }
            }
        }

        assert!(
            reader.zoom() > before_zoom + 0.005,
            "Ctrl+rueda hacia arriba debe acercar (antes {before_zoom}, ahora {})",
            reader.zoom()
        );
        assert!(reader.zoom() <= MAX_READER_ZOOM + 0.0001);
        let after_anchor = reader.layout.anchor_at(reader.last_offset + pointer_y);
        assert_eq!(
            after_anchor.item, before_anchor.item,
            "el ítem bajo el puntero debe mantenerse"
        );
        assert!(
            (after_anchor.fraction - before_anchor.fraction).abs() < 0.03,
            "la fracción bajo el puntero debe conservarse: antes {:?}, después {:?}",
            before_anchor,
            after_anchor
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn zoom_does_not_depend_on_window_width() {
        assert_eq!(column_width_for(1920.0, 1.0), 900.0);
        assert_eq!(column_width_for(1000.0, 1.0), 900.0);
        assert_eq!(column_width_for(600.0, 1.0), 600.0);
    }

    #[test]
    fn wheel_notch_scrolls_a_fraction_of_the_viewport_and_touchpad_stays_exact() {
        let dir = temp_dir("wheel");
        write_pages(&dir, 6, 60, 600);
        let item = item_for(&dir, 0, 6);
        let ctx = Context::default();
        let mut reader = ReaderState::open(&ctx, &item).unwrap();
        for _ in 0..4 {
            let _ = frame(&ctx, &mut reader, Vec::new());
        }
        let mut scrolled_by = |unit, y| {
            let before = reader.last_offset;
            let pointer = Event::PointerMoved(reader.last_viewport_rect.center());
            let wheel = Event::MouseWheel {
                unit,
                delta: Vec2::new(0.0, y),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
                modifiers: Modifiers::NONE,
            };
            let _ = frame(&ctx, &mut reader, vec![pointer, wheel]);
            for _ in 0..90 {
                let _ = frame(&ctx, &mut reader, Vec::new());
            }
            (reader.last_offset - before, reader.last_viewport_height)
        };

        let (notch, height) = scrolled_by(egui::MouseWheelUnit::Line, -1.0);
        assert!(
            (notch - height * DEFAULT_WHEEL_STEP).abs() < 2.0,
            "una muesca avanzó {notch} con ventana de {height}"
        );
        let (touchpad, _) = scrolled_by(egui::MouseWheelUnit::Point, -5.0);
        assert!(
            (touchpad - 5.0).abs() < 1.0,
            "el touchpad avanzó {touchpad}"
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn hidpi_uses_logical_points_and_applies_zoom_once() {
        let dir = temp_dir("hidpi");
        write_pages(&dir, 3, 60, 90);
        let item = item_for(&dir, 0, 3);
        let ctx = Context::default();
        let mut reader = ReaderState::open(&ctx, &item).unwrap();
        let input = || {
            let mut input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(900.0, 700.0))),
                ..Default::default()
            };
            if let Some(info) = input.viewports.get_mut(&ViewportId::ROOT) {
                info.native_pixels_per_point = Some(2.0);
            }
            input
        };
        for _ in 0..4 {
            let mut output = ctx.run_ui(input(), |ui| {
                let _ = reader.show(ui, Language::Es, &test_palette());
            });
            output.textures_delta.clear();
        }
        assert!((ctx.pixels_per_point() - 2.0).abs() < 0.01);
        assert_eq!(zoom_percent(reader.zoom()), 80);
        let mut outcome = ReaderOutcome::default();
        for _ in 0..4 {
            let mut output = ctx.run_ui(input(), |ui| {
                let _ = reader.show(ui, Language::Es, &test_palette());
            });
            output.textures_delta.clear();
        }
        let viewport_width = reader.last_viewport_rect.width();
        assert!(
            (reader.layout.width - PAGE_BASE_WIDTH * 0.80).abs() < 0.05,
            "ancho de columna = base × 0.80 una sola vez: layout {} viewport {} zoom {}",
            reader.layout.width,
            viewport_width,
            reader.zoom()
        );

        reader.set_zoom_from_button(1.0, &mut outcome);
        for _ in 0..4 {
            let mut output = ctx.run_ui(input(), |ui| {
                let _ = reader.show(ui, Language::Es, &test_palette());
            });
            output.textures_delta.clear();
        }
        assert_eq!(zoom_percent(reader.zoom()), 100);
        let viewport_width = reader.last_viewport_rect.width();
        assert!(
            (reader.layout.width - viewport_width).abs() < 0.05,
            "al 100 % la columna ocupa el ancho lógico, no el doble por DPI"
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn remote_reader_reads_pages_from_disk_cache_when_offline() {
        let dir = temp_dir("page-disk-cache");
        let pages_dir = dir.join("pages");
        let disk = Arc::new(DiskCache::new(pages_dir.clone(), 1024 * 1024, 1024 * 1024));
        let url = "http://offline.invalid/page/0.png";
        assert!(disk.put(url, &png_bytes(80, 120)));

        let ctx = Context::default();
        let open = RemoteChapterOpen {
            server: "http://offline.invalid".into(),
            manga_id: 1,
            manga_title: "Serie offline".into(),
            chapters: vec![RemoteChapterInfo {
                number: None,
                id: 10,
                name: "Capítulo 1".into(),
            }],
            start_chapter_id: 10,
            start_chapter_name: "Capítulo 1".into(),
            pages: vec![url.to_owned()],
        };
        let mut reader =
            ReaderState::open_remote_with_options(&ctx, open, 0, 0.80, Some(Arc::clone(&disk)))
                .unwrap();
        let mut loaded = false;
        for _ in 0..120 {
            let _ = frame(&ctx, &mut reader, Vec::new());
            if reader.cache.contains(0)
                && (reader.aspects.get(&0).copied().unwrap_or(0.0) - 1.5).abs() < 0.01
            {
                loaded = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            loaded,
            "la página debe cargarse desde la caché en disco sin usar la red"
        );
        assert!(!reader.failed_pages.contains_key(&0));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn page_queue_prioritizes_visible_and_discards_prefetch() {
        let queue = PageQueue::new();
        let request = |key: usize| RemotePageRequest {
            id: 0,
            key,
            url: format!("http://server/page/{key}.png"),
        };
        assert!(queue.enqueue(request(1), PagePriority::Prefetch).is_some());
        assert!(queue.enqueue(request(2), PagePriority::Visible).is_some());
        let first = queue.pop().unwrap();
        assert_eq!(first.key, 2, "la página visible sale antes que el prefetch");
        queue.finish(first.key, first.id);

        // La página 1 sigue pendiente en prefetch y se promueve a visible.
        let promoted_id = queue.enqueue(request(1), PagePriority::Visible).unwrap();
        let promoted = queue.pop().unwrap();
        assert_eq!(promoted.key, 1);
        assert_eq!(promoted.id, promoted_id);
        queue.finish(promoted.key, promoted.id);

        assert!(queue.enqueue(request(3), PagePriority::Prefetch).is_some());
        assert_eq!(queue.cancel_prefetch(), vec![3]);
        queue.close();
    }

    #[test]
    fn keyboard_zoom_changes_only_the_reader_zoom() {
        let dir = temp_dir("keyboard-zoom");
        write_pages(&dir, 1, 100, 100);
        let ctx = Context::default();
        let mut reader = ReaderState::open_with_zoom(&ctx, &item_for(&dir, 0, 1), 0.80).unwrap();
        frame(&ctx, &mut reader, Vec::new());

        let ctrl = |key| Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::COMMAND,
        };
        let (outcome, _) = frame(&ctx, &mut reader, vec![ctrl(Key::Plus)]);
        assert_eq!(outcome.zoom_changed, Some(0.85));
        frame(&ctx, &mut reader, Vec::new());
        assert_eq!(ctx.zoom_factor(), 1.0, "egui no debe escalar la interfaz");

        let (outcome, _) = frame(&ctx, &mut reader, vec![ctrl(Key::Minus)]);
        assert_eq!(outcome.zoom_changed, Some(0.80));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn local_pages_decode_in_background_without_duplicate_requests() {
        let dir = temp_dir("local-async");
        write_pages(&dir, 3, 100, 100);
        let ctx = Context::default();
        let mut reader = ReaderState::open_with_zoom(&ctx, &item_for(&dir, 0, 3), 0.80).unwrap();

        frame(&ctx, &mut reader, Vec::new());
        assert!(!reader.cache.contains(0), "no decodifica en el hilo de UI");
        let ReaderSession::Local(local) = &reader.session else {
            panic!("sesión local");
        };
        assert_eq!(local.in_flight.len(), 3);

        for _ in 0..200 {
            frame(&ctx, &mut reader, Vec::new());
            if (0..3).all(|key| reader.cache.contains(key)) {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!((0..3).all(|key| reader.cache.contains(key)));
        let ReaderSession::Local(local) = &reader.session else {
            panic!("sesión local");
        };
        assert!(local.in_flight.is_empty());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn local_series_chains_next_chapter_and_reports_its_item() {
        let root = temp_dir("local-series");
        let series: Vec<LibraryItem> = ["1", "2"]
            .iter()
            .map(|name| {
                let dir = root.join(name);
                fs::create_dir_all(&dir).unwrap();
                write_pages(&dir, 2, 100, 100);
                LibraryItem {
                    id: format!("chapter-{name}"),
                    title: format!("Capítulo {name}"),
                    ..item_for(&dir, 0, 2)
                }
            })
            .collect();
        let ctx = Context::default();
        let mut reader = ReaderState::open_with_zoom(&ctx, &series[0], 0.80).unwrap();
        reader.set_series(series);

        for _ in 0..80 {
            frame(&ctx, &mut reader, vec![key_event(Key::J)]);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(reader.item_id(), "chapter-2");
        let progress = reader.current_progress();
        assert_eq!((progress.page, progress.total_pages), (1, 2));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn pdf_books_open_with_outline_and_jump_to_a_page() {
        let dir = temp_dir("pdf-book");
        let path = dir.join("Libro.pdf");
        fs::write(&path, crate::core::pdf::tests::sample_pdf(6)).unwrap();
        let ctx = Context::default();
        let mut reader = ReaderState::open(&ctx, &item_for(&path, 1, 6)).unwrap();

        assert_eq!(reader.current_page(), 1);
        assert_eq!(reader.book.as_ref().map(Vec::len), Some(2));
        settle(&ctx, &mut reader);
        reader.jump_to_page(3);
        settle(&ctx, &mut reader);
        assert_eq!(reader.current_page(), 3);
        reader.set_paged(Some(Default::default()));
        reader.jump_to_page(99);
        assert_eq!(reader.current_page(), 5);
        let _ = fs::remove_dir_all(dir);
    }

    /// Deja correr hasta `frames` frames de 1/60 s mientras se cumpla `going`.
    fn run_while(
        ctx: &Context,
        reader: &mut ReaderState,
        frames: usize,
        going: impl Fn(&ReaderState) -> bool,
    ) -> usize {
        for count in 0..frames {
            if !going(reader) {
                return count;
            }
            frame(ctx, reader, Vec::new());
        }
        frames
    }

    #[test]
    fn crop_shortens_pages_and_keeps_the_reading_position() {
        let dir = temp_dir("crop");
        // Franja oscura con márgenes blancos arriba y abajo.
        let image = RgbaImage::from_fn(200, 400, |x, y| {
            let inside = (80..320).contains(&y);
            let level = if inside { (x * 7 + y * 13) as u8 } else { 255 };
            Rgba([level, level, level, 255])
        });
        for page in 1..=6 {
            image.save(dir.join(format!("{page}.png"))).unwrap();
        }
        let ctx = Context::default();
        let mut reader = ReaderState::open(&ctx, &item_for(&dir, 3, 6)).unwrap();
        settle(&ctx, &mut reader);
        let page = reader.current_page();
        assert_eq!(page, 3);
        let full = reader.layout.total_height();

        let (outcome, _) = frame(&ctx, &mut reader, vec![key_event(Key::C)]);
        assert_eq!(outcome.crop_changed, Some(true));
        settle(&ctx, &mut reader);
        assert!(reader.layout.total_height() < full * 0.85);
        assert_eq!(reader.current_page(), page);

        let (outcome, _) = frame(&ctx, &mut reader, vec![key_event(Key::C)]);
        assert_eq!(outcome.crop_changed, Some(false));
        settle(&ctx, &mut reader);
        assert!((reader.layout.total_height() - full).abs() < 1.0);
        assert_eq!(reader.current_page(), page);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn filter_strength_goes_from_untouched_to_the_full_tint() {
        for filter in PageFilter::ALL {
            assert_eq!(filter_tint(filter, 0.0), Color32::WHITE);
        }
        assert_eq!(filter_tint(PageFilter::Dim, 1.0), Color32::from_gray(150));
        let half = filter_tint(PageFilter::Dim, 0.5).r();
        assert!((200..=205).contains(&half), "{half}");
    }

    #[test]
    fn highlighter_draws_and_does_not_turn_pages() {
        let dir = temp_dir("highlight");
        write_pages(&dir, 3, 60, 90);
        let ctx = Context::default();
        let item = item_for(&dir, 0, 3);
        for paged in [false, true] {
            let mut reader = ReaderState::open(&ctx, &item).unwrap();
            if paged {
                reader.set_paged(Some(PagedPrefs::default()));
            }
            settle(&ctx, &mut reader);
            reader.highlighter.tool = Tool::Pen;
            let center = reader.last_viewport_rect.center();
            let end = center + egui::vec2(60.0, 1.0);
            let button = |pos, pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            let offset = reader.last_offset;
            frame(&ctx, &mut reader, vec![egui::Event::PointerMoved(center)]);
            frame(&ctx, &mut reader, vec![button(center, true)]);
            frame(&ctx, &mut reader, vec![egui::Event::PointerMoved(end)]);
            frame(&ctx, &mut reader, vec![button(end, false)]);
            frame(&ctx, &mut reader, Vec::new());
            let strokes = &reader.highlights[&item.id];
            assert_eq!(strokes.len(), 1, "paged={paged}");
            assert_eq!(strokes[0].points.len(), 2, "recto");
            assert_eq!(reader.current_page, 0);
            assert_eq!(reader.last_offset, offset);
            let (outcome, _) = frame(&ctx, &mut reader, vec![key_event(Key::Escape)]);
            assert!(!outcome.back && !reader.highlighter.on());
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn invert_filter_reloads_the_visible_pages() {
        let dir = temp_dir("invert");
        write_pages(&dir, 3, 60, 90);
        let ctx = Context::default();
        let mut reader = ReaderState::open(&ctx, &item_for(&dir, 0, 3)).unwrap();
        settle(&ctx, &mut reader);
        assert!(reader.pages_ready(0..=0));
        reader.view.filter = PageFilter::Warm;
        frame(&ctx, &mut reader, vec![key_event(Key::B)]);
        assert_eq!(reader.view.filter, PageFilter::Invert);
        assert!(!reader.pages_ready(0..=0), "hay que decodificar de nuevo");
        settle(&ctx, &mut reader);
        assert!(reader.pages_ready(0..=0));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn auto_scroll_advances_at_its_pace_and_stops_at_the_end() {
        let dir = temp_dir("auto");
        write_pages(&dir, 4, 60, 90);
        let ctx = Context::default();
        let mut reader = ReaderState::open(&ctx, &item_for(&dir, 0, 4)).unwrap();
        settle(&ctx, &mut reader);
        reader.view.auto_seconds = 10.0;
        frame(&ctx, &mut reader, vec![key_event(Key::A)]);
        assert!(reader.auto.on);
        let (start, height) = (reader.last_offset, reader.last_viewport_height);
        run_while(&ctx, &mut reader, 60, |_| true);
        let moved = reader.last_offset - start;
        assert!((moved - height / 10.0).abs() < height * 0.01, "{moved}");

        // A la velocidad más lenta cada paso es menor que un punto.
        reader.view.auto_seconds = 60.0;
        let start = reader.last_offset;
        run_while(&ctx, &mut reader, 60, |_| true);
        let moved = reader.last_offset - start;
        assert!((moved - height / 60.0).abs() < height * 0.005, "{moved}");

        reader.view.auto_seconds = 2.0;
        run_while(&ctx, &mut reader, 3000, |reader| reader.auto.on);
        assert!(!reader.auto.on);
        assert!(reader.last_offset >= reader.last_max_offset - 1.0);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn auto_scroll_turns_paged_spreads_and_stops_on_the_last() {
        let dir = temp_dir("auto-paged");
        write_pages(&dir, 3, 60, 90);
        let ctx = Context::default();
        let mut reader = ReaderState::open(&ctx, &item_for(&dir, 0, 3)).unwrap();
        let (outcome, _) = frame(&ctx, &mut reader, vec![key_event(Key::M)]);
        assert_eq!(outcome.paged_changed, Some(Some(PagedPrefs::default())));
        settle(&ctx, &mut reader);
        reader.view.auto_seconds = 2.0;
        frame(&ctx, &mut reader, vec![key_event(Key::A)]);
        let frames = run_while(&ctx, &mut reader, 400, |reader| reader.current_page() == 0);
        assert!((115..=125).contains(&frames), "{frames} frames");
        run_while(&ctx, &mut reader, 1000, |reader| reader.auto.on);
        assert!(!reader.auto.on);
        assert_eq!(reader.current_page(), 2);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn chapter_and_speed_shortcuts() {
        let root = temp_dir("chapter-keys");
        let series: Vec<LibraryItem> = ["1", "2"]
            .iter()
            .map(|name| {
                let dir = root.join(name);
                fs::create_dir_all(&dir).unwrap();
                write_pages(&dir, 4, 60, 90);
                LibraryItem {
                    id: format!("chapter-{name}"),
                    ..item_for(&dir, 0, 4)
                }
            })
            .collect();
        let ctx = Context::default();
        let mut reader = ReaderState::open(&ctx, &series[0]).unwrap();
        reader.set_series(series);
        settle(&ctx, &mut reader);
        press(&ctx, &mut reader, key_event(Key::N));
        settle(&ctx, &mut reader);
        assert_eq!(reader.item_id(), "chapter-2");
        press(&ctx, &mut reader, key_event(Key::P));
        settle(&ctx, &mut reader);
        assert_eq!(reader.item_id(), "chapter-1");

        let seconds = reader.view.auto_seconds;
        frame(&ctx, &mut reader, vec![key_event(Key::Comma)]);
        assert_eq!(reader.view.auto_seconds, seconds + 1.0);
        reader.view.auto_seconds = 2.0;
        frame(&ctx, &mut reader, vec![key_event(Key::Period)]);
        assert_eq!(reader.view.auto_seconds, 2.0);
        let _ = fs::remove_dir_all(root);
    }
}
