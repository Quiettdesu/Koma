//! Sección Libros de Explorar: recorre catálogos OPDS y descarga EPUB y PDF.
//!
//! La red y el disco van en hilos de trabajo. Cambiar de página sube la
//! generación: los pedidos en cola se saltean y las respuestas viejas se tiran.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use eframe::egui::{
    self, Align, Context, Layout, Margin, RichText, ScrollArea, Sense, Stroke, Ui, UiBuilder,
};

use super::view::{GRID_GAP, grid_metrics, prefetch_cover_if_any};
use crate::core::library::{ScannedItem, scan_archive};
use crate::core::models::{LibraryData, LibraryItem};
use crate::core::settings::{Language, language_label};
use crate::core::storage::path_from_storage;
use crate::core::workers::BgPool;
use crate::repos::images::RemoteImageCache;
use crate::repos::opds::{
    BookFile, Entry, Feed, QUICK_CATALOGS, Search, book_file_name, download_book, fetch_feed,
    save_missing_cover, search,
};
use crate::repos::store::ReposStore;
use crate::ui::Palette;
use crate::ui::text::bold_font;
use crate::ui::theme::{MOTION, RADIUS_CARD, RADIUS_CONTROL, lerp_color};
use crate::ui::toast::Toasts;
use crate::ui::widgets::{
    chip, cover_size, empty_state, paint_shadow, primary_button, progress_bar, remote_cover,
    secondary_button,
};

/// Las portadas OPDS ya vienen con URL absoluta; la base solo debe ser válida.
const COVER_BASE: &str = "https://localhost";
const GRID_COVER_EDGE: u32 = 260;
const ROW_HEIGHT: f32 = 56.0;

#[derive(Default)]
pub struct BooksOutcome {
    pub open_item: Option<String>,
    pub go_settings: bool,
}

/// Un libro que terminó de bajar.
pub struct Downloaded {
    pub item: ScannedItem,
    /// Su ficha sigue a la vista: corresponde abrirlo.
    pub on_screen: bool,
}

#[derive(Clone)]
enum Request {
    Url(String),
    Search(Search, String),
}

/// Una página abierta del catálogo.
struct Page {
    id: u64,
    request: Request,
    title: String,
    entries: Vec<Entry>,
    next: Option<String>,
    loaded: bool,
    loading: bool,
    error: Option<String>,
    /// Libro abierto dentro de esta página.
    selected: Option<usize>,
}

#[derive(Default)]
struct Transfer {
    received: AtomicU64,
    /// Cero mientras el servidor no diga el tamaño.
    total: AtomicU64,
    cancelled: AtomicBool,
}

enum BooksEvent {
    Page {
        generation: u64,
        result: Result<Feed, String>,
    },
    Downloaded {
        url: String,
        result: Result<ScannedItem, String>,
    },
}

enum Action {
    Catalog(String),
    Search,
    Open(usize),
    Back,
    More,
    Retry,
    Download(BookFile, String),
    Cancel(String),
    Read(String, PathBuf, BookFile, String),
}

pub struct BooksView {
    feeds: BgPool,
    transfers: BgPool,
    sender: Sender<BooksEvent>,
    receiver: Receiver<BooksEvent>,
    generation: Arc<AtomicU64>,
    next_id: u64,
    catalog: Option<String>,
    pages: Vec<Page>,
    /// Buscador del catálogo; no todas sus páginas lo repiten.
    search: Option<Search>,
    query: String,
    /// Descargas en curso, por URL.
    active: HashMap<String, Arc<Transfer>>,
}

impl BooksView {
    pub fn new() -> Self {
        let (sender, receiver) = mpsc::channel();
        Self {
            feeds: BgPool::new(2, "opds"),
            transfers: BgPool::new(2, "libros"),
            sender,
            receiver,
            generation: Arc::new(AtomicU64::new(0)),
            next_id: 0,
            catalog: None,
            pages: Vec::new(),
            search: None,
            query: String::new(),
            active: HashMap::new(),
        }
    }

    /// Aplica lo que llegó de los hilos. Se llama en cada frame, aunque la
    /// sección no esté a la vista, para no perder descargas.
    pub fn poll(&mut self) -> Vec<Result<Downloaded, String>> {
        let mut finished = Vec::new();
        while let Ok(event) = self.receiver.try_recv() {
            match event {
                BooksEvent::Page { generation, result } => {
                    if generation == self.generation.load(Ordering::Relaxed) {
                        self.apply_page(result);
                    }
                }
                BooksEvent::Downloaded { url, result } => {
                    let cancelled = self
                        .active
                        .remove(&url)
                        .is_some_and(|transfer| transfer.cancelled.load(Ordering::Relaxed));
                    match result {
                        Ok(item) => {
                            let on_screen = !cancelled
                                && self
                                    .current_book()
                                    .and_then(|book| book.files.first())
                                    .is_some_and(|file| file.url == url);
                            finished.push(Ok(Downloaded { item, on_screen }));
                        }
                        Err(_) if cancelled => {}
                        Err(error) => finished.push(Err(error)),
                    }
                }
            }
        }
        finished
    }

    fn apply_page(&mut self, result: Result<Feed, String>) {
        let Some(page) = self.pages.last_mut() else {
            return;
        };
        page.loading = false;
        match result {
            Ok(feed) => {
                if feed.search.is_some() {
                    self.search.clone_from(&feed.search);
                }
                if page.title.is_empty() {
                    page.title.clone_from(&feed.title);
                }
                if !page.loaded && feed.single_book().is_some() {
                    page.selected = Some(0);
                }
                page.loaded = true;
                page.error = None;
                page.next = feed.next;
                page.entries.extend(feed.entries);
            }
            Err(error) => page.error = Some(error),
        }
    }

    fn current_book(&self) -> Option<&Entry> {
        let page = self.pages.last()?;
        page.entries.get(page.selected?)
    }

    fn fetch(&self, ctx: &Context, request: Request) {
        let mine = self.generation.fetch_add(1, Ordering::Relaxed) + 1;
        let generation = Arc::clone(&self.generation);
        let sender = self.sender.clone();
        let ctx = ctx.clone();
        self.feeds.spawn(move || {
            if generation.load(Ordering::Relaxed) != mine {
                return;
            }
            let result = match &request {
                Request::Url(url) => fetch_feed(url),
                Request::Search(engine, query) => search(engine, query),
            };
            let _ = sender.send(BooksEvent::Page {
                generation: mine,
                result,
            });
            ctx.request_repaint();
        });
    }

    fn push_page(&mut self, ctx: &Context, request: Request, title: String) {
        if let Some(page) = self.pages.last_mut() {
            page.loading = false;
        }
        self.next_id += 1;
        self.pages.push(Page {
            id: self.next_id,
            request: request.clone(),
            title,
            entries: Vec::new(),
            next: None,
            loaded: false,
            loading: true,
            error: None,
            selected: None,
        });
        self.fetch(ctx, request);
    }

    fn open_catalog(&mut self, ctx: &Context, url: String) {
        self.pages.clear();
        self.search = None;
        self.query.clear();
        self.catalog = Some(url.clone());
        self.push_page(ctx, Request::Url(url), String::new());
    }

    fn back(&mut self) {
        let Some(page) = self.pages.last_mut() else {
            return;
        };
        // La ficha de un solo libro es la página entera.
        if page.selected.take().is_none() || page.entries.len() == 1 {
            page.loading = false;
            if self.pages.len() > 1 {
                self.pages.pop();
            }
            self.generation.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn start_download(&mut self, ctx: &Context, file: BookFile, dest: PathBuf) {
        let cover = self
            .current_book()
            .and_then(|book| book.cover.clone().or_else(|| book.thumbnail.clone()));
        if self.active.contains_key(&file.url) {
            return;
        }
        let transfer = Arc::new(Transfer::default());
        self.active.insert(file.url.clone(), Arc::clone(&transfer));
        let sender = self.sender.clone();
        let ctx = ctx.clone();
        self.transfers.spawn(move || {
            let result = download_book(&file.url, &dest, &mut |received, total| {
                transfer.received.store(received, Ordering::Relaxed);
                let total = total.or(file.size).unwrap_or(0);
                transfer.total.store(total, Ordering::Relaxed);
                !transfer.cancelled.load(Ordering::Relaxed)
            })
            .and_then(|()| {
                if let Some(cover) = &cover {
                    save_missing_cover(cover, &dest);
                }
                scan_archive(&dest)
            });
            let _ = sender.send(BooksEvent::Downloaded {
                url: file.url,
                result,
            });
            ctx.request_repaint();
        });
    }

    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ui: &mut Ui,
        ctx: &Context,
        library: &LibraryData,
        books_dir: &Path,
        store: &mut ReposStore,
        covers: &mut RemoteImageCache,
        palette: &Palette,
        lang: Language,
        toasts: &mut Toasts,
    ) -> BooksOutcome {
        let mut outcome = BooksOutcome::default();
        let Some(first) = store.catalogs().first() else {
            self.catalog = None;
            self.pages.clear();
            outcome.go_settings = show_no_catalogs(ui, store, palette, lang, toasts);
            return outcome;
        };
        let current = store
            .catalogs()
            .iter()
            .find(|saved| Some(&saved.url) == self.catalog.as_ref());
        if current.is_none() {
            let url = first.url.clone();
            self.open_catalog(ctx, url);
        }

        let mut action = self.show_toolbar(ui, store, palette, lang);
        ui.add_space(10.0);
        if let Some(page) = self.pages.last() {
            let nested = self.pages.len() > 1 || page.selected.is_some();
            if nested {
                ui.horizontal(|ui| {
                    let back = secondary_button(lang.pick("Volver", "Back"), palette);
                    if ui.add(back).clicked() {
                        action = Some(Action::Back);
                    }
                    // En la ficha, el título ya está junto a la portada.
                    if page.selected.is_none() {
                        ui.add_space(4.0);
                        let title = RichText::new(&page.title)
                            .font(bold_font(15.0))
                            .color(palette.text);
                        ui.add(egui::Label::new(title).truncate());
                    }
                });
                ui.add_space(10.0);
            }
            let shown = match self.current_book() {
                Some(book) => {
                    self.show_book(ui, page.id, book, library, covers, palette, lang, books_dir)
                }
                None => show_page(ui, page, covers, palette, lang),
            };
            action = shown.or(action);
        }

        match action {
            Some(Action::Catalog(url)) => {
                covers.cancel_pending();
                self.open_catalog(ctx, url);
            }
            Some(Action::Search) => {
                let query = self.query.trim().to_owned();
                if let Some(engine) = self.search.clone().filter(|_| !query.is_empty()) {
                    covers.cancel_pending();
                    // Una búsqueda nueva reemplaza a la anterior.
                    self.pages.truncate(1);
                    let title = format!("{}: {query}", lang.pick("Búsqueda", "Search"));
                    self.push_page(ctx, Request::Search(engine, query), title);
                }
            }
            Some(Action::Open(index)) => {
                if let Some(page) = self.pages.last_mut()
                    && let Some(entry) = page.entries.get(index)
                {
                    covers.cancel_pending();
                    match entry.open.clone().filter(|_| !entry.is_book) {
                        Some(url) => {
                            let title = entry.title.clone();
                            self.push_page(ctx, Request::Url(url), title);
                        }
                        None => page.selected = Some(index),
                    }
                }
            }
            Some(Action::Back) => {
                covers.cancel_pending();
                self.back();
            }
            Some(Action::More) => {
                if let Some(page) = self.pages.last_mut()
                    && let Some(next) = page.next.clone()
                {
                    page.loading = true;
                    page.error = None;
                    self.fetch(ctx, Request::Url(next));
                }
            }
            Some(Action::Retry) => {
                if let Some(page) = self.pages.last_mut() {
                    page.loading = true;
                    page.error = None;
                    let request = page.request.clone();
                    self.fetch(ctx, request);
                }
            }
            Some(Action::Download(file, name)) => {
                self.start_download(ctx, file, books_dir.join(name));
            }
            Some(Action::Cancel(url)) => {
                if let Some(transfer) = self.active.get(&url) {
                    transfer.cancelled.store(true, Ordering::Relaxed);
                }
            }
            Some(Action::Read(id, path, file, name)) => {
                // Si borraron el archivo a mano, se vuelve a bajar.
                if path.exists() {
                    outcome.open_item = Some(id);
                } else {
                    self.start_download(ctx, file, books_dir.join(name));
                }
            }
            None => {}
        }
        outcome
    }

    fn show_toolbar(
        &mut self,
        ui: &mut Ui,
        store: &ReposStore,
        palette: &Palette,
        lang: Language,
    ) -> Option<Action> {
        let mut action = None;
        ui.horizontal(|ui| {
            let name = store
                .catalogs()
                .iter()
                .find(|saved| Some(&saved.url) == self.catalog.as_ref())
                .map_or("", |saved| saved.name.as_str());
            egui::ComboBox::from_id_salt("koma_opds_catalog")
                .selected_text(name)
                .width(200.0)
                .truncate()
                .show_ui(ui, |ui| {
                    for saved in store.catalogs() {
                        let selected = Some(&saved.url) == self.catalog.as_ref();
                        if ui.selectable_label(selected, &saved.name).clicked() {
                            action = Some(Action::Catalog(saved.url.clone()));
                        }
                    }
                });
            let loaded = self.pages.first().is_some_and(|page| page.loaded);
            let hint = if self.search.is_none() && loaded {
                lang.pick(
                    "Este catálogo no tiene búsqueda",
                    "This catalog has no search",
                )
            } else {
                lang.pick("Título o autor", "Title or author")
            };
            ui.add_enabled_ui(self.search.is_some(), |ui| {
                // De derecha a izquierda: el campo ocupa lo que deja el botón.
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let button = secondary_button(lang.pick("Buscar", "Search"), palette);
                    let clicked = ui.add(button).clicked();
                    let input = ui.add(
                        egui::TextEdit::singleline(&mut self.query)
                            .hint_text(hint)
                            .desired_width(f32::INFINITY),
                    );
                    let enter =
                        input.lost_focus() && ui.input(|state| state.key_pressed(egui::Key::Enter));
                    if clicked || enter {
                        action = Some(Action::Search);
                    }
                });
            });
        });
        action
    }

    #[allow(clippy::too_many_arguments)]
    fn show_book(
        &self,
        ui: &mut Ui,
        page_id: u64,
        book: &Entry,
        library: &LibraryData,
        covers: &mut RemoteImageCache,
        palette: &Palette,
        lang: Language,
        books_dir: &Path,
    ) -> Option<Action> {
        let mut action = None;
        ScrollArea::vertical()
            .id_salt(("koma_opds_book", page_id))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 18.0;
                    let cover = book.cover.as_deref().or(book.thumbnail.as_deref());
                    remote_cover(
                        ui,
                        covers,
                        COVER_BASE,
                        cover,
                        cover_size(168.0),
                        480,
                        palette,
                        lang,
                        Sense::hover(),
                    );
                    ui.vertical(|ui| {
                        // Un renglón de más de ~80 letras cansa.
                        ui.set_width(ui.available_width().clamp(200.0, 640.0));
                        ui.spacing_mut().item_spacing.y = 8.0;
                        let title = RichText::new(&book.title).heading().color(palette.text);
                        ui.add(egui::Label::new(title).wrap());
                        if let Some(author) = &book.author {
                            ui.label(RichText::new(author).size(13.0).color(palette.muted));
                        }
                        if !book.languages.is_empty() {
                            ui.horizontal_wrapped(|ui| {
                                for code in book.languages.iter().take(4) {
                                    let code = code.split('-').next().unwrap_or(code);
                                    chip(ui, &language_label(code, lang), palette);
                                }
                            });
                        }
                        ui.add_space(4.0);
                        action = self.show_book_action(ui, book, library, palette, lang, books_dir);
                        ui.add_space(4.0);
                        for paragraph in book.summary.lines() {
                            let text = RichText::new(paragraph).size(13.5).color(palette.text);
                            ui.add(egui::Label::new(text).wrap());
                        }
                    });
                });
            });
        action
    }

    fn show_book_action(
        &self,
        ui: &mut Ui,
        book: &Entry,
        library: &LibraryData,
        palette: &Palette,
        lang: Language,
        books_dir: &Path,
    ) -> Option<Action> {
        let Some(file) = book.files.first() else {
            ui.label(
                RichText::new(lang.pick(
                    "Este catálogo no ofrece el libro como EPUB o PDF de descarga directa.",
                    "This catalog doesn't offer the book as a direct EPUB or PDF download.",
                ))
                .color(palette.muted),
            );
            return None;
        };
        if let Some(transfer) = self.active.get(&file.url) {
            ui.ctx().request_repaint_after(Duration::from_millis(120));
            let received = transfer.received.load(Ordering::Relaxed);
            let total = transfer.total.load(Ordering::Relaxed);
            let mut text = format!(
                "{} {}",
                lang.pick("Descargando", "Downloading"),
                megabytes(received, lang)
            );
            let mut fraction = 0.0;
            if total > 0 {
                fraction = received as f32 / total as f32;
                text = format!(
                    "{text} {} {}",
                    lang.pick("de", "of"),
                    megabytes(total, lang)
                );
            }
            progress_bar(ui, fraction, 240.0, palette);
            let mut action = None;
            ui.horizontal(|ui| {
                ui.label(RichText::new(text).size(12.5).color(palette.muted));
                let cancelled = transfer.cancelled.load(Ordering::Relaxed);
                let cancel = secondary_button(lang.pick("Cancelar", "Cancel"), palette);
                if ui.add_enabled(!cancelled, cancel).clicked() {
                    action = Some(Action::Cancel(file.url.clone()));
                }
            });
            return action;
        }

        let name = book_file_name(book, file);
        if let Some(item) = library_item(library, books_dir, &name) {
            let label = if item.opened_at.is_some() {
                lang.pick("Continuar leyendo", "Continue reading")
            } else {
                lang.pick("Leer", "Read")
            };
            return primary_button(ui, label, palette).clicked().then(|| {
                let path = path_from_storage(&item.path);
                Action::Read(item.id.clone(), path, file.clone(), name)
            });
        }
        let label = lang.pick("Descargar y leer", "Download and read");
        let mut clicked = false;
        ui.horizontal(|ui| {
            clicked = primary_button(ui, label, palette).clicked();
            let format = if file.pdf { "PDF" } else { "EPUB" };
            let detail = match file.size {
                Some(size) => format!("{format}, {}", megabytes(size, lang)),
                None => format.to_owned(),
            };
            ui.label(RichText::new(detail).size(12.5).color(palette.muted));
        });
        clicked.then(|| Action::Download(file.clone(), name))
    }
}

/// El libro ya descargado. Su nombre lleva parte del hash de la URL, así que no
/// se confunde con otro; la ruta guardada puede pasar por un enlace simbólico.
fn library_item<'a>(
    library: &'a LibraryData,
    books_dir: &Path,
    name: &str,
) -> Option<&'a LibraryItem> {
    let folder = books_dir.file_name()?.to_str()?;
    let tail = format!("/{folder}/{name}");
    library.items.iter().find(|item| item.path.ends_with(&tail))
}

fn megabytes(bytes: u64, lang: Language) -> String {
    let text = format!("{:.1} MB", bytes as f64 / 1_000_000.0);
    match lang {
        Language::Es => text.replace('.', ","),
        Language::En => text,
    }
}

/// Devuelve si se pidió ir a Ajustes.
fn show_no_catalogs(
    ui: &mut Ui,
    store: &mut ReposStore,
    palette: &Palette,
    lang: Language,
    toasts: &mut Toasts,
) -> bool {
    ui.add_space(12.0);
    ui.label(
        RichText::new(lang.pick("Elegí de dónde bajar libros", "Choose where to get books"))
            .font(bold_font(17.0))
            .color(palette.text),
    );
    ui.add_space(4.0);
    ui.label(
        RichText::new(lang.pick(
            "Estos catálogos ofrecen libros gratis y legales. También podés usar cualquier otro que sea OPDS, como el de tu Calibre.",
            "These catalogs offer free, legal books. You can also use any other OPDS catalog, such as your own Calibre.",
        ))
        .color(palette.muted),
    );
    ui.add_space(14.0);
    let mut go_settings = false;
    ui.horizontal_wrapped(|ui| {
        for (name, url) in QUICK_CATALOGS {
            let label = format!("{} {name}", lang.pick("Agregar", "Add"));
            if ui.add(secondary_button(&label, palette)).clicked()
                && let Err(error) = store.add_catalog(name, url)
            {
                toasts.error(error);
            }
        }
        let other = secondary_button(lang.pick("Agregar otro", "Add another"), palette);
        go_settings = ui.add(other).clicked();
    });
    go_settings
}

fn show_page(
    ui: &mut Ui,
    page: &Page,
    covers: &mut RemoteImageCache,
    palette: &Palette,
    lang: Language,
) -> Option<Action> {
    if !page.loaded {
        if let Some(error) = &page.error {
            let title = lang.pick("No se pudo abrir el catálogo", "Could not open the catalog");
            let retry = Some(lang.pick("Reintentar", "Retry"));
            return empty_state(ui, palette, title, error, retry).then_some(Action::Retry);
        }
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(RichText::new(lang.pick("Cargando…", "Loading…")).color(palette.muted));
        });
        return None;
    }
    if page.entries.is_empty() {
        let (title, body) = match page.request {
            Request::Search(..) => (
                lang.pick("Sin resultados", "No results"),
                lang.pick(
                    "Probá con menos palabras o solo con el autor.",
                    "Try fewer words, or just the author.",
                ),
            ),
            Request::Url(_) => (
                lang.pick("No hay libros acá", "No books here"),
                lang.pick(
                    "El catálogo devolvió esta sección vacía.",
                    "The catalog returned this section empty.",
                ),
            ),
        };
        empty_state(ui, palette, title, body, None);
        return None;
    }

    let mut action = None;
    // Las categorías sin imagen van como filas, antes que los libros.
    let (cards, rows): (Vec<_>, Vec<_>) = page
        .entries
        .iter()
        .enumerate()
        .partition(|(_, entry)| entry.is_book || entry.thumbnail.is_some());
    ScrollArea::vertical()
        .id_salt(("koma_opds_page", page.id))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for (index, entry) in rows {
                if category_row(ui, entry, palette) {
                    action = Some(Action::Open(index));
                }
            }
            if !cards.is_empty() {
                let (columns, width) = grid_metrics(ui.available_width());
                let height = cover_size(width - 14.0).y + 66.0;
                ui.spacing_mut().item_spacing = egui::vec2(GRID_GAP, GRID_GAP);
                for line in cards.chunks(columns) {
                    let size = egui::vec2(ui.available_width(), height);
                    let (area, _) = ui.allocate_exact_size(size, Sense::hover());
                    if !ui.is_rect_visible(area) {
                        // Dos filas de anticipo al bajar.
                        if ui.is_rect_visible(area.translate(egui::vec2(0.0, -2.0 * height))) {
                            for (_, entry) in line {
                                let cover = thumbnail(entry);
                                prefetch_cover_if_any(covers, COVER_BASE, cover, GRID_COVER_EDGE);
                            }
                        }
                        continue;
                    }
                    for (column, (index, entry)) in line.iter().enumerate() {
                        let left = area.left() + column as f32 * (width + GRID_GAP);
                        let rect = egui::Rect::from_min_size(
                            egui::pos2(left, area.top()),
                            egui::vec2(width, height),
                        );
                        let id = ui.scope_id().with(("koma_opds_card", page.id, index));
                        if book_card(ui, rect, id, entry, covers, palette, lang) {
                            action = Some(Action::Open(*index));
                        }
                    }
                }
            }
            if let Some(error) = &page.error {
                ui.label(RichText::new(error).color(palette.error));
            }
            if page.next.is_some() {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let more = secondary_button(lang.pick("Cargar más", "Load more"), palette);
                    if ui.add_enabled(!page.loading, more).clicked() {
                        action = Some(Action::More);
                    }
                    if page.loading {
                        ui.spinner();
                    }
                });
                ui.add_space(8.0);
            }
        });
    action
}

fn thumbnail(entry: &Entry) -> Option<&str> {
    entry.thumbnail.as_deref().or(entry.cover.as_deref())
}

fn focus_ring(ui: &Ui, response: &egui::Response, radius: u8, palette: &Palette) {
    if response.has_focus() {
        ui.painter().rect_stroke(
            response.rect,
            radius,
            Stroke::new(2.0, palette.accent),
            egui::StrokeKind::Inside,
        );
    }
}

fn category_row(ui: &mut Ui, entry: &Entry, palette: &Palette) -> bool {
    let size = egui::vec2(ui.available_width(), ROW_HEIGHT);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    if !ui.is_rect_visible(rect) {
        return false;
    }
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, entry.title.as_str()));
    let t = ui
        .ctx()
        .animate_bool_with_time(response.id.with("hover"), response.hovered(), MOTION);
    let fill = palette.card_hover.gamma_multiply(t);
    ui.painter().rect_filled(rect, RADIUS_CONTROL, fill);
    focus_ring(ui, &response, RADIUS_CONTROL, palette);
    let mut inner = ui.new_child(
        UiBuilder::new()
            .max_rect(rect.shrink2(egui::vec2(12.0, 8.0)))
            .layout(Layout::left_to_right(Align::Center)),
    );
    inner.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        let detail = entry.summary.lines().next().unwrap_or_default();
        // Sin descripción, el título queda centrado en la fila.
        if detail.is_empty() || detail == entry.title {
            ui.add_space(9.0);
        }
        let title = RichText::new(&entry.title).font(bold_font(14.0));
        ui.add(
            egui::Label::new(title.color(palette.text))
                .truncate()
                .selectable(false),
        );
        if !detail.is_empty() && detail != entry.title {
            let detail = RichText::new(detail).size(12.0).color(palette.muted);
            ui.add(egui::Label::new(detail).truncate().selectable(false));
        }
    });
    response.clicked()
}

fn book_card(
    ui: &mut Ui,
    rect: egui::Rect,
    id: egui::Id,
    entry: &Entry,
    covers: &mut RemoteImageCache,
    palette: &Palette,
    lang: Language,
) -> bool {
    let response = ui
        .interact(rect, id, Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, entry.title.as_str()));
    let t = ui
        .ctx()
        .animate_bool_with_time(id.with("hover"), response.hovered(), MOTION);
    paint_shadow(ui.painter(), rect, palette, t);
    ui.scope_builder(
        UiBuilder::new()
            .max_rect(rect)
            .layout(Layout::top_down(Align::LEFT)),
        |ui| {
            egui::Frame::new()
                .fill(lerp_color(palette.card_bg, palette.card_hover, t))
                .stroke(Stroke::new(
                    1.0,
                    lerp_color(palette.border, palette.accent, t * 0.55),
                ))
                .corner_radius(RADIUS_CARD)
                .inner_margin(Margin::same(6))
                .show(ui, |ui| {
                    ui.set_width(rect.width() - 14.0);
                    ui.set_height(rect.height() - 14.0);
                    ui.spacing_mut().item_spacing.y = 0.0;
                    remote_cover(
                        ui,
                        covers,
                        COVER_BASE,
                        thumbnail(entry),
                        cover_size(rect.width() - 14.0),
                        GRID_COVER_EDGE,
                        palette,
                        lang,
                        Sense::hover(),
                    );
                    ui.add_space(8.0);
                    let title = RichText::new(&entry.title)
                        .font(bold_font(13.0))
                        .color(palette.text);
                    ui.add(egui::Label::new(title).truncate().selectable(false));
                    if let Some(author) = &entry.author {
                        ui.add_space(3.0);
                        let author = RichText::new(author).size(11.5).color(palette.muted);
                        ui.add(egui::Label::new(author).truncate().selectable(false));
                    }
                });
        },
    );
    focus_ring(ui, &response, RADIUS_CARD, palette);
    response.on_hover_text(&entry.title).clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(title: &str, is_book: bool) -> Entry {
        Entry {
            title: title.to_owned(),
            is_book,
            files: vec![BookFile {
                url: format!("https://libros.example/{title}"),
                label: "EPUB".to_owned(),
                size: None,
                pdf: false,
            }],
            ..Entry::default()
        }
    }

    fn answer(view: &BooksView, generation: u64, feed: Feed) {
        let event = BooksEvent::Page {
            generation,
            result: Ok(feed),
        };
        view.sender.send(event).unwrap();
    }

    /// Una vista cuyos pedidos no salen a la red: el pool no tiene destino.
    fn view_with_page() -> BooksView {
        let mut view = BooksView::new();
        view.pages.push(Page {
            id: 1,
            request: Request::Url(String::new()),
            title: String::new(),
            entries: Vec::new(),
            next: None,
            loaded: false,
            loading: true,
            error: None,
            selected: None,
        });
        view
    }

    #[test]
    fn stale_answers_are_dropped_and_pages_accumulate() {
        let mut view = view_with_page();
        view.generation.store(2, Ordering::Relaxed);
        let feed = |title: &str| Feed {
            title: "Novedades".to_owned(),
            entries: vec![entry(title, true), entry("otro", true)],
            ..Feed::default()
        };
        answer(&view, 1, feed("viejo"));
        view.poll();
        assert!(!view.pages[0].loaded, "la respuesta vieja no cuenta");

        answer(&view, 2, feed("uno"));
        answer(&view, 2, feed("dos"));
        view.poll();
        let page = &view.pages[0];
        assert_eq!(page.title, "Novedades");
        assert_eq!(page.entries.len(), 4, "«Cargar más» suma");
        assert_eq!(page.entries[0].title, "uno");
    }

    #[test]
    fn a_page_with_one_book_opens_it_and_back_leaves_the_page() {
        let mut view = view_with_page();
        view.pages[0].loaded = true;
        view.pages[0].entries = vec![entry("a", true), entry("b", true)];
        view.pages[0].selected = Some(1);
        view.back();
        assert_eq!(view.pages.len(), 1, "primero se cierra la ficha");
        assert!(view.current_book().is_none());

        let mut second = view_with_page();
        view.pages.push(second.pages.remove(0));
        let generation = view.generation.load(Ordering::Relaxed);
        let feed = Feed {
            entries: vec![entry("solo", true)],
            ..Feed::default()
        };
        answer(&view, generation, feed);
        view.poll();
        assert_eq!(view.current_book().unwrap().title, "solo");
        view.back();
        assert_eq!(view.pages.len(), 1);
        assert_eq!(view.pages[0].entries.len(), 2);
    }

    #[test]
    fn only_the_book_on_screen_opens_when_it_finishes() {
        let mut view = view_with_page();
        view.pages[0].entries = vec![entry("a", true), entry("b", true)];
        view.pages[0].selected = Some(0);
        let item = |title: &str| ScannedItem {
            id: title.to_owned(),
            title: title.to_owned(),
            path: String::new(),
            item_type: crate::core::models::ItemType::Book,
            total_pages: 1,
            author: None,
        };
        let finish = |view: &BooksView, title: &str, result| {
            let url = format!("https://libros.example/{title}");
            view.sender
                .send(BooksEvent::Downloaded { url, result })
                .unwrap();
        };
        finish(&view, "a", Ok(item("a")));
        finish(&view, "b", Ok(item("b")));
        let done = view.poll();
        let shown: Vec<bool> = done
            .iter()
            .map(|result| result.as_ref().is_ok_and(|done| done.on_screen))
            .collect();
        assert_eq!(shown, [true, false]);

        // Cancelar no es un error que haya que mostrar.
        let transfer = Transfer::default();
        transfer.cancelled.store(true, Ordering::Relaxed);
        let url = "https://libros.example/a".to_owned();
        view.active.insert(url, Arc::new(transfer));
        finish(&view, "a", Err("Descarga cancelada.".to_owned()));
        assert!(view.poll().is_empty() && view.active.is_empty());
    }
}
