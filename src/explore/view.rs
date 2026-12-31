//! Pestaña Explorar: catálogo agregado de fuentes preferidas, búsqueda,
//! grilla/lista con acciones rápidas y detalle estilo Tachimanga.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Color32, Context, Layout, Margin, RichText, ScrollArea, Sense, Stroke, Ui,
};

use super::books::BooksView;
use super::chapters::{chapter_key, chapter_keys, groups, ordered_chapters, version_ids};
use super::downloads::{ChapterDownload, Downloads};
use crate::core::models::{LibraryData, RemoteBookmark, RemoteProgress};
use crate::core::settings::{AppSettings, Language};
use crate::core::workers::BgPool;
pub use crate::reader::view::{RemoteChapterInfo, RemoteChapterOpen};
use crate::repos::anilist::AniList;
use crate::repos::images::{RemoteImageCache, remote_cover_key};
use crate::repos::store::ReposStore;
use crate::repos::suwayomi::{
    Chapter, DownloadAction, MangaDetail, MangaSummary, Source, SourceMangaKind, SourceMangaPage,
    SuwayomiClient, SuwayomiController, content_warning_is_adult, resolve_image_url,
};
use crate::ui::Palette;
use crate::ui::i18n::is_multi_language;
use crate::ui::text::{bold_font, markdown_ui, plain_text};
use crate::ui::theme::{MOTION, RADIUS_CARD, RADIUS_CONTROL, RADIUS_COVER, lerp_color};
use crate::ui::toast::Toasts;
use crate::ui::widgets::{
    chip, chip_accent, chip_colored, compact_button, cover_size, paint_shadow, primary_button,
    primary_button_sized, progress_bar, remote_cover, secondary_button, segmented_tab,
    segmented_track, text_input,
};

const MAX_ACTIVE_SOURCES: usize = 6;
/// Espera máxima a las fuentes lentas antes de mostrar lo que ya llegó.
const PARTIAL_AFTER: Duration = Duration::from_secs(2);
const GRID_TARGET_WIDTH: f32 = 156.0;
pub(super) const GRID_GAP: f32 = 14.0;
/// Altura de la tarjeta de fila (portada 48×72 + margen 8 arriba/abajo). El
/// `ScrollArea::show_rows` suma automáticamente el espaciado vertical (6 px).
const LIST_ROW_HEIGHT: f32 = 90.0;
const LOAD_MORE_FOOTER: f32 = 58.0;
#[cfg(test)]
const LIST_ROW_GAP: f32 = 6.0;
const LIST_COVER_SIZE: egui::Vec2 = egui::vec2(48.0, 72.0);
const CHAPTER_ROW_HEIGHT: f32 = 64.0;

/// Resultado de dibujar Explorar en un frame.
#[derive(Default)]
pub struct ExploreOutcome {
    pub open_chapter: Option<RemoteChapterOpen>,
    /// El capítulo se pidió desde Biblioteca: al cerrar el lector se vuelve ahí.
    pub from_library: bool,
    /// Se pidió volver desde un detalle abierto en Biblioteca.
    pub back_to_library: bool,
    pub library_changed: bool,
    /// Libro de la biblioteca que hay que abrir.
    pub open_item: Option<String>,
}

/// Dónde está parada la pestaña Explorar.
#[derive(Debug, Clone, Default)]
pub struct ExplorePlace {
    source: Option<i64>,
    detail: Option<(String, MangaSummary, bool)>,
}

impl PartialEq for ExplorePlace {
    fn eq(&self, other: &Self) -> bool {
        let series = |place: &Self| place.detail.as_ref().map(|(_, manga, _)| manga.id);
        self.source == other.source && series(self) == series(other)
    }
}

struct PendingResume {
    server: String,
    chapter_id: i64,
    manga_id: i64,
    title: String,
}

enum ExploreEvent {
    SourceResults {
        epoch: u64,
        source_id: i64,
        append: bool,
        result: Result<SourceMangaPage, String>,
    },
    Detail {
        epoch: u64,
        /// El segundo valor es el error de la fuente si se usó lo guardado.
        result: Result<(MangaDetail, Option<String>), String>,
    },
    ChapterPages {
        epoch: u64,
        request: RemoteChapterOpen,
        result: Result<Vec<String>, String>,
    },
}

struct DetailState {
    summary: MangaSummary,
    chapters: Vec<Chapter>,
    loading: bool,
    error: Option<String>,
    /// La fuente no respondió: se muestra lo que Suwayomi tenía guardado.
    stale: Option<String>,
}

enum ResultAction {
    Open(MangaSummary),
    ToggleBookmark(MangaSummary),
    QuickRead(MangaSummary),
}

/// Estado de la pestaña Explorar.
pub struct ExploreView {
    pub books: BooksView,
    events_tx: Sender<ExploreEvent>,
    events_rx: Receiver<ExploreEvent>,
    pool: BgPool,
    /// Aparte: abrir una serie no espera a las fuentes lentas del catálogo.
    read_pool: BgPool,

    bound_server: Option<String>,
    selected_source: Option<i64>,
    source_filter: String,
    query: String,

    results: Vec<MangaSummary>,
    /// Fuentes que todavía tienen otra página; vacío oculta «Cargar más».
    results_next: Vec<i64>,
    /// Última página cargada; Suwayomi las cuenta desde 1.
    results_page: i32,
    results_started: Instant,
    results_kind: SourceMangaKind,
    results_query: String,
    results_source_ids: Vec<i64>,
    results_loading: bool,
    results_pending: usize,
    results_buckets: HashMap<i64, Vec<MangaSummary>>,
    results_failed: Vec<String>,
    results_error: Option<String>,
    results_epoch: u64,
    /// Copia de `results_epoch` para que los hilos salteen pedidos viejos.
    results_live: Arc<AtomicU64>,
    last_auto_key: Option<String>,

    detail: Option<DetailState>,
    detail_epoch: u64,
    chapter_search: String,
    chapter_unread_only: bool,
    chapter_descending: bool,

    chapter_loading: Option<i64>,
    chapter_error: Option<String>,
    chapter_epoch: u64,
    quick_loading: Option<i64>,

    pending_open: Option<RemoteChapterOpen>,
    pending_resume: Option<PendingResume>,
    /// Reanudación en vuelo (época del pedido y título).
    resume_in_flight: Option<(u64, String)>,
    pending_open_from_library: bool,
    /// El tercer valor es si «Volver» regresa a Biblioteca.
    pending_detail: Option<(String, MangaSummary, bool)>,
    /// El detalle abierto se pidió desde Biblioteca: «Volver» regresa ahí.
    detail_from_library: bool,
}

impl Default for ExploreView {
    fn default() -> Self {
        Self::new()
    }
}

impl ExploreView {
    pub fn new() -> Self {
        let (events_tx, events_rx) = mpsc::channel();
        Self {
            books: BooksView::new(),
            events_tx,
            events_rx,
            pool: BgPool::new(4, "explore"),
            read_pool: BgPool::new(2, "explore-read"),
            bound_server: None,
            selected_source: None,
            source_filter: String::new(),
            query: String::new(),
            results: Vec::new(),
            results_next: Vec::new(),
            results_page: 0,
            results_started: Instant::now(),
            results_kind: SourceMangaKind::Search,
            results_query: String::new(),
            results_source_ids: Vec::new(),
            results_loading: false,
            results_pending: 0,
            results_buckets: HashMap::new(),
            results_failed: Vec::new(),
            results_error: None,
            results_epoch: 0,
            results_live: Arc::default(),
            last_auto_key: None,
            detail: None,
            detail_epoch: 0,
            chapter_search: String::new(),
            chapter_unread_only: false,
            chapter_descending: true,
            chapter_loading: None,
            chapter_error: None,
            chapter_epoch: 0,
            quick_loading: None,
            pending_open: None,
            pending_resume: None,
            resume_in_flight: None,
            pending_open_from_library: false,
            pending_detail: None,
            detail_from_library: false,
        }
    }

    /// Muestra un error de apertura del lector en la vista o como toast.
    pub fn report_error(&mut self, message: String, toasts: &mut Toasts) {
        if self.detail.is_some() {
            self.chapter_error = Some(message);
        } else {
            toasts.error(message);
        }
    }

    /// Pide abrir el detalle de una serie (por ejemplo desde Marcadores).
    pub fn request_open_detail(&mut self, server: String, manga: MangaSummary) {
        self.pending_detail = Some((server, manga, true));
    }

    /// Fuente y serie que se están mirando, para Atrás y Adelante.
    pub fn place(&self) -> ExplorePlace {
        let detail = self.detail.as_ref().zip(self.bound_server.clone());
        ExplorePlace {
            source: self.selected_source,
            detail: detail
                .map(|(detail, server)| (server, detail.summary.clone(), self.detail_from_library)),
        }
    }

    /// Vuelve a un lugar guardado con [`Self::place`].
    pub fn restore(&mut self, place: ExplorePlace) {
        self.cancel_resume();
        self.quick_loading = None;
        self.chapter_loading = None;
        self.chapter_epoch = self.chapter_epoch.wrapping_add(1);
        if self.selected_source != place.source {
            self.selected_source = place.source;
            self.reset_results();
            self.last_auto_key = None;
        }
        self.detail = None;
        self.detail_epoch = self.detail_epoch.wrapping_add(1);
        self.pending_detail = place.detail;
    }

    /// Falta algo por abrirse: todavía no es un lugar donde volver.
    pub fn busy(&self) -> bool {
        self.pending_detail.is_some()
            || self.pending_resume.is_some()
            || self.pending_open.is_some()
            || self.resuming_title().is_some()
    }

    /// Pide reanudar un capítulo remoto (por ejemplo desde Historial).
    pub fn request_resume_chapter(
        &mut self,
        server: String,
        chapter_id: i64,
        manga_id: i64,
        title: String,
    ) {
        self.pending_resume = Some(PendingResume {
            server,
            chapter_id,
            manga_id,
            title,
        });
    }

    /// Título del capítulo que se está reanudando desde Biblioteca.
    fn resuming_title(&self) -> Option<&str> {
        if let Some(pending) = &self.pending_resume {
            return Some(&pending.title);
        }
        // Otro pedido de capítulo cambia la época y deja esta reanudación obsoleta.
        self.resume_in_flight
            .as_ref()
            .filter(|(epoch, _)| *epoch == self.chapter_epoch)
            .map(|(_, title)| title.as_str())
    }

    /// Descarta lo pedido desde Biblioteca para que no se abra más tarde.
    pub fn cancel_resume(&mut self) {
        if self.resuming_title().is_some() {
            self.chapter_epoch = self.chapter_epoch.wrapping_add(1);
        }
        self.pending_resume = None;
        self.resume_in_flight = None;
        self.pending_detail = None;
    }

    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ui: &mut Ui,
        ctx: &Context,
        suwayomi: &mut SuwayomiController,
        library: &mut LibraryData,
        settings: &mut AppSettings,
        covers: &mut RemoteImageCache,
        palette: &Palette,
        lang: Language,
        toasts: &mut Toasts,
        go_extensions: &mut bool,
        go_settings: &mut bool,
        downloads: &mut Downloads,
        anilist: &mut AniList,
        store: &mut ReposStore,
        books_dir: &Path,
    ) -> ExploreOutcome {
        let mut outcome = ExploreOutcome::default();
        self.poll_events(&suwayomi.sources, lang, toasts);

        if let Some(open) = self.pending_open.take() {
            self.quick_loading = None;
            outcome.from_library = std::mem::take(&mut self.pending_open_from_library);
            outcome.open_chapter = Some(open);
            return outcome;
        }

        // Lo que se pide desde Biblioteca es siempre una serie.
        if self.pending_detail.is_some() || self.pending_resume.is_some() {
            settings.explore_books = false;
        }
        let mut layout_changed = false;
        ui.horizontal(|ui| {
            ui.heading(lang.pick("Explorar", "Explore"));
            ui.add_space(8.0);
            let books_label = lang.pick("Libros", "Books");
            segmented_track(ui, &["Manga", books_label], palette, |ui| {
                for (label, books) in [("Manga", false), (books_label, true)] {
                    if segmented_tab(ui, label, settings.explore_books == books, palette).clicked()
                        && settings.explore_books != books
                    {
                        settings.explore_books = books;
                        self.cancel_resume();
                        // Un capítulo pedido recién no debe abrirse sobre los libros.
                        self.chapter_epoch = self.chapter_epoch.wrapping_add(1);
                        self.quick_loading = None;
                        self.chapter_loading = None;
                        layout_changed = true;
                    }
                }
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if self.detail.is_none() && !settings.explore_books {
                    let grid_label = lang.pick("Grilla", "Grid");
                    let list_label = lang.pick("Lista", "List");
                    segmented_track(ui, &[grid_label, list_label], palette, |ui| {
                        if segmented_tab(ui, grid_label, settings.explore_grid, palette).clicked()
                            && !settings.explore_grid
                        {
                            settings.explore_grid = true;
                            layout_changed = true;
                        }
                        if segmented_tab(ui, list_label, !settings.explore_grid, palette).clicked()
                            && settings.explore_grid
                        {
                            settings.explore_grid = false;
                            layout_changed = true;
                        }
                    });
                }
            });
        });
        if layout_changed {
            covers.cancel_pending();
        }
        ui.add_space(10.0);

        if settings.explore_books {
            let shown = self.books.show(
                ui, ctx, library, books_dir, store, covers, palette, lang, toasts,
            );
            outcome.open_item = shown.open_item;
            *go_settings |= shown.go_settings;
            return outcome;
        }

        if let Some(title) = self.resuming_title().map(str::to_owned) {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(format!("{} «{title}»…", lang.pick("Abriendo", "Opening")));
                if ui.button(lang.pick("Cancelar", "Cancel")).clicked() {
                    self.cancel_resume();
                }
            });
            ui.add_space(8.0);
        }

        if !suwayomi.config.enabled || !suwayomi.status.is_connected() {
            self.show_offline(ui, ctx, suwayomi, palette, lang, toasts, go_settings);
            return outcome;
        }

        let server_url = suwayomi.config.url.clone();
        if self.bound_server.as_deref() != Some(server_url.as_str()) {
            self.bound_server = Some(server_url.clone());
            self.selected_source = None;
            self.reset_results();
            self.last_auto_key = None;
            covers.cancel_pending();
        }

        // Acciones pendientes desde Biblioteca (marcadores/historial)
        if let Some((server, summary, from_library)) = self.pending_detail.take() {
            if server == server_url {
                covers.cancel_pending();
                self.open_detail(ctx, &server_url, summary);
                self.detail_from_library = from_library;
            } else {
                toasts.warn(lang.pick(
                    "Esa serie pertenece a otro servidor Suwayomi.",
                    "That series belongs to another Suwayomi server.",
                ));
            }
        }
        if let Some(pending) = self.pending_resume.take() {
            if pending.server == server_url {
                let key = group_setting_key(&server_url, pending.manga_id);
                let group = settings.chapter_groups.get(&key).cloned();
                self.start_resume_chapter(ctx, &server_url, pending, group, toasts);
            } else {
                toasts.warn(lang.pick(
                    "Ese capítulo pertenece a otro servidor Suwayomi.",
                    "That chapter belongs to another Suwayomi server.",
                ));
            }
        }

        let sources = prioritized_sources(&suwayomi.sources, settings);

        if let Some(selected) = self.selected_source
            && !sources.iter().any(|source| source.id == selected)
        {
            self.selected_source = None;
            self.reset_results();
            self.last_auto_key = None;
            covers.cancel_pending();
        }

        if self.detail.is_some() {
            self.show_detail(
                ui,
                ctx,
                &server_url,
                &sources,
                library,
                settings,
                covers,
                palette,
                lang,
                toasts,
                &mut outcome,
                downloads,
                anilist,
            );
            return outcome;
        }

        if sources.is_empty() {
            self.last_auto_key = None;
            self.show_no_sources(ui, ctx, suwayomi, settings, palette, lang, go_extensions);
            return outcome;
        }

        // Populares automáticos al entrar: fuentes activas/preferidas balanceadas
        let epoch_before_home = self.results_epoch;
        // La portada automática reinicia la época de capítulos y cancelaría
        // un «Continuar» recién pedido desde Biblioteca.
        if self.selected_source.is_none() && self.resuming_title().is_none() {
            let active_ids = active_source_ids(&sources);
            let key = auto_home_key(&server_url, &active_ids, settings);
            if self.last_auto_key.as_deref() != Some(key.as_str())
                && !self.results_loading
                && !active_ids.is_empty()
            {
                self.last_auto_key = Some(key);
                self.start_search(
                    ctx,
                    &server_url,
                    active_ids,
                    SourceMangaKind::Popular,
                    None,
                    false,
                    lang,
                );
            }
        }
        if self.results_epoch != epoch_before_home {
            covers.cancel_pending();
        }

        let epoch_before_toolbar = self.results_epoch;
        self.show_results_toolbar(
            ui,
            ctx,
            &server_url,
            &sources,
            suwayomi,
            settings,
            library,
            palette,
            lang,
            toasts,
        );
        if self.results_epoch != epoch_before_toolbar {
            // Cambió la búsqueda, la fuente o el filtro: descartar portadas de
            // la vista anterior.
            covers.cancel_pending();
        }
        ui.add_space(6.0);

        self.show_results_area(
            ui,
            ctx,
            &server_url,
            &sources,
            library,
            settings,
            covers,
            palette,
            lang,
            toasts,
            &mut outcome,
        );
        outcome
    }

    fn poll_events(&mut self, sources: &[Source], lang: Language, toasts: &mut Toasts) {
        while let Ok(event) = self.events_rx.try_recv() {
            match event {
                ExploreEvent::SourceResults {
                    epoch,
                    source_id,
                    append,
                    result,
                } => {
                    if epoch != self.results_epoch {
                        continue;
                    }
                    self.results_pending = self.results_pending.saturating_sub(1);
                    match result {
                        Ok(page) => {
                            if page.has_next_page {
                                self.results_next.push(source_id);
                            }
                            self.results_buckets.insert(source_id, page.mangas);
                        }
                        Err(error) => {
                            // Al paginar, la fuente que falló se puede reintentar.
                            if append {
                                self.results_next.push(source_id);
                            }
                            let name = sources
                                .iter()
                                .find(|source| source.id == source_id)
                                .map_or_else(|| source_id.to_string(), source_label);
                            self.results_failed.push(format!("{name}: {error}"));
                        }
                    }
                    if self.results_pending == 0 {
                        self.finish_results(lang, toasts);
                    }
                }
                ExploreEvent::Detail { epoch, result } => {
                    if epoch != self.detail_epoch {
                        continue;
                    }
                    if let Some(detail) = self.detail.as_mut() {
                        detail.loading = false;
                        match result {
                            Ok((detail_new, stale)) => {
                                detail.stale = stale;
                                detail.summary = detail_new.manga;
                                detail.chapters = detail_new.chapters;
                                detail.error = None;
                            }
                            Err(error) => detail.error = Some(error),
                        }
                    }
                }
                ExploreEvent::ChapterPages {
                    epoch,
                    request,
                    result,
                } => {
                    if epoch != self.chapter_epoch {
                        continue;
                    }
                    let from_library = self
                        .resume_in_flight
                        .take()
                        .is_some_and(|(resume, _)| resume == epoch);
                    self.chapter_loading = None;
                    self.quick_loading = None;
                    match result {
                        Ok(pages) if !pages.is_empty() => {
                            self.chapter_error = None;
                            let mut open = request;
                            open.pages = pages;
                            self.pending_open = Some(open);
                            self.pending_open_from_library = from_library;
                        }
                        Ok(_) => {
                            let message = lang
                                .pick(
                                    "El capítulo no devolvió páginas para leer.",
                                    "The chapter returned no pages to read.",
                                )
                                .to_owned();
                            if self.detail.is_some() {
                                self.chapter_error = Some(message);
                            } else {
                                toasts.error(message);
                            }
                        }
                        Err(error) => {
                            if self.detail.is_some() {
                                self.chapter_error = Some(error);
                            } else {
                                toasts.error(error);
                            }
                        }
                    }
                }
            }
        }
        if self.results_loading && self.results_started.elapsed() > PARTIAL_AFTER {
            self.publish_results();
        }
    }

    /// Suma lo recibido sin mover lo que ya está en pantalla.
    fn publish_results(&mut self) {
        let items = aggregate_balanced(&self.results_source_ids, &self.results_buckets);
        extend_unique(&mut self.results, items);
    }

    fn finish_results(&mut self, lang: Language, toasts: &mut Toasts) {
        self.results_loading = false;
        self.publish_results();
        // Si fallaron todas, se vuelve a pedir la misma página.
        if !self.results_buckets.is_empty() {
            self.results_page = self.results_page.saturating_add(1);
        }
        self.results_buckets.clear();
        if self.results.is_empty() && !self.results_failed.is_empty() {
            self.results_error = Some(self.results_failed.join(" · "));
        } else {
            self.results_error = None;
            if !self.results_failed.is_empty() {
                toasts.warn(format!(
                    "{} {}",
                    lang.pick("Resultados parciales.", "Partial results."),
                    self.results_failed.join(" · ")
                ));
            }
        }
        self.results_failed.clear();
    }

    /// Descarta los pedidos de catálogo anteriores, en cola o en vuelo.
    fn bump_results_epoch(&mut self) {
        self.results_epoch = self.results_epoch.wrapping_add(1);
        self.results_live
            .store(self.results_epoch, Ordering::Relaxed);
    }

    fn reset_results(&mut self) {
        self.bump_results_epoch();
        self.detail_epoch = self.detail_epoch.wrapping_add(1);
        self.chapter_epoch = self.chapter_epoch.wrapping_add(1);
        self.results.clear();
        self.results_next.clear();
        self.results_page = 0;
        self.results_loading = false;
        self.results_pending = 0;
        self.results_buckets.clear();
        self.results_failed.clear();
        self.results_error = None;
        self.results_source_ids.clear();
        self.detail = None;
        self.chapter_loading = None;
        self.quick_loading = None;
        self.chapter_error = None;
    }

    #[allow(clippy::too_many_arguments)]
    fn show_offline(
        &mut self,
        ui: &mut Ui,
        ctx: &Context,
        suwayomi: &mut SuwayomiController,
        palette: &Palette,
        lang: Language,
        toasts: &mut Toasts,
        go_settings: &mut bool,
    ) {
        let mut retry = false;
        ui.add_space(6.0);
        egui::Frame::new()
            .fill(palette.card_bg)
            .stroke(Stroke::new(1.0, palette.border))
            .corner_radius(RADIUS_CARD)
            .inner_margin(Margin::same(16))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                match &suwayomi.status {
                    crate::repos::suwayomi::ConnectionStatus::Disabled => {
                        ui.label(
                            RichText::new(lang.pick(
                                "Suwayomi está desactivado",
                                "Suwayomi is disabled",
                            ))
                            .strong(),
                        );
                        ui.label(
                            RichText::new(lang.pick(
                                "Activalo en Ajustes, en Repositorios y servidor, para explorar catálogos online. La biblioteca local sigue disponible.",
                                "Enable it in Settings, under Repositories & server, to explore online catalogs. Your local library stays available.",
                            ))
                            .color(palette.muted),
                        );
                    }
                    crate::repos::suwayomi::ConnectionStatus::Checking => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(lang.pick(
                                "Conectando con Suwayomi…",
                                "Connecting to Suwayomi…",
                            ));
                        });
                    }
                    crate::repos::suwayomi::ConnectionStatus::Starting => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(
                                suwayomi
                                    .startup_detail
                                    .as_deref()
                                    .unwrap_or(lang.pick(
                                        "Iniciando Suwayomi…",
                                        "Starting Suwayomi…",
                                    )),
                            );
                        });
                    }
                    crate::repos::suwayomi::ConnectionStatus::Disconnected(message)
                    | crate::repos::suwayomi::ConnectionStatus::Error(message) => {
                        ui.label(
                            RichText::new(lang.pick(
                                "No se pudo conectar con Suwayomi",
                                "Could not connect to Suwayomi",
                            ))
                            .strong(),
                        );
                        ui.label(RichText::new(message).color(palette.muted));
                        if suwayomi.config.enabled {
                            retry = ui
                                .add(secondary_button(
                                    lang.pick("Reintentar conexión", "Retry connection"),
                                    palette,
                                ))
                                .clicked();
                        }
                    }
                    crate::repos::suwayomi::ConnectionStatus::Connected { .. } => {}
                }
                ui.add_space(8.0);
                if ui
                    .add(secondary_button(
                        lang.pick("Ir a Repositorios y servidor", "Go to Repositories & server"),
                        palette,
                    ))
                    .clicked()
                {
                    *go_settings = true;
                }
            });

        // Si venimos de Historial/Marcadores y el servidor está apagado o
        // desactivado, avisamos. Mientras arranca/comprueba, esperamos.
        let terminal_offline = matches!(
            suwayomi.status,
            crate::repos::suwayomi::ConnectionStatus::Disabled
                | crate::repos::suwayomi::ConnectionStatus::Disconnected(_)
                | crate::repos::suwayomi::ConnectionStatus::Error(_)
        );
        if terminal_offline {
            if self.pending_resume.take().is_some() {
                toasts.warn(lang.pick(
                    "Conectá Suwayomi para reanudar capítulos remotos.",
                    "Connect Suwayomi to resume remote chapters.",
                ));
            }
            if self.pending_detail.take().is_some() {
                toasts.warn(lang.pick(
                    "Conectá Suwayomi para abrir series marcadas.",
                    "Connect Suwayomi to open bookmarked series.",
                ));
            }
        }

        if retry {
            suwayomi.probe(ctx);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn show_no_sources(
        &mut self,
        ui: &mut Ui,
        ctx: &Context,
        suwayomi: &mut SuwayomiController,
        settings: &mut AppSettings,
        palette: &Palette,
        lang: Language,
        go_extensions: &mut bool,
    ) {
        let mut refresh = false;
        // Si llegó acá con fuentes instaladas, las ocultó el filtro adulto.
        let hidden = suwayomi.sources.len();
        egui::Frame::new()
            .fill(palette.card_bg)
            .stroke(Stroke::new(1.0, palette.border))
            .corner_radius(RADIUS_CARD)
            .inner_margin(Margin::same(16))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new(if hidden > 0 {
                        lang.pick("Todas tus fuentes están ocultas", "All your sources are hidden")
                    } else {
                        lang.pick("No hay fuentes instaladas", "No sources installed")
                    })
                    .strong(),
                );
                ui.label(
                    RichText::new(if hidden > 0 {
                        lang.pick(
                            "Tienen contenido adulto o mixto. Para verlas, activá «Incluir contenido adulto (18+)».",
                            "They have adult or mixed content. To see them, turn on “Include adult content (18+)”.",
                        )
                    } else {
                        lang.pick(
                            "Instalá una extensión desde la pestaña Extensiones y sus fuentes aparecerán acá.",
                            "Install an extension from the Extensions tab and its sources will appear here.",
                        )
                    })
                    .color(palette.muted),
                );
                if hidden > 0 {
                    ui.checkbox(
                        &mut settings.show_adult,
                        lang.pick("Incluir contenido adulto (18+)", "Include adult content (18+)"),
                    );
                }
                if let Some(error) = &suwayomi.sources_error {
                    ui.label(RichText::new(error).color(palette.error));
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if suwayomi.sources_loading {
                        ui.spinner();
                    }
                    if ui
                        .add_enabled(
                            !suwayomi.sources_loading,
                            secondary_button(
                                lang.pick("Actualizar fuentes", "Refresh sources"),
                                palette,
                            ),
                        )
                        .clicked()
                    {
                        refresh = true;
                    }
                    if ui
                        .add(secondary_button(
                            lang.pick("Ir a Extensiones", "Go to Extensions"),
                            palette,
                        ))
                        .clicked()
                    {
                        *go_extensions = true;
                    }
                });
            });
        if refresh {
            suwayomi.refresh_sources(ctx);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn show_results_toolbar(
        &mut self,
        ui: &mut Ui,
        ctx: &Context,
        server_url: &str,
        sources: &[Source],
        suwayomi: &mut SuwayomiController,
        settings: &mut AppSettings,
        _library: &LibraryData,
        palette: &Palette,
        lang: Language,
        toasts: &mut Toasts,
    ) {
        let mut new_selection: Option<Option<i64>> = None;
        let mut start_kind: Option<SourceMangaKind> = None;
        let mut refresh_sources = false;

        let selected_source = self
            .selected_source
            .and_then(|id| sources.iter().find(|source| source.id == id));
        let selected_text = match selected_source {
            Some(source) => source_label(source),
            None => lang
                .pick("Todas las preferidas", "All preferred")
                .to_owned(),
        };
        let supports_latest = match selected_source {
            Some(source) => source.supports_latest,
            None => sources
                .iter()
                .take(MAX_ACTIVE_SOURCES)
                .any(|source| source.supports_latest),
        };

        ui.horizontal(|ui| {
            let label = format!("{}: {selected_text}", lang.pick("Fuente", "Source"));
            let button = secondary_button(&label, palette).min_size(egui::vec2(220.0, 32.0));
            // Los clics adentro no lo cierran: se busca, se tilda 18+ y recién se elige.
            egui::containers::menu::MenuButton::from_button(button)
                .config(
                    egui::containers::menu::MenuConfig::new()
                        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside),
                )
                .ui(ui, |ui| {
                    ui.set_width(300.0);
                    let hint = lang.pick("Buscar fuente…", "Find a source…");
                    ui.add(text_input(&mut self.source_filter, hint).desired_width(f32::INFINITY));
                    let filter = self.source_filter.trim().to_lowercase();
                    ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let all = lang.pick("Todas las preferidas", "All preferred");
                        if filter.is_empty()
                            && ui
                                .selectable_label(self.selected_source.is_none(), all)
                                .clicked()
                        {
                            new_selection = Some(None);
                            ui.close();
                        }
                        for source in sources {
                            let mut label = source_label(source);
                            if source.is_adult() {
                                label.push_str(" · 18+");
                            }
                            if !label.to_lowercase().contains(&filter) {
                                continue;
                            }
                            let selected = self.selected_source == Some(source.id);
                            if ui.selectable_label(selected, label).clicked() {
                                new_selection = Some(Some(source.id));
                                ui.close();
                            }
                        }
                    });
                    ui.separator();
                    let adult = lang.pick(
                        "Incluir contenido adulto (18+)",
                        "Include adult content (18+)",
                    );
                    if ui.checkbox(&mut settings.show_adult, adult).changed() {
                        self.last_auto_key = None;
                    }
                    let hidden = suwayomi.sources.len().saturating_sub(sources.len());
                    if hidden > 0 && !settings.show_adult {
                        let text = if lang == Language::Es {
                            format!("{hidden} fuente(s) oculta(s) por contenido adulto o mixto")
                        } else {
                            format!("{hidden} source(s) hidden for adult or mixed content")
                        };
                        ui.label(RichText::new(text).small().color(palette.muted));
                    }
                    ui.separator();
                    if ui
                        .add_enabled(
                            !suwayomi.sources_loading,
                            secondary_button(
                                lang.pick("Recargar fuentes", "Reload sources"),
                                palette,
                            ),
                        )
                        .clicked()
                    {
                        refresh_sources = true;
                    }
                });
            if suwayomi.sources_loading {
                ui.spinner();
            }
            let active = active_source_ids(sources).len();
            if self.selected_source.is_none()
                && active == MAX_ACTIVE_SOURCES
                && sources.len() > active
            {
                let text = if lang == Language::Es {
                    format!("Se consultan {active} de {} fuentes", sources.len())
                } else {
                    format!("Querying {active} of {} sources", sources.len())
                };
                ui.label(RichText::new(text).small().color(palette.muted));
            }
            if let Some(error) = &suwayomi.sources_error {
                ui.label(RichText::new(error).small().color(palette.error));
            }
        });

        ui.add_space(8.0);

        ui.horizontal(|ui| {
            let buttons_width = if supports_latest { 258.0 } else { 170.0 };
            let input_width = (ui.available_width() - buttons_width).max(140.0);
            let hint = lang.pick("Buscar serie…", "Search series…");
            let input = ui.add(text_input(&mut self.query, hint).desired_width(input_width - 20.0));
            let enter = input.lost_focus() && ui.input(|state| state.key_pressed(egui::Key::Enter));
            let can_search = !self.query.trim().is_empty();
            let search_clicked = ui
                .add_enabled_ui(can_search, |ui| {
                    primary_button(ui, lang.pick("Buscar", "Search"), palette)
                })
                .inner
                .clicked();
            if search_clicked || (enter && can_search) {
                start_kind = Some(SourceMangaKind::Search);
            }
            if ui
                .add(secondary_button(lang.pick("Populares", "Popular"), palette))
                .clicked()
            {
                start_kind = Some(SourceMangaKind::Popular);
            }
            if supports_latest
                && ui
                    .add(secondary_button(lang.pick("Recientes", "Latest"), palette))
                    .clicked()
            {
                start_kind = Some(SourceMangaKind::Latest);
            }
        });

        if refresh_sources {
            suwayomi.refresh_sources(ctx);
        }

        if let Some(selection) = new_selection
            && selection != self.selected_source
        {
            self.selected_source = selection;
            self.last_auto_key = None;
            self.reset_results();
            let source_ids = match selection {
                Some(id) => vec![id],
                None => active_source_ids(sources),
            };
            let query = self.query.trim().to_owned();
            if !query.is_empty() {
                self.start_search(
                    ctx,
                    server_url,
                    source_ids,
                    SourceMangaKind::Search,
                    Some(query),
                    false,
                    lang,
                );
            } else {
                self.start_search(
                    ctx,
                    server_url,
                    source_ids,
                    SourceMangaKind::Popular,
                    None,
                    false,
                    lang,
                );
            }
        }

        if let Some(kind) = start_kind {
            let source_ids = match self.selected_source {
                Some(id) => vec![id],
                None => active_source_ids(sources),
            };
            let source_ids: Vec<i64> = if kind == SourceMangaKind::Latest {
                source_ids
                    .into_iter()
                    .filter(|id| {
                        sources
                            .iter()
                            .find(|source| source.id == *id)
                            .is_some_and(|source| source.supports_latest)
                    })
                    .collect()
            } else {
                source_ids
            };
            if source_ids.is_empty() {
                toasts.warn(lang.pick(
                    "No hay fuentes activas que soporten esta acción.",
                    "No active sources support this action.",
                ));
            } else {
                let query = match kind {
                    SourceMangaKind::Search => Some(self.query.trim().to_owned()),
                    SourceMangaKind::Popular | SourceMangaKind::Latest => None,
                };
                self.start_search(ctx, server_url, source_ids, kind, query, false, lang);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn show_results_area(
        &mut self,
        ui: &mut Ui,
        ctx: &Context,
        server_url: &str,
        sources: &[Source],
        library: &mut LibraryData,
        settings: &mut AppSettings,
        covers: &mut RemoteImageCache,
        palette: &Palette,
        lang: Language,
        toasts: &mut Toasts,
        outcome: &mut ExploreOutcome,
    ) {
        let mut load_more = false;
        let mut retry = false;

        if self.results_loading && self.results.is_empty() {
            if settings.explore_grid {
                skeleton_grid(ui, palette, lang);
            } else {
                skeleton_list(ui, palette, lang);
            }
            // Para mostrar lo parcial aunque no llegue ningún evento más.
            ctx.request_repaint_after(Duration::from_millis(250));
            return;
        }

        if let Some(error) = &self.results_error {
            egui::Frame::new()
                .fill(palette.card_bg)
                .stroke(Stroke::new(1.0, palette.error.gamma_multiply(0.6)))
                .corner_radius(RADIUS_CARD)
                .inner_margin(Margin::same(16))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new(lang.pick(
                            "No se pudieron obtener resultados",
                            "Could not fetch results",
                        ))
                        .strong()
                        .color(palette.error),
                    );
                    ui.label(RichText::new(error).color(palette.muted));
                    ui.add_space(4.0);
                    if ui
                        .add(secondary_button(lang.pick("Reintentar", "Retry"), palette))
                        .clicked()
                    {
                        retry = true;
                    }
                });
            if retry {
                let (kind, query) = match self.results_kind {
                    SourceMangaKind::Search => {
                        (self.results_kind, Some(self.results_query.clone()))
                    }
                    other => (other, None),
                };
                self.start_search(
                    ctx,
                    server_url,
                    self.results_source_ids.clone(),
                    kind,
                    query,
                    false,
                    lang,
                );
            }
            return;
        }

        if self.results.is_empty() && !self.results_loading {
            ui.add_space(8.0);
            ui.label(
                RichText::new(lang.pick(
                    "No se encontraron series con estos filtros.",
                    "No series found with these filters.",
                ))
                .color(palette.muted),
            );
            return;
        }

        // Las áreas de scroll ocupan todo el alto: reservar el pie para que
        // «Cargar más» no quede fuera de la ventana.
        let footer = if self.results_loading || !self.results_next.is_empty() {
            LOAD_MORE_FOOTER
        } else {
            0.0
        };
        let list_size = egui::vec2(
            ui.available_width(),
            (ui.available_height() - footer).max(0.0),
        );
        let action = ui
            .allocate_ui(list_size, |ui| {
                if settings.explore_grid {
                    render_results_grid(
                        ui,
                        covers,
                        &self.results,
                        server_url,
                        sources,
                        library,
                        palette,
                        lang,
                        self.quick_loading,
                        self.results_loading,
                    )
                } else {
                    render_results_list(
                        ui,
                        covers,
                        &self.results,
                        server_url,
                        sources,
                        library,
                        palette,
                        lang,
                        self.quick_loading,
                    )
                }
            })
            .inner;

        ui.add_space(10.0);
        ui.vertical_centered(|ui| {
            if self.results_loading {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(lang.pick("Cargando más…", "Loading more…"));
                });
            } else if !self.results_next.is_empty() {
                let label = lang.pick("Cargar más", "Load more");
                let button = secondary_button(label, palette).min_size(egui::vec2(200.0, 32.0));
                load_more = ui.add(button).clicked();
            }
        });

        if let Some(action) = action {
            match action {
                ResultAction::Open(manga) => {
                    covers.cancel_pending();
                    self.open_detail(ctx, server_url, manga);
                }
                ResultAction::ToggleBookmark(manga) => {
                    let changed = toggle_bookmark(library, server_url, &manga);
                    outcome.library_changed |= changed;
                    if changed {
                        if library.is_bookmarked(server_url, manga.id) {
                            toasts.success(lang.pick("Ahora seguís esta serie.", "Now following."));
                        } else {
                            toasts.info(lang.pick("Dejaste de seguirla.", "Unfollowed."));
                        }
                    }
                }
                ResultAction::QuickRead(manga) => {
                    if self.quick_loading.is_none() {
                        let resume = library.latest_progress_for_manga(server_url, manga.id).map(
                            |progress| {
                                let completed = progress.last_page.saturating_add(1)
                                    >= progress.total_pages.max(1)
                                    || library
                                        .read_chapters(server_url, manga.id)
                                        .is_some_and(|ids| ids.contains(&progress.chapter_id));
                                (progress.chapter_id, completed)
                            },
                        );
                        let key = group_setting_key(server_url, manga.id);
                        let group = settings.chapter_groups.get(&key).cloned();
                        self.start_quick_read(ctx, server_url, manga, resume, group, lang);
                    }
                }
            }
        } else if load_more && !self.results_loading {
            let kind = self.results_kind;
            let query = match kind {
                SourceMangaKind::Search => Some(self.results_query.clone()),
                SourceMangaKind::Popular | SourceMangaKind::Latest => None,
            };
            self.start_search(
                ctx,
                server_url,
                self.results_next.clone(),
                kind,
                query,
                true,
                lang,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn start_search(
        &mut self,
        ctx: &Context,
        server_url: &str,
        source_ids: Vec<i64>,
        kind: SourceMangaKind,
        query: Option<String>,
        append: bool,
        lang: Language,
    ) {
        if source_ids.is_empty() {
            return;
        }
        if append && (self.results_loading || self.results_next.is_empty()) {
            return;
        }
        if kind == SourceMangaKind::Search
            && query.as_deref().is_none_or(|text| text.trim().is_empty())
        {
            self.results_error = Some(
                lang.pick(
                    "Escribí un título para buscar o usá Populares/Recientes.",
                    "Type a title to search, or use Popular/Latest.",
                )
                .to_owned(),
            );
            return;
        }
        let client = match SuwayomiClient::for_api(server_url) {
            Ok(client) => client,
            Err(error) => {
                self.results_error = Some(error.to_string());
                self.results_loading = false;
                return;
            }
        };

        if !append {
            self.bump_results_epoch();
            self.results.clear();
            self.results_page = 0;
            self.results_kind = kind;
            self.results_query = query.clone().unwrap_or_default();
            self.results_source_ids = source_ids.clone();
            self.detail = None;
            self.detail_epoch = self.detail_epoch.wrapping_add(1);
            self.chapter_loading = None;
            self.quick_loading = None;
            self.chapter_error = None;
            self.chapter_epoch = self.chapter_epoch.wrapping_add(1);
        }
        let page = self.results_page.saturating_add(1);

        self.results_next.clear();
        self.results_loading = true;
        self.results_started = Instant::now();
        self.results_error = None;
        self.results_pending = source_ids.len();
        self.results_buckets.clear();
        self.results_failed.clear();

        let epoch = self.results_epoch;
        let tx = self.events_tx.clone();
        for source_id in source_ids {
            let client = client.clone();
            let tx = tx.clone();
            let ctx = ctx.clone();
            let query = query.clone();
            let live = Arc::clone(&self.results_live);
            self.pool.spawn(move || {
                if live.load(Ordering::Relaxed) != epoch {
                    return;
                }
                let result = client
                    .fetch_source_manga(source_id, kind, page, query.as_deref())
                    .map_err(|error| error.to_string());
                let _ = tx.send(ExploreEvent::SourceResults {
                    epoch,
                    source_id,
                    append,
                    result,
                });
                ctx.request_repaint();
            });
        }
    }

    fn open_detail(&mut self, ctx: &Context, server_url: &str, summary: MangaSummary) {
        self.detail_from_library = false;
        let client = match SuwayomiClient::for_api(server_url) {
            Ok(client) => client,
            Err(error) => {
                self.detail = Some(DetailState {
                    summary,
                    chapters: Vec::new(),
                    loading: false,
                    error: Some(error.to_string()),
                    stale: None,
                });
                return;
            }
        };

        let manga_id = summary.id;
        self.detail_epoch = self.detail_epoch.wrapping_add(1);
        self.chapter_epoch = self.chapter_epoch.wrapping_add(1);
        self.chapter_loading = None;
        self.chapter_error = None;
        self.chapter_search.clear();
        self.chapter_unread_only = false;
        self.chapter_descending = true;
        self.detail = Some(DetailState {
            summary,
            chapters: Vec::new(),
            loading: true,
            error: None,
            stale: None,
        });

        let epoch = self.detail_epoch;
        let tx = self.events_tx.clone();
        let ctx = ctx.clone();
        self.read_pool.spawn(move || {
            let result = client
                .manga_or_stored(manga_id)
                .map_err(|error| error.to_string());
            let _ = tx.send(ExploreEvent::Detail { epoch, result });
            ctx.request_repaint();
        });
    }

    fn start_chapter_pages(
        &mut self,
        ctx: &Context,
        server_url: &str,
        manga: &MangaSummary,
        chapters: &[Chapter],
        chapter: &Chapter,
        group: Option<&str>,
    ) {
        let client = match SuwayomiClient::for_api(server_url) {
            Ok(client) => client,
            Err(error) => {
                self.chapter_error = Some(error.to_string());
                return;
            }
        };

        self.chapter_epoch = self.chapter_epoch.wrapping_add(1);
        let epoch = self.chapter_epoch;
        self.chapter_loading = Some(chapter.id);
        self.chapter_error = None;

        let request = build_chapter_request(server_url, manga, chapters, chapter, group);
        let chapter_id = chapter.id;
        let tx = self.events_tx.clone();
        let ctx = ctx.clone();

        self.read_pool.spawn(move || {
            let result = client
                .fetch_chapter_pages(chapter_id)
                .map_err(|error| error.to_string());
            let _ = tx.send(ExploreEvent::ChapterPages {
                epoch,
                request,
                result,
            });
            ctx.request_repaint();
        });
    }

    fn start_quick_read(
        &mut self,
        ctx: &Context,
        server_url: &str,
        manga: MangaSummary,
        resume: Option<(i64, bool)>,
        group: Option<String>,
        lang: Language,
    ) {
        let client = match SuwayomiClient::for_api(server_url) {
            Ok(client) => client,
            Err(error) => {
                self.chapter_error = Some(error.to_string());
                return;
            }
        };
        self.chapter_epoch = self.chapter_epoch.wrapping_add(1);
        let epoch = self.chapter_epoch;
        self.quick_loading = Some(manga.id);
        self.chapter_error = None;
        let server = server_url.to_owned();
        let tx = self.events_tx.clone();
        let ctx = ctx.clone();

        self.read_pool.spawn(move || {
            let result = (|| -> Result<(RemoteChapterOpen, Vec<String>), String> {
                let (detail, _) = client
                    .manga_or_stored(manga.id)
                    .map_err(|error| error.to_string())?;
                let keep = resume.map(|(chapter_id, _)| chapter_id);
                let ordered = ordered_chapters(&detail.chapters, group.as_deref(), keep);
                let target = resume
                    .and_then(|(chapter_id, completed)| {
                        let index = ordered
                            .iter()
                            .position(|chapter| chapter.id == chapter_id)?;
                        if completed {
                            ordered.get(index + 1).or_else(|| ordered.get(index))
                        } else {
                            ordered.get(index)
                        }
                    })
                    .cloned()
                    .or_else(|| ordered.first().cloned())
                    .ok_or_else(|| {
                        lang.pick(
                            "La serie no tiene capítulos disponibles para leer.",
                            "The series has no chapters available to read.",
                        )
                        .to_owned()
                    })?;
                let pages = client
                    .fetch_chapter_pages(target.id)
                    .map_err(|error| error.to_string())?;
                let request = build_chapter_request(
                    &server,
                    &detail.manga,
                    &detail.chapters,
                    &target,
                    group.as_deref(),
                );
                Ok((request, pages))
            })();
            match result {
                Ok((request, pages)) => {
                    let _ = tx.send(ExploreEvent::ChapterPages {
                        epoch,
                        request,
                        result: Ok(pages),
                    });
                }
                Err(error) => {
                    let _ = tx.send(ExploreEvent::ChapterPages {
                        epoch,
                        request: RemoteChapterOpen {
                            server,
                            manga_id: 0,
                            manga_title: String::new(),
                            chapters: Vec::new(),
                            start_chapter_id: 0,
                            start_chapter_name: String::new(),
                            pages: Vec::new(),
                        },
                        result: Err(error),
                    });
                }
            }
            ctx.request_repaint();
        });
    }

    fn start_resume_chapter(
        &mut self,
        ctx: &Context,
        server_url: &str,
        pending: PendingResume,
        group: Option<String>,
        toasts: &mut Toasts,
    ) {
        let client = match SuwayomiClient::for_api(server_url) {
            Ok(client) => client,
            Err(error) => {
                toasts.error(error.to_string());
                return;
            }
        };
        self.chapter_epoch = self.chapter_epoch.wrapping_add(1);
        let epoch = self.chapter_epoch;
        self.resume_in_flight = Some((epoch, pending.title.clone()));
        self.chapter_error = None;
        self.detail = None;
        self.chapter_loading = None;
        let server = server_url.to_owned();
        let tx = self.events_tx.clone();
        let ctx = ctx.clone();

        self.read_pool.spawn(move || {
            let (manga_title, fallback_chapter) = split_progress_title(&pending.title);
            let result = (|| -> Result<(RemoteChapterOpen, Vec<String>), String> {
                let detail = client
                    .manga_or_stored(pending.manga_id)
                    .ok()
                    .map(|(detail, _)| detail);
                let ordered = detail
                    .as_ref()
                    .map(|detail| {
                        let keep = Some(pending.chapter_id);
                        ordered_chapters(&detail.chapters, group.as_deref(), keep)
                    })
                    .unwrap_or_default();
                let manga_title = detail
                    .as_ref()
                    .map(|detail| detail.manga.title.clone())
                    .filter(|title| !title.trim().is_empty())
                    .unwrap_or(manga_title);
                let chapter_name = ordered
                    .iter()
                    .find(|chapter| chapter.id == pending.chapter_id)
                    .map(chapter_display_name)
                    .unwrap_or(fallback_chapter);
                let pages = client
                    .fetch_chapter_pages(pending.chapter_id)
                    .map_err(|error| error.to_string())?;
                let request = RemoteChapterOpen {
                    server,
                    manga_id: pending.manga_id,
                    manga_title,
                    chapters: if ordered.is_empty() {
                        vec![RemoteChapterInfo {
                            number: None,
                            id: pending.chapter_id,
                            name: chapter_name.clone(),
                        }]
                    } else {
                        chapter_infos(&ordered)
                    },
                    start_chapter_id: pending.chapter_id,
                    start_chapter_name: chapter_name,
                    pages: Vec::new(),
                };
                Ok((request, pages))
            })();
            match result {
                Ok((request, pages)) => {
                    let _ = tx.send(ExploreEvent::ChapterPages {
                        epoch,
                        request,
                        result: Ok(pages),
                    });
                }
                Err(error) => {
                    let _ = tx.send(ExploreEvent::ChapterPages {
                        epoch,
                        request: RemoteChapterOpen {
                            server: String::new(),
                            manga_id: 0,
                            manga_title: String::new(),
                            chapters: Vec::new(),
                            start_chapter_id: 0,
                            start_chapter_name: String::new(),
                            pages: Vec::new(),
                        },
                        result: Err(error),
                    });
                }
            }
            ctx.request_repaint();
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn show_detail(
        &mut self,
        ui: &mut Ui,
        ctx: &Context,
        server_url: &str,
        sources: &[Source],
        library: &mut LibraryData,
        settings: &mut AppSettings,
        covers: &mut RemoteImageCache,
        palette: &Palette,
        lang: Language,
        toasts: &mut Toasts,
        outcome: &mut ExploreOutcome,
        downloads: &mut Downloads,
        anilist: &mut AniList,
    ) {
        let mut mark: Option<(Vec<i64>, bool)> = None;
        let mut download: Option<DownloadAction> = None;
        let mut group_choice: Option<Option<String>> = None;
        let mut go_back = false;
        let mut retry_detail = false;
        let mut bookmark_clicked = false;
        let mut read_chapter: Option<Chapter> = None;

        let back_label = if self.detail_from_library {
            lang.pick("Volver a Biblioteca", "Back to Library")
        } else {
            lang.pick("Volver a resultados", "Back to results")
        };
        if ui.add(secondary_button(back_label, palette)).clicked() {
            go_back = true;
        }
        ui.add_space(10.0);

        if let Some(detail) = self.detail.as_ref() {
            let summary = detail.summary.clone();
            let chapters_snapshot = detail.chapters.clone();
            let loading = detail.loading;
            let error = detail.error.clone();
            let stale = detail.stale.clone();

            let progress = library
                .latest_progress_for_manga(server_url, summary.id)
                .cloned();
            let bookmarked = library.is_bookmarked(server_url, summary.id);
            let source = summary
                .source_id
                .and_then(|source_id| sources.iter().find(|source| source.id == source_id));
            let source_name = source
                .map(source_label)
                .unwrap_or_else(|| lang.pick("Fuente desconocida", "Unknown source").to_owned());
            let is_adult = source.is_some_and(Source::is_adult)
                || source
                    .map(|source| content_warning_is_adult(&source.content_warning))
                    .unwrap_or(false);

            let group_key = group_setting_key(server_url, summary.id);
            let group = settings.chapter_groups.get(&group_key).cloned();
            let group_names = groups(&chapters_snapshot);
            let keep = progress.as_ref().map(|progress| progress.chapter_id);
            let ordered = ordered_chapters(&chapters_snapshot, group.as_deref(), keep);
            let read = read_keys(library, server_url, summary.id, &chapters_snapshot);
            // Abrir la serie da por vistos sus capítulos.
            if bookmarked && !loading && error.is_none() && !chapters_snapshot.is_empty() {
                let keys = chapter_keys(&chapters_snapshot);
                outcome.library_changed |= library.mark_seen(server_url, summary.id, &keys);
            }
            let total_chapters = ordered.len();
            let last_chapter_name = ordered.last().map(chapter_display_name);
            let progress_index = progress.as_ref().and_then(|progress| {
                ordered
                    .iter()
                    .position(|chapter| chapter.id == progress.chapter_id)
            });
            let progress_completed =
                progress_index.is_some_and(|index| read.contains(&chapter_key(&ordered[index])));
            // Si el último capítulo leído ya terminó, el CTA avanza al siguiente.
            let target_resume = progress_index.and_then(|index| {
                if progress_completed {
                    ordered.get(index + 1).cloned()
                } else {
                    ordered.get(index).cloned()
                }
            });
            let cta_chapter = target_resume
                .or_else(|| {
                    ordered
                        .iter()
                        .find(|chapter| !read.contains(&chapter_key(chapter)))
                        .cloned()
                })
                .or_else(|| ordered.first().cloned());
            let cta_label = if progress.is_some() && progress_chapter_available(&ordered, &progress)
            {
                lang.pick("Continuar leyendo", "Continue reading")
            } else {
                lang.pick("Comenzar a leer", "Start reading")
            };

            // Portada y acciones fijas a la izquierda; a la derecha, los datos y
            // debajo los capítulos, que son lo único que se desplaza.
            let side_width = if ui.available_width() >= 760.0 {
                220.0
            } else {
                150.0
            };
            let height = ui.available_height();
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 24.0;
                ui.allocate_ui_with_layout(
                    egui::vec2(side_width, height),
                    Layout::top_down(Align::LEFT),
                    |ui| {
                        ui.set_width(side_width);
                        ui.spacing_mut().item_spacing.y = 8.0;
                        let cover = cover_size(side_width);
                        remote_cover(
                            ui,
                            covers,
                            server_url,
                            summary.thumbnail_url.as_deref(),
                            cover,
                            480,
                            palette,
                            lang,
                            &summary.title,
                            Sense::hover(),
                        );
                        let full = egui::vec2(side_width, 32.0);
                        if let Some(chapter) = &cta_chapter {
                            let enabled = !loading && !ordered.is_empty();
                            if ui
                                .add_enabled_ui(enabled, |ui| {
                                    primary_button_sized(ui, cta_label, Some(side_width), palette)
                                })
                                .inner
                                .clicked()
                            {
                                read_chapter = Some(chapter.clone());
                            }
                        }
                        let bookmark_label = if bookmarked {
                            lang.pick("Siguiendo", "Following")
                        } else {
                            lang.pick("Seguir", "Follow")
                        };
                        let follow =
                            secondary_button(bookmark_label, palette).selected(bookmarked);
                        if ui.add_sized(full, follow).clicked() {
                            bookmark_clicked = true;
                        }
                        let pending: Vec<i64> = ordered
                            .iter()
                            .filter(|chapter| {
                                !read.contains(&chapter_key(chapter))
                                    && downloads.state(chapter) == ChapterDownload::Missing
                            })
                            .map(|chapter| chapter.id)
                            .collect();
                        if !pending.is_empty() {
                            let label = format!(
                                "{} ({})",
                                lang.pick("Descargar no leídos", "Download unread"),
                                pending.len()
                            );
                            let button = secondary_button(&label, palette);
                            if ui.add_sized(full, button).clicked() {
                                download = Some(DownloadAction::Enqueue(pending));
                            }
                        }
                        anilist.show_link(ui, server_url, summary.id, &summary.title, palette, lang);
                    },
                );

                ui.vertical(|ui| {
                    ui.set_width(ui.available_width().max(200.0));
                    ui.spacing_mut().item_spacing.y = 6.0;
                    ui.add(
                        egui::Label::new(
                            RichText::new(&summary.title).heading().color(palette.text),
                        )
                        .wrap(),
                    );
                    let mut creators = Vec::new();
                    if let Some(author) = clean_optional(&summary.author) {
                        creators.push(format!("{}: {author}", lang.pick("Autor", "Author")));
                    }
                    if let Some(artist) = clean_optional(&summary.artist)
                        && clean_optional(&summary.author).as_deref() != Some(artist.as_str())
                    {
                        creators.push(format!("{}: {artist}", lang.pick("Artista", "Artist")));
                    }
                    if !creators.is_empty() {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 16.0;
                            for creator in &creators {
                                ui.label(RichText::new(creator).size(12.5).color(palette.muted));
                            }
                        });
                    }

                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                        chip(ui, &status_label(&summary.status, lang), palette);
                        chip(ui, &source_name, palette);
                        if is_adult {
                            chip_colored(
                                ui,
                                "18+",
                                lerp_color(palette.card_bg, palette.warn, 0.22),
                                palette.warn,
                                palette,
                            );
                        }
                        if progress.is_some() {
                            chip_accent(ui, lang.pick("Leyendo", "Reading"), palette);
                        }
                    });

                    if let Some(description) = summary.description.as_deref() {
                        ui.add_space(2.0);
                        // 65 caracteres por línea, para que se pueda leer de corrido.
                        let measure = ui.available_width().min(520.0);
                        ScrollArea::vertical()
                            .id_salt("koma_explore_description")
                            .max_height(110.0)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                ui.set_max_width(measure);
                                markdown_ui(ui, description, palette);
                            });
                    }

                    if !summary.genre.is_empty() {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                            for genre in &summary.genre {
                                let clean = plain_text(genre, 28);
                                if !clean.is_empty() {
                                    chip(ui, &clean, palette);
                                }
                            }
                        });
                    }

                    let mut info = if lang == Language::Es {
                        format!("{total_chapters} capítulos")
                    } else {
                        format!("{total_chapters} chapters")
                    };
                    if let Some(last) = &last_chapter_name {
                        info.push_str(&format!(" · {}: {last}", lang.pick("Último", "Latest")));
                    }
                    ui.label(RichText::new(info).size(11.5).color(palette.muted));
                    ui.separator();
                    ui.add_space(2.0);
            if loading {
                skeleton_chapters(ui, palette, lang);
            } else if let Some(error) = error {
                ui.label(RichText::new(error).color(palette.error));
                if ui
                    .add(secondary_button(lang.pick("Reintentar", "Retry"), palette))
                    .clicked()
                {
                    retry_detail = true;
                }
            } else if chapters_snapshot.is_empty() {
                ui.label(
                    RichText::new(lang.pick(
                        "Esta serie no tiene capítulos listados.",
                        "This series has no listed chapters.",
                    ))
                    .color(palette.muted),
                );
            } else {
                if let Some(reason) = &stale {
                    let text = lang.pick(
                        "La fuente no responde: se muestra lo que Suwayomi tiene guardado. Solo los capítulos descargados se pueden leer sin internet.",
                        "The source is not answering: showing what Suwayomi has saved. Only downloaded chapters can be read without internet.",
                    );
                    ui.label(RichText::new(text).color(palette.warn))
                        .on_hover_text(reason);
                    ui.add_space(6.0);
                }
                // Con un solo grupo no hay nada que elegir.
                if group_names.len() > 1 {
                    let name_of = |name: &str| {
                        if name.is_empty() {
                            lang.pick("Sin grupo", "No group").to_owned()
                        } else {
                            plain_text(name, 60)
                        }
                    };
                    let automatic = lang.pick("Automático", "Automatic");
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(lang.pick("Grupo", "Group")).color(palette.muted));
                        egui::ComboBox::from_id_salt("koma_chapter_group")
                            .selected_text(
                                group
                                    .as_deref()
                                    .map_or_else(|| automatic.to_owned(), name_of),
                            )
                            .show_ui(ui, |ui| {
                                if ui.selectable_label(group.is_none(), automatic).clicked() {
                                    group_choice = Some(None);
                                }
                                for name in &group_names {
                                    let selected = group.as_deref() == Some(name.as_str());
                                    if ui.selectable_label(selected, name_of(name)).clicked() {
                                        group_choice = Some(Some(name.clone()));
                                    }
                                }
                            });
                    });
                    ui.add_space(6.0);
                }
                self.show_chapter_list(
                    ui,
                    server_url,
                    &ordered_chapters(&chapters_snapshot, group.as_deref(), None),
                    &chapters_snapshot,
                    &read,
                    library,
                    palette,
                    lang,
                    &mut read_chapter,
                    &mut mark,
                    downloads,
                    &mut download,
                );
            }
                });
            });
            // También cuenta lo marcado a mano y lo leído antes de vincular.
            if let Some(number) = chapters_snapshot
                .iter()
                .filter(|chapter| read.contains(&chapter_key(chapter)))
                .filter_map(|chapter| chapter.chapter_number)
                .reduce(f32::max)
            {
                anilist.reached(server_url, summary.id, number);
            }
        }

        if download.is_some() {
            downloads.request(ctx, download);
        }

        if let Some(detail) = self.detail.as_ref() {
            let manga_id = detail.summary.id;
            if let Some((ids, read)) = mark {
                outcome.library_changed |= library.set_read(server_url, manga_id, &ids, read);
            }
            if let Some(choice) = group_choice {
                let key = group_setting_key(server_url, manga_id);
                match choice {
                    Some(group) => settings.chapter_groups.insert(key, group),
                    None => settings.chapter_groups.remove(&key),
                };
                ctx.request_repaint();
            }
        }

        if bookmark_clicked
            && let Some(summary) = self.detail.as_ref().map(|detail| detail.summary.clone())
        {
            let changed = toggle_bookmark(library, server_url, &summary);
            outcome.library_changed |= changed;
            if changed {
                if library.is_bookmarked(server_url, summary.id) {
                    toasts.success(lang.pick("Ahora seguís esta serie.", "Now following."));
                } else {
                    toasts.info(lang.pick("Dejaste de seguirla.", "Unfollowed."));
                }
            }
        }

        if go_back {
            outcome.back_to_library = std::mem::take(&mut self.detail_from_library);
            covers.cancel_pending();
            self.detail = None;
            self.detail_epoch = self.detail_epoch.wrapping_add(1);
            self.chapter_epoch = self.chapter_epoch.wrapping_add(1);
            self.chapter_loading = None;
            self.chapter_error = None;
            self.chapter_search.clear();
            self.chapter_unread_only = false;
        } else if retry_detail {
            if let Some(summary) = self.detail.as_ref().map(|detail| detail.summary.clone()) {
                self.open_detail(ctx, server_url, summary);
            }
        } else if let Some(chapter) = read_chapter
            && let Some(detail) = self.detail.as_ref()
        {
            let summary = detail.summary.clone();
            let chapters = detail.chapters.clone();
            let key = group_setting_key(server_url, summary.id);
            let group = settings.chapter_groups.get(&key).map(String::as_str);
            self.start_chapter_pages(ctx, server_url, &summary, &chapters, &chapter, group);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn show_chapter_list(
        &mut self,
        ui: &mut Ui,
        server_url: &str,
        versions: &[Chapter],
        chapters: &[Chapter],
        read: &HashSet<String>,
        library: &LibraryData,
        palette: &Palette,
        lang: Language,
        read_chapter: &mut Option<Chapter>,
        mark: &mut Option<(Vec<i64>, bool)>,
        downloads: &Downloads,
        download: &mut Option<DownloadAction>,
    ) {
        let mut ordered = versions.to_vec();
        if self.chapter_descending {
            ordered.reverse();
        }
        let filter = self.chapter_search.trim().to_lowercase();

        let filtered: Vec<&Chapter> = ordered
            .iter()
            .filter(|chapter| {
                if self.chapter_unread_only && read.contains(&chapter_key(chapter)) {
                    return false;
                }
                if filter.is_empty() {
                    return true;
                }
                let name = chapter_display_name(chapter).to_lowercase();
                let scanlator = chapter.scanlator.clone().unwrap_or_default().to_lowercase();
                name.contains(&filter) || scanlator.contains(&filter)
            })
            .collect();

        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
            ui.label(
                RichText::new(if lang == Language::Es {
                    format!("Capítulos ({} de {})", filtered.len(), versions.len())
                } else {
                    format!("Chapters ({} of {})", filtered.len(), versions.len())
                })
                .font(bold_font(13.5))
                .color(palette.text),
            );
            let hint = lang.pick("Buscar capítulo…", "Search chapter…");
            ui.add(text_input(&mut self.chapter_search, hint).desired_width(180.0));
            ui.checkbox(
                &mut self.chapter_unread_only,
                lang.pick("Solo no leídos", "Unread only"),
            );
            let order_label = if self.chapter_descending {
                lang.pick("Más recientes primero", "Newest first")
            } else {
                lang.pick("Más antiguos primero", "Oldest first")
            };
            if ui.add(secondary_button(order_label, palette)).clicked() {
                self.chapter_descending = !self.chapter_descending;
            }
        });

        if let Some(error) = &self.chapter_error {
            ui.label(RichText::new(error).color(palette.error));
        }

        if filtered.is_empty() {
            ui.add_space(6.0);
            ui.label(
                RichText::new(lang.pick(
                    "Ningún capítulo coincide con el filtro.",
                    "No chapter matches the filter.",
                ))
                .color(palette.muted),
            );
            return;
        }

        let chapter_loading = self.chapter_loading;
        let mut open_chapter: Option<Chapter> = None;
        ScrollArea::vertical()
            .id_salt("koma_explore_chapters")
            .auto_shrink([false, false])
            .show_rows(ui, CHAPTER_ROW_HEIGHT, filtered.len(), |ui, range| {
                for index in range {
                    let chapter = filtered[index];
                    let progress: Option<&RemoteProgress> =
                        library.remote_progress(server_url, chapter.id);
                    let completed = read.contains(&chapter_key(chapter));
                    let in_progress = progress.is_some() && !completed;
                    let row_width = ui.available_width();
                    let row_rect = egui::Rect::from_min_size(
                        ui.cursor().min,
                        egui::vec2(row_width, CHAPTER_ROW_HEIGHT),
                    );
                    let row_response = ui.interact(
                        row_rect,
                        ui.make_persistent_id(("chapter", chapter.id)),
                        Sense::click(),
                    );
                    let hover_t = ui.ctx().animate_bool_with_time(
                        row_response.id.with("ch_hover"),
                        row_response.hovered(),
                        MOTION,
                    );
                    let inner_height = CHAPTER_ROW_HEIGHT - 12.0;
                    let mut row_clicked = false;
                    let mut button_clicked = false;

                    egui::Frame::new()
                        .fill(palette.card_hover.gamma_multiply(hover_t))
                        .corner_radius(RADIUS_CARD)
                        .inner_margin(Margin::symmetric(10, 6))
                        .show(ui, |ui| {
                            ui.set_width((row_width - 20.0).max(80.0));
                            ui.set_height(inner_height);
                            ui.spacing_mut().item_spacing = egui::vec2(12.0, 0.0);
                            ui.horizontal(|ui| {
                                let remaining = ui.available_width().max(100.0);
                                let right_width = 58.0 + 8.0 + 88.0 + 8.0 + 64.0 + 8.0 + 108.0;
                                let info_width = (remaining - right_width - 12.0).max(80.0);

                                ui.allocate_ui_with_layout(
                                    egui::vec2(info_width, inner_height),
                                    Layout::top_down(Align::LEFT),
                                    |ui| {
                                        ui.set_width(info_width);
                                        ui.set_height(inner_height);
                                        ui.spacing_mut().item_spacing.y = 3.0;
                                        let title_text =
                                            RichText::new(chapter_display_name(chapter));
                                        let title_text = if completed {
                                            title_text.size(13.0).color(palette.muted)
                                        } else {
                                            title_text.font(bold_font(13.0)).color(palette.text)
                                        };
                                        ui.add(egui::Label::new(title_text).truncate());

                                        let mut meta = Vec::new();
                                        if let Some(date) =
                                            chapter.upload_date.and_then(|ms| format_date(ms, lang))
                                        {
                                            meta.push(date);
                                        }
                                        if let Some(scanlator) = clean_optional(&chapter.scanlator)
                                        {
                                            meta.push(scanlator);
                                        }
                                        if chapter.page_count > 0 {
                                            meta.push(format!(
                                                "{} {}",
                                                chapter.page_count,
                                                lang.pick("págs.", "pages")
                                            ));
                                        }
                                        if let Some(progress) = progress.filter(|_| !completed) {
                                            meta.push(if lang == Language::Es {
                                                format!(
                                                    "pág. {}/{}",
                                                    progress
                                                        .last_page
                                                        .saturating_add(1)
                                                        .min(progress.total_pages.max(1)),
                                                    progress.total_pages.max(1)
                                                )
                                            } else {
                                                format!(
                                                    "page {}/{}",
                                                    progress
                                                        .last_page
                                                        .saturating_add(1)
                                                        .min(progress.total_pages.max(1)),
                                                    progress.total_pages.max(1)
                                                )
                                            });
                                        }
                                        if !meta.is_empty() {
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(meta.join(" · "))
                                                        .size(11.5)
                                                        .color(palette.muted),
                                                )
                                                .truncate(),
                                            );
                                        }
                                        if let Some(progress) = progress.filter(|_| !completed) {
                                            let fraction = (progress.last_page.saturating_add(1)
                                                as f32
                                                / progress.total_pages.max(1) as f32)
                                                .clamp(0.0, 1.0);
                                            ui.add_space(3.0);
                                            progress_bar(
                                                ui,
                                                fraction,
                                                info_width.min(160.0),
                                                palette,
                                            );
                                        }
                                    },
                                );

                                ui.allocate_ui_with_layout(
                                    egui::vec2(right_width, inner_height),
                                    Layout::right_to_left(Align::Center),
                                    |ui| {
                                        ui.set_width(right_width);
                                        ui.spacing_mut().item_spacing.x = 8.0;
                                        // Si no, los botones miden 32 y se desalinean.
                                        ui.spacing_mut().interact_size.y = 28.0;
                                        let is_loading = chapter_loading == Some(chapter.id);
                                        let label = if completed {
                                            lang.pick("Abrir", "Open")
                                        } else if in_progress {
                                            lang.pick("Continuar", "Continue")
                                        } else {
                                            lang.pick("Leer", "Read")
                                        };
                                        let button_label = if is_loading {
                                            lang.pick("Cargando…", "Loading…")
                                        } else {
                                            label
                                        };
                                        if ui
                                            .add_enabled(
                                                chapter_loading.is_none(),
                                                compact_button(button_label, palette)
                                                    .min_size(egui::vec2(88.0, 28.0)),
                                            )
                                            .clicked()
                                        {
                                            button_clicked = true;
                                        }

                                        download_control(
                                            ui,
                                            downloads.state(chapter),
                                            chapter.id,
                                            palette,
                                            lang,
                                            download,
                                        );

                                        let mark_label = lang.pick("Marcar", "Mark");
                                        egui::containers::menu::MenuButton::from_button(
                                            compact_button(mark_label, palette)
                                                .min_size(egui::vec2(64.0, 28.0)),
                                        )
                                        .ui(ui, |ui| {
                                            let (label, value) = if completed {
                                                (lang.pick("No leído", "Unread"), false)
                                            } else {
                                                (lang.pick("Leído", "Read"), true)
                                            };
                                            if ui.button(label).clicked() {
                                                *mark =
                                                    Some((version_ids(chapters, chapter), value));
                                                ui.close();
                                            }
                                            let previous = lang
                                                .pick("Anteriores como leídos", "Previous as read");
                                            if ui.button(previous).clicked() {
                                                let ids = versions
                                                    .iter()
                                                    .take_while(|other| other.id != chapter.id)
                                                    .flat_map(|other| version_ids(chapters, other))
                                                    .collect();
                                                *mark = Some((ids, true));
                                                ui.close();
                                            }
                                        });

                                        let (slot, _) = ui.allocate_exact_size(
                                            egui::vec2(58.0, 18.0),
                                            Sense::hover(),
                                        );
                                        if completed {
                                            ui.painter_at(slot).text(
                                                slot.center(),
                                                egui::Align2::CENTER_CENTER,
                                                lang.pick("Leído", "Read"),
                                                egui::FontId::proportional(11.5),
                                                palette.muted,
                                            );
                                        } else if in_progress {
                                            ui.painter_at(slot).text(
                                                slot.center(),
                                                egui::Align2::CENTER_CENTER,
                                                lang.pick("Leyendo", "Reading"),
                                                egui::FontId::proportional(11.5),
                                                palette.accent,
                                            );
                                        }
                                    },
                                );
                            });
                        });
                    ui.painter().hline(
                        row_rect.x_range().shrink(10.0),
                        row_rect.bottom(),
                        Stroke::new(1.0, palette.border),
                    );
                    if row_response.clicked() {
                        row_clicked = true;
                    }
                    if (row_clicked || button_clicked) && chapter_loading.is_none() {
                        open_chapter = Some(chapter.clone());
                    }
                }
            });

        if let Some(chapter) = open_chapter {
            *read_chapter = Some(chapter);
        }
    }
}

/// «Descargar», o el estado con su acción en un menú.
fn download_control(
    ui: &mut Ui,
    state: ChapterDownload,
    chapter_id: i64,
    palette: &Palette,
    lang: Language,
    download: &mut Option<DownloadAction>,
) {
    let ids = || vec![chapter_id];
    let size = egui::vec2(108.0, 28.0);
    ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
        ui.set_min_size(size);
        let cancel = lang.pick("Cancelar", "Cancel");
        let title = match state {
            ChapterDownload::Missing => {
                let label = lang.pick("Descargar", "Download");
                let button = compact_button(label, palette).min_size(size);
                if ui.add(button).clicked() {
                    *download = Some(DownloadAction::Enqueue(ids()));
                }
                return;
            }
            ChapterDownload::Queued => lang.pick("En cola", "Queued").to_owned(),
            ChapterDownload::Downloading(progress) => {
                format!("{:.0} %", progress.clamp(0.0, 1.0) * 100.0)
            }
            ChapterDownload::Failed => lang.pick("Falló", "Failed").to_owned(),
            ChapterDownload::Done => lang.pick("Descargado", "Downloaded").to_owned(),
        };
        ui.menu_button(title, |ui| {
            if state == ChapterDownload::Done {
                let label = lang.pick("Borrar descarga", "Delete download");
                if ui.button(label).clicked() {
                    *download = Some(DownloadAction::Delete(ids()));
                    ui.close();
                }
                return;
            }
            if state == ChapterDownload::Failed
                && ui.button(lang.pick("Reintentar", "Retry")).clicked()
            {
                *download = Some(DownloadAction::Enqueue(ids()));
                ui.close();
            }
            if ui.button(cancel).clicked() {
                *download = Some(DownloadAction::Dequeue(ids()));
                ui.close();
            }
        });
    });
}

/// Fecha local de publicación; `None` si la fuente no la informa.
fn format_date(millis: i64, lang: Language) -> Option<String> {
    let date = chrono::DateTime::from_timestamp_millis(millis).filter(|_| millis > 0)?;
    let format = lang.pick("%d/%m/%Y", "%Y-%m-%d");
    Some(
        date.with_timezone(&chrono::Local)
            .format(format)
            .to_string(),
    )
}

fn source_label(source: &Source) -> String {
    let name = if source.display_name.trim().is_empty() {
        source.name.trim()
    } else {
        source.display_name.trim()
    };
    let lang = source.lang.trim();
    if lang.is_empty() || lang.eq_ignore_ascii_case("localsourcelang") {
        name.to_owned()
    } else if is_multi_language(lang) {
        format!("{name} (Multi)")
    } else {
        format!("{name} ({lang})")
    }
}

fn prioritized_sources(sources: &[Source], settings: &AppSettings) -> Vec<Source> {
    let mut filtered: Vec<Source> = sources
        .iter()
        .filter(|source| settings.show_adult || !source.is_adult())
        .cloned()
        .collect();
    filtered.sort_by_key(|source| {
        let lang = source.lang.to_lowercase();
        let rank = if let Some(position) = settings.language_rank(&lang) {
            (0_u8, position)
        } else if is_multi_language(&lang) {
            (1_u8, 0)
        } else {
            (2_u8, 0)
        };
        (rank, lang, source_label(source).to_lowercase())
    });
    filtered
}

fn active_source_ids(sources: &[Source]) -> Vec<i64> {
    let mut ids: Vec<i64> = sources
        .iter()
        .filter(|source| !source.lang.eq_ignore_ascii_case("localsourcelang"))
        .take(MAX_ACTIVE_SOURCES)
        .map(|source| source.id)
        .collect();
    if ids.is_empty() {
        ids = sources.iter().take(1).map(|source| source.id).collect();
    }
    ids
}

fn auto_home_key(server: &str, ids: &[i64], settings: &AppSettings) -> String {
    format!(
        "{server}|{:?}|{}|{}",
        ids,
        settings.show_adult,
        settings.effective_languages().join(",")
    )
}

fn aggregate_balanced(
    order: &[i64],
    buckets: &HashMap<i64, Vec<MangaSummary>>,
) -> Vec<MangaSummary> {
    let max_len = order
        .iter()
        .filter_map(|id| buckets.get(id).map(Vec::len))
        .max()
        .unwrap_or(0);
    let mut seen = HashSet::new();
    let mut result = Vec::new();
    for round in 0..max_len {
        for source_id in order {
            if let Some(item) = buckets.get(source_id).and_then(|items| items.get(round))
                && seen.insert(item.id)
            {
                result.push(item.clone());
            }
        }
    }
    result
}

fn extend_unique(results: &mut Vec<MangaSummary>, new_items: Vec<MangaSummary>) {
    let mut seen: HashSet<i64> = results.iter().map(|manga| manga.id).collect();
    for item in new_items {
        if seen.insert(item.id) {
            results.push(item);
        }
    }
}

fn clean_optional(value: &Option<String>) -> Option<String> {
    value
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| plain_text(value, 120))
}

/// Clave de `settings.json` para el grupo elegido de una serie.
fn group_setting_key(server: &str, manga_id: i64) -> String {
    format!("{server}|{manga_id}")
}

/// Capítulos leídos (por número): marcados a mano o terminados, en cualquier versión.
fn read_keys(
    library: &LibraryData,
    server: &str,
    manga_id: i64,
    chapters: &[Chapter],
) -> HashSet<String> {
    let marked = library.read_chapters(server, manga_id);
    chapters
        .iter()
        .filter(|chapter| {
            marked.is_some_and(|ids| ids.contains(&chapter.id))
                || library
                    .remote_progress(server, chapter.id)
                    .is_some_and(|progress| {
                        progress.last_page.saturating_add(1) >= progress.total_pages.max(1)
                    })
        })
        .map(chapter_key)
        .collect()
}

fn chapter_display_name(chapter: &Chapter) -> String {
    let name = plain_text(&chapter.name, 140);
    if name.trim().is_empty() {
        if let Some(number) = chapter.chapter_number {
            format!("Capítulo {}", format_number(number))
        } else {
            format!("Capítulo {}", chapter.source_order)
        }
    } else {
        name
    }
}

fn format_number(number: f32) -> String {
    if (number - number.round()).abs() < 0.001 {
        format!("{}", number.round() as i64)
    } else {
        format!("{number:.1}")
    }
}

fn chapter_infos(chapters: &[Chapter]) -> Vec<RemoteChapterInfo> {
    chapters
        .iter()
        .map(|chapter| RemoteChapterInfo {
            id: chapter.id,
            name: chapter_display_name(chapter),
            number: chapter.chapter_number,
        })
        .collect()
}

fn build_chapter_request(
    server_url: &str,
    manga: &MangaSummary,
    chapters: &[Chapter],
    chapter: &Chapter,
    group: Option<&str>,
) -> RemoteChapterOpen {
    let ordered = ordered_chapters(chapters, group, Some(chapter.id));
    let mut infos = chapter_infos(&ordered);
    let chapter_name = chapter_display_name(chapter);
    if !infos.iter().any(|info| info.id == chapter.id) {
        infos.push(RemoteChapterInfo {
            id: chapter.id,
            name: chapter_name.clone(),
            number: chapter.chapter_number,
        });
    }
    RemoteChapterOpen {
        server: server_url.to_owned(),
        manga_id: manga.id,
        manga_title: manga.title.clone(),
        chapters: infos,
        start_chapter_id: chapter.id,
        start_chapter_name: chapter_name,
        pages: Vec::new(),
    }
}

fn progress_chapter_available(ordered: &[Chapter], progress: &Option<RemoteProgress>) -> bool {
    progress.as_ref().is_some_and(|progress| {
        ordered
            .iter()
            .any(|chapter| chapter.id == progress.chapter_id)
    })
}

fn status_label(status: &str, lang: Language) -> String {
    match status.trim().to_ascii_uppercase().as_str() {
        "ONGOING" => lang.pick("En curso", "Ongoing").to_owned(),
        "COMPLETED" | "PUBLISHING_FINISHED" => lang.pick("Finalizado", "Completed").to_owned(),
        "LICENSED" => lang.pick("Licenciado", "Licensed").to_owned(),
        "CANCELLED" => lang.pick("Cancelado", "Cancelled").to_owned(),
        "ON_HIATUS" => lang.pick("En pausa", "On hiatus").to_owned(),
        _ => lang.pick("Estado desconocido", "Unknown status").to_owned(),
    }
}

fn split_progress_title(title: &str) -> (String, String) {
    if let Some((manga, chapter)) = title.split_once(" — ") {
        (manga.trim().to_owned(), chapter.trim().to_owned())
    } else {
        (title.trim().to_owned(), String::new())
    }
}

fn toggle_bookmark(library: &mut LibraryData, server_url: &str, manga: &MangaSummary) -> bool {
    if library.is_bookmarked(server_url, manga.id) {
        library.remove_bookmark(server_url, manga.id)
    } else {
        library.set_bookmark(RemoteBookmark {
            server: server_url.to_owned(),
            manga_id: manga.id,
            source_id: manga.source_id,
            title: manga.title.clone(),
            thumbnail_url: manga.thumbnail_url.clone(),
            author: manga.author.clone(),
            description: manga.description.clone(),
            genre: manga.genre.clone(),
            status: manga.status.clone(),
            updated_at: chrono::Utc::now(),
            seen: None,
        })
    }
}

pub(super) fn grid_metrics(available: f32) -> (usize, f32) {
    let available = available.max(220.0);
    let columns =
        (((available + GRID_GAP) / (GRID_TARGET_WIDTH + GRID_GAP)).floor() as usize).max(2);
    let cell_width =
        ((available - GRID_GAP * (columns.saturating_sub(1) as f32)) / columns as f32).max(96.0);
    (columns, cell_width)
}

#[allow(clippy::too_many_arguments)]
fn render_results_grid(
    ui: &mut Ui,
    covers: &mut RemoteImageCache,
    results: &[MangaSummary],
    server_url: &str,
    sources: &[Source],
    library: &LibraryData,
    palette: &Palette,
    lang: Language,
    quick_loading: Option<i64>,
    loading_more: bool,
) -> Option<ResultAction> {
    let mut action: Option<ResultAction> = None;
    let (columns, cell_width) = grid_metrics(ui.available_width());
    let cover_width = (cell_width - 14.0).max(80.0);
    let cover_size = cover_size(cover_width);
    let card_height = cover_size.y + 66.0;
    // Lo que falta llegar se dibuja como huecos al final de la grilla.
    let cells = if loading_more {
        (results.len().div_ceil(columns) + 1) * columns
    } else {
        results.len()
    };
    let row_count = cells.div_ceil(columns);

    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = GRID_GAP;
        ScrollArea::vertical()
            .id_salt("koma_explore_grid")
            .auto_shrink([false, false])
            .show_rows(ui, card_height, row_count, |ui, range| {
                let visible_end = range.end;
                for row in range {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = GRID_GAP;
                        for column in 0..columns {
                            let index = row * columns + column;
                            let Some(manga) = results.get(index) else {
                                if index < cells {
                                    skeleton_card(ui, palette, cell_width);
                                    continue;
                                }
                                break;
                            };
                            let bookmarked = library.is_bookmarked(server_url, manga.id);
                            let has_progress = library
                                .latest_progress_for_manga(server_url, manga.id)
                                .is_some();
                            ui.allocate_ui_with_layout(
                                egui::vec2(cell_width, card_height),
                                Layout::top_down(Align::LEFT),
                                |ui| {
                                    ui.set_width(cell_width);
                                    ui.spacing_mut().item_spacing.y = 0.0;
                                    let card_rect = egui::Rect::from_min_size(
                                        ui.cursor().min,
                                        egui::vec2(cell_width, card_height),
                                    );
                                    let card_response = ui.interact(
                                        card_rect,
                                        ui.make_persistent_id((
                                            "explore_grid_card",
                                            server_url,
                                            manga.id,
                                        )),
                                        Sense::click(),
                                    );
                                    let hovered = ui.rect_contains_pointer(card_rect);
                                    let t = ui.ctx().animate_bool_with_time(
                                        card_response.id.with("hover_t"),
                                        hovered,
                                        MOTION,
                                    );
                                    paint_shadow(ui.painter(), card_rect, palette, t);
                                    let quick_busy = quick_loading == Some(manga.id);

                                    let mut overlay_bookmark = false;
                                    let mut overlay_read = false;
                                    let mut title_clicked = false;
                                    let mut cover_clicked = false;

                                    let overlay_height = 64.0;
                                    // 6 de margen + 1 del borde de la tarjeta: calza justo sobre la portada.
                                    let overlay_rect = egui::Rect::from_min_max(
                                        egui::pos2(
                                            card_rect.left() + 7.0,
                                            card_rect.top() + 7.0 + cover_size.y - overlay_height,
                                        ),
                                        egui::pos2(
                                            card_rect.left() + 7.0 + cover_width,
                                            card_rect.top() + 7.0 + cover_size.y,
                                        ),
                                    );
                                    let pointer_over_overlay = hovered
                                        && ui
                                            .ctx()
                                            .pointer_interact_pos()
                                            .is_some_and(|pos| overlay_rect.contains(pos));

                                    egui::Frame::new()
                                        .fill(lerp_color(palette.card_bg, palette.card_hover, t))
                                        .stroke(Stroke::new(
                                            1.0,
                                            lerp_color(palette.border, palette.accent, t * 0.55),
                                        ))
                                        .corner_radius(RADIUS_CARD)
                                        .inner_margin(Margin::same(6))
                                        .show(ui, |ui| {
                                            ui.set_width(cover_width);
                                            ui.set_height(card_height - 14.0);
                                            ui.spacing_mut().item_spacing.y = 0.0;

                                            let (cover_rect, cover_response) = remote_cover(
                                                ui,
                                                covers,
                                                server_url,
                                                manga.thumbnail_url.as_deref(),
                                                cover_size,
                                                260,
                                                palette,
                                                lang,
                                                &manga.title,
                                                Sense::click(),
                                            );
                                            let cover_response = cover_response
                                                .on_hover_cursor(egui::CursorIcon::PointingHand);
                                            cover_clicked = cover_response.clicked();

                                            if hovered {
                                                // Overlay pintado e interactuado sin `Ui::put`:
                                                // así no se asigna ni avanza el cursor del layout
                                                // (causa del recuadro/salto gigante al marcar).
                                                let painter = ui.painter_at(cover_rect);
                                                let bg = palette.glass_solid.gamma_multiply(t);
                                                painter.rect_filled(
                                                    overlay_rect,
                                                    egui::CornerRadius {
                                                        nw: 0,
                                                        ne: 0,
                                                        sw: RADIUS_COVER,
                                                        se: RADIUS_COVER,
                                                    },
                                                    bg,
                                                );
                                                let inner =
                                                    overlay_rect.shrink2(egui::vec2(5.0, 4.0));
                                                let gap = 4.0;
                                                let button_height = (inner.height() - gap) / 2.0;
                                                let bookmark_rect = egui::Rect::from_min_size(
                                                    inner.min,
                                                    egui::vec2(inner.width(), button_height),
                                                );
                                                let read_rect = egui::Rect::from_min_size(
                                                    egui::pos2(
                                                        inner.left(),
                                                        bookmark_rect.bottom() + gap,
                                                    ),
                                                    egui::vec2(inner.width(), button_height),
                                                );
                                                let bookmark_tooltip = if bookmarked {
                                                    lang.pick("Dejar de seguir", "Unfollow")
                                                } else {
                                                    lang.pick("Seguir", "Follow")
                                                };
                                                let bookmark_label = if bookmarked {
                                                    lang.pick("Siguiendo", "Following")
                                                } else {
                                                    lang.pick("Seguir", "Follow")
                                                };
                                                let bookmark_response = ui
                                                    .interact(
                                                        bookmark_rect,
                                                        ui.make_persistent_id((
                                                            "explore_cover_bookmark",
                                                            server_url,
                                                            manga.id,
                                                        )),
                                                        Sense::click(),
                                                    )
                                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                                    .on_hover_text(bookmark_tooltip);
                                                paint_overlay_button(
                                                    &painter,
                                                    bookmark_rect,
                                                    bookmark_label,
                                                    palette.elevated,
                                                    if bookmarked {
                                                        palette.accent
                                                    } else {
                                                        palette.text
                                                    },
                                                    bookmark_response.hovered(),
                                                    t,
                                                );
                                                if bookmark_response.clicked() {
                                                    overlay_bookmark = true;
                                                }

                                                let read_label = if quick_busy {
                                                    lang.pick("Cargando…", "Loading…")
                                                } else if has_progress {
                                                    lang.pick("Continuar", "Continue")
                                                } else {
                                                    lang.pick("Leer", "Read")
                                                };
                                                let read_response = ui.interact(
                                                    read_rect,
                                                    ui.make_persistent_id((
                                                        "explore_cover_read",
                                                        server_url,
                                                        manga.id,
                                                    )),
                                                    Sense::click(),
                                                );
                                                let read_response = if quick_busy {
                                                    read_response
                                                } else {
                                                    read_response.on_hover_cursor(
                                                        egui::CursorIcon::PointingHand,
                                                    )
                                                };
                                                paint_overlay_button(
                                                    &painter,
                                                    read_rect,
                                                    read_label,
                                                    palette.accent,
                                                    palette.on_accent,
                                                    read_response.hovered(),
                                                    t,
                                                );
                                                if read_response.clicked() && !quick_busy {
                                                    overlay_read = true;
                                                }
                                            }

                                            ui.add_space(8.0);
                                            let title_response = ui.add(
                                                egui::Label::new(
                                                    RichText::new(&manga.title)
                                                        .font(bold_font(13.0))
                                                        .color(palette.text),
                                                )
                                                .truncate(),
                                            );
                                            if title_response
                                                .interact(Sense::click())
                                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                                .clicked()
                                            {
                                                title_clicked = true;
                                            }
                                            title_response.on_hover_text(&manga.title);
                                            ui.add_space(2.0);
                                            let source_name = manga
                                                .source_id
                                                .and_then(|id| {
                                                    sources.iter().find(|source| source.id == id)
                                                })
                                                .map(source_label)
                                                .unwrap_or_default();
                                            let meta = if source_name.is_empty() {
                                                clean_optional(&manga.author).unwrap_or_default()
                                            } else {
                                                source_name
                                            };
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(meta)
                                                        .size(11.5)
                                                        .color(palette.muted),
                                                )
                                                .truncate(),
                                            );
                                        });

                                    let clicked_cover = (cover_clicked || card_response.clicked())
                                        && !pointer_over_overlay
                                        && !overlay_bookmark
                                        && !overlay_read;

                                    if overlay_bookmark {
                                        action = Some(ResultAction::ToggleBookmark(manga.clone()));
                                    } else if overlay_read {
                                        action = Some(ResultAction::QuickRead(manga.clone()));
                                    } else if clicked_cover || title_clicked {
                                        action = Some(ResultAction::Open(manga.clone()));
                                    }
                                },
                            );
                        }
                    });
                }
                // Prefetch de la fila siguiente con prioridad baja; si el usuario
                // se desplaza hasta ella, la petición visible la promueve.
                if visible_end < row_count {
                    const PREFETCH_ROWS: usize = 2;
                    for row in visible_end..(visible_end + PREFETCH_ROWS).min(row_count) {
                        for column in 0..columns {
                            if let Some(manga) = results.get(row * columns + column) {
                                prefetch_cover_if_any(
                                    covers,
                                    server_url,
                                    manga.thumbnail_url.as_deref(),
                                    260,
                                );
                            }
                        }
                    }
                }
            });
    });
    action
}

fn paint_overlay_button(
    painter: &egui::Painter,
    rect: egui::Rect,
    label: &str,
    fill: Color32,
    text_color: Color32,
    hovered: bool,
    opacity: f32,
) {
    let fill = if hovered {
        fill.gamma_multiply(1.14)
    } else {
        fill
    }
    .gamma_multiply(opacity);
    let text_color = text_color.gamma_multiply(opacity);
    painter.rect_filled(rect, RADIUS_CONTROL, fill);
    let max_width = (rect.width() - 10.0).max(1.0);
    let mut size = 12.0_f32;
    loop {
        let galley = painter.layout_no_wrap(
            label.to_owned(),
            egui::FontId::proportional(size),
            text_color,
        );
        if galley.size().x <= max_width || size <= 8.0 {
            let pos = rect.center() - galley.size() * 0.5;
            painter.galley(pos, galley, text_color);
            break;
        }
        size = (size - 0.5).max(8.0);
    }
}

pub(super) fn prefetch_cover_if_any(
    covers: &mut RemoteImageCache,
    server_url: &str,
    raw_url: Option<&str>,
    max_edge: u32,
) {
    let Some(raw_url) = raw_url.map(str::trim).filter(|value| !value.is_empty()) else {
        return;
    };
    let Some(url) = resolve_image_url(server_url, raw_url) else {
        return;
    };
    let key = remote_cover_key(&url, max_edge);
    covers.prefetch_cover(&key, &url, max_edge);
}

#[allow(clippy::too_many_arguments)]
fn render_results_list(
    ui: &mut Ui,
    covers: &mut RemoteImageCache,
    results: &[MangaSummary],
    server_url: &str,
    sources: &[Source],
    library: &LibraryData,
    palette: &Palette,
    lang: Language,
    quick_loading: Option<i64>,
) -> Option<ResultAction> {
    let mut action: Option<ResultAction> = None;
    let row_inner_height = LIST_ROW_HEIGHT;
    ScrollArea::vertical()
        .id_salt("koma_explore_list")
        .auto_shrink([false, false])
        .show_rows(ui, LIST_ROW_HEIGHT, results.len(), |ui, range| {
            let visible_end = range.end;
            for index in range {
                let manga = &results[index];
                let row_width = ui.available_width();
                let row_rect = egui::Rect::from_min_size(
                    ui.cursor().min,
                    egui::vec2(row_width, row_inner_height),
                );
                // El padre se registra antes que los hijos: los botones internos
                // tienen prioridad de clic.
                let row_response = ui.interact(
                    row_rect,
                    ui.make_persistent_id(("explore_list_row", manga.id)),
                    Sense::click(),
                );
                let t = ui.ctx().animate_bool_with_time(
                    row_response.id.with("hover_t"),
                    row_response.hovered(),
                    MOTION,
                );
                paint_shadow(ui.painter(), row_rect, palette, t);
                let bookmarked = library.is_bookmarked(server_url, manga.id);
                let has_progress = library
                    .latest_progress_for_manga(server_url, manga.id)
                    .is_some();
                let quick_busy = quick_loading == Some(manga.id);

                let mut toggle_bookmark = false;
                let mut quick_read = false;
                let mut open_detail = false;

                ui.allocate_ui_with_layout(
                    egui::vec2(row_width, row_inner_height),
                    Layout::top_down(Align::LEFT),
                    |ui| {
                        egui::Frame::new()
                            .fill(lerp_color(palette.card_bg, palette.card_hover, t))
                            .stroke(Stroke::new(
                                1.0,
                                lerp_color(palette.border, palette.accent, t * 0.4),
                            ))
                            .corner_radius(RADIUS_CARD)
                            .inner_margin(Margin::same(8))
                            .show(ui, |ui| {
                                ui.set_width(row_width - 18.0);
                                ui.set_height(LIST_COVER_SIZE.y);
                                ui.spacing_mut().item_spacing = egui::vec2(12.0, 0.0);
                                ui.horizontal_top(|ui| {
                                    let (_, cover_response) = remote_cover(
                                        ui,
                                        covers,
                                        server_url,
                                        manga.thumbnail_url.as_deref(),
                                        LIST_COVER_SIZE,
                                        180,
                                        palette,
                                        lang,
                                        &manga.title,
                                        Sense::click(),
                                    );
                                    if cover_response
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .clicked()
                                    {
                                        open_detail = true;
                                    }

                                    let remaining = ui.available_width().max(120.0);
                                    let actions_width = (remaining * 0.25).clamp(132.0, 176.0);
                                    let info_width = (remaining - actions_width - 12.0).max(60.0);

                                    ui.allocate_ui_with_layout(
                                        egui::vec2(info_width, LIST_COVER_SIZE.y),
                                        Layout::top_down(Align::LEFT),
                                        |ui| {
                                            ui.set_width(info_width);
                                            ui.set_height(LIST_COVER_SIZE.y);
                                            ui.spacing_mut().item_spacing.y = 3.0;
                                            let title_response = ui.add(
                                                egui::Label::new(
                                                    RichText::new(&manga.title)
                                                        .font(bold_font(13.5))
                                                        .color(palette.text),
                                                )
                                                .truncate(),
                                            );
                                            title_response.on_hover_text(&manga.title);
                                            let mut meta = Vec::new();
                                            if let Some(author) = clean_optional(&manga.author) {
                                                meta.push(author);
                                            }
                                            if let Some(source) = manga.source_id.and_then(|id| {
                                                sources.iter().find(|source| source.id == id)
                                            }) {
                                                meta.push(source_label(source));
                                            }
                                            if !meta.is_empty() {
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(meta.join(" · "))
                                                            .size(11.5)
                                                            .color(palette.muted),
                                                    )
                                                    .truncate(),
                                                );
                                            }
                                            if let Some(description) = manga.description.as_deref()
                                            {
                                                let summary = plain_text(description, 170);
                                                if !summary.is_empty() {
                                                    ui.add(
                                                        egui::Label::new(
                                                            RichText::new(summary)
                                                                .size(11.5)
                                                                .color(palette.muted),
                                                        )
                                                        .truncate(),
                                                    );
                                                }
                                            }
                                        },
                                    );

                                    ui.allocate_ui_with_layout(
                                        egui::vec2(actions_width, LIST_COVER_SIZE.y),
                                        Layout::top_down(Align::Min),
                                        |ui| {
                                            ui.set_width(actions_width);
                                            ui.set_height(LIST_COVER_SIZE.y);
                                            ui.spacing_mut().item_spacing.y = 6.0;
                                            let read_label = if quick_busy {
                                                lang.pick("Cargando…", "Loading…")
                                            } else if has_progress {
                                                lang.pick("Continuar", "Continue")
                                            } else {
                                                lang.pick("Leer", "Read")
                                            };
                                            if ui
                                                .add_enabled_ui(!quick_busy, |ui| {
                                                    ui.add_sized(
                                                        [actions_width, 28.0],
                                                        compact_button(read_label, palette),
                                                    )
                                                })
                                                .inner
                                                .clicked()
                                            {
                                                quick_read = true;
                                            }
                                            let bookmark_label = if bookmarked {
                                                lang.pick("Siguiendo", "Following")
                                            } else {
                                                lang.pick("Seguir", "Follow")
                                            };
                                            if ui
                                                .add_sized(
                                                    [actions_width, 28.0],
                                                    compact_button(bookmark_label, palette)
                                                        .selected(bookmarked),
                                                )
                                                .clicked()
                                            {
                                                toggle_bookmark = true;
                                            }
                                        },
                                    );
                                });
                            });
                    },
                );

                if toggle_bookmark {
                    action = Some(ResultAction::ToggleBookmark(manga.clone()));
                } else if quick_read {
                    action = Some(ResultAction::QuickRead(manga.clone()));
                } else if open_detail || row_response.clicked() {
                    action = Some(ResultAction::Open(manga.clone()));
                }
            }
            // Prefetch de los siguientes elementos visibles de la lista.
            let prefetch_end = (visible_end + 3).min(results.len());
            for manga in &results[visible_end.min(prefetch_end)..prefetch_end] {
                prefetch_cover_if_any(covers, server_url, manga.thumbnail_url.as_deref(), 180);
            }
        });
    action
}

fn skeleton_grid(ui: &mut Ui, palette: &Palette, lang: Language) {
    let (columns, cell_width) = grid_metrics(ui.available_width());
    ui.label(
        RichText::new(lang.pick("Cargando catálogo…", "Loading catalog…")).color(palette.muted),
    );
    ui.add_space(8.0);
    for _ in 0..2 {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = GRID_GAP;
            for _ in 0..columns {
                skeleton_card(ui, palette, cell_width);
            }
        });
        ui.add_space(GRID_GAP);
    }
}

/// El hueco de una tarjeta que todavía no llegó, con su misma forma.
fn skeleton_card(ui: &mut Ui, palette: &Palette, cell_width: f32) {
    let cover_width = (cell_width - 14.0).max(80.0);
    let cover_size = cover_size(cover_width);
    let card_height = cover_size.y + 66.0;
    egui::Frame::new()
        .fill(palette.card_bg)
        .stroke(Stroke::new(1.0, palette.border))
        .corner_radius(RADIUS_CARD)
        .inner_margin(Margin::same(6))
        .show(ui, |ui| {
            ui.set_width(cell_width - 14.0);
            ui.set_height(card_height - 14.0);
            ui.spacing_mut().item_spacing.y = 0.0;
            let (rect, _) = ui.allocate_exact_size(cover_size, Sense::hover());
            ui.painter()
                .rect_filled(rect, RADIUS_COVER, palette.chip_bg);
            ui.add_space(10.0);
            for (share, height) in [(0.85, 11.0), (0.55, 9.0)] {
                let size = egui::vec2(cover_width * share, height);
                let (line, _) = ui.allocate_exact_size(size, Sense::hover());
                ui.painter().rect_filled(line, 4.0, palette.chip_bg);
                ui.add_space(6.0);
            }
        });
}

fn skeleton_list(ui: &mut Ui, palette: &Palette, lang: Language) {
    ui.label(
        RichText::new(lang.pick("Cargando catálogo…", "Loading catalog…")).color(palette.muted),
    );
    ui.add_space(8.0);
    for _ in 0..4 {
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), LIST_ROW_HEIGHT),
            Sense::hover(),
        );
        ui.painter().rect_filled(rect, RADIUS_CARD, palette.card_bg);
        ui.painter().rect_stroke(
            rect,
            RADIUS_CARD,
            Stroke::new(1.0, palette.border),
            egui::StrokeKind::Inside,
        );
        let cover_rect = egui::Rect::from_min_size(
            egui::pos2(rect.left() + 8.0, rect.top() + 8.0),
            LIST_COVER_SIZE,
        );
        ui.painter()
            .rect_filled(cover_rect, RADIUS_COVER, palette.chip_bg);
        ui.add_space(8.0);
    }
}

fn skeleton_chapters(ui: &mut Ui, palette: &Palette, lang: Language) {
    ui.label(
        RichText::new(lang.pick("Cargando capítulos…", "Loading chapters…")).color(palette.muted),
    );
    ui.add_space(6.0);
    for _ in 0..5 {
        let (rect, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 48.0), Sense::hover());
        ui.painter().rect_filled(rect, RADIUS_CARD, palette.chip_bg);
        ui.add_space(6.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(id: i64, lang: &str, warning: &str) -> Source {
        Source {
            id,
            name: format!("Source {id}"),
            display_name: String::new(),
            lang: lang.into(),
            icon_url: String::new(),
            supports_latest: true,
            content_warning: warning.into(),
        }
    }

    fn manga(id: i64, source_id: Option<i64>) -> MangaSummary {
        MangaSummary {
            id,
            title: format!("Manga {id}"),
            thumbnail_url: None,
            author: None,
            artist: None,
            description: None,
            genre: Vec::new(),
            status: "ONGOING".into(),
            source_id,
        }
    }

    #[test]
    fn resume_from_library_is_visible_cancellable_and_marked_on_arrival() {
        let mut state = ExploreView::new();
        let mut toasts = Toasts::default();
        state.request_resume_chapter("s".into(), 5, 1, "Serie — Cap 5".into());
        assert_eq!(state.resuming_title(), Some("Serie — Cap 5"));
        state.cancel_resume();
        assert_eq!(state.resuming_title(), None);
        assert!(state.pending_resume.is_none());

        let arrive = |state: &mut ExploreView, toasts: &mut Toasts, epoch| {
            let request = build_chapter_request(
                "s",
                &manga(1, None),
                &[chapter(5, 1, None)],
                &chapter(5, 1, None),
                None,
            );
            let event = ExploreEvent::ChapterPages {
                epoch,
                request,
                result: Ok(vec!["p".into()]),
            };
            state.events_tx.send(event).unwrap();
            state.poll_events(&[], Language::Es, toasts);
        };

        // Cancelada: la respuesta tardía no abre nada.
        state.resume_in_flight = Some((state.chapter_epoch, "x".into()));
        let stale = state.chapter_epoch;
        state.cancel_resume();
        arrive(&mut state, &mut toasts, stale);
        assert!(state.pending_open.is_none());

        state.resume_in_flight = Some((state.chapter_epoch, "x".into()));
        let epoch = state.chapter_epoch;
        arrive(&mut state, &mut toasts, epoch);
        assert!(state.pending_open.is_some() && state.pending_open_from_library);
    }

    fn chapter(id: i64, source_order: i32, number: Option<f32>) -> Chapter {
        Chapter {
            id,
            name: format!("Chapter {id}"),
            chapter_number: number,
            scanlator: None,
            page_count: 0,
            source_order,
            is_downloaded: false,
            upload_date: None,
        }
    }

    #[test]
    fn pagination_keeps_every_result_and_stops_when_sources_run_out() {
        // Acepta conexiones pero nunca responde: solo cuentan los eventos falsos.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let server = format!("http://{}", listener.local_addr().unwrap());
        let ctx = Context::default();
        let mut view = ExploreView::new();
        let mut toasts = Toasts::default();
        let reply = |view: &ExploreView, source_id, first_id: i64, has_next_page, append| {
            let mangas = (first_id..first_id + 20)
                .map(|id| manga(id, Some(source_id)))
                .collect();
            let _ = view.events_tx.send(ExploreEvent::SourceResults {
                epoch: view.results_epoch,
                source_id,
                append,
                result: Ok(SourceMangaPage {
                    mangas,
                    has_next_page,
                }),
            });
        };

        let kind = SourceMangaKind::Popular;
        view.start_search(&ctx, &server, vec![1, 2], kind, None, false, Language::Es);
        reply(&view, 1, 0, true, false);
        reply(&view, 2, 100, false, false);
        view.poll_events(&[], Language::Es, &mut toasts);
        assert_eq!(view.results.len(), 40, "no se descarta ningún resultado");
        assert_eq!(view.results_next, vec![1]);

        view.start_search(&ctx, &server, vec![1], kind, None, true, Language::Es);
        reply(&view, 1, 20, false, true);
        view.poll_events(&[], Language::Es, &mut toasts);
        assert_eq!(view.results.len(), 60);
        assert!(
            view.results_next.is_empty(),
            "sin más páginas no hay «Cargar más»"
        );
        drop(listener);
    }

    #[test]
    fn unknown_publication_dates_are_hidden() {
        assert_eq!(format_date(0, Language::Es), None);
        // Mediodía UTC: el mismo día en cualquier huso de América y Europa.
        let noon = 1_710_244_800_000;
        assert_eq!(format_date(noon, Language::Es).unwrap(), "12/03/2024");
    }

    #[test]
    fn source_pages_start_at_one() {
        let (tx, rx) = mpsc::channel();
        let tx = std::sync::Mutex::new(tx);
        let server = crate::repos::suwayomi::tests::spawn_mock(move |request| {
            let body = request.split("\r\n\r\n").nth(1).unwrap_or_default();
            let body: serde_json::Value = serde_json::from_str(body).unwrap();
            let page = body["variables"]["input"]["page"].as_i64().unwrap();
            tx.lock().unwrap().send(page).unwrap();
            let json = r#"{"data":{"fetchSourceManga":{"mangas":[{"id":1,"title":"A"}],"hasNextPage":true}}}"#;
            (200, json.to_owned())
        });
        let ctx = Context::default();
        let mut view = ExploreView::new();
        let mut toasts = Toasts::default();
        for (append, expected) in [(false, 1), (true, 2), (true, 3)] {
            let kind = SourceMangaKind::Popular;
            view.start_search(&ctx, &server, vec![7], kind, None, append, Language::Es);
            let page = rx.recv_timeout(Duration::from_secs(5)).unwrap();
            assert_eq!(page, expected);
            while view.results_loading {
                std::thread::sleep(Duration::from_millis(5));
                view.poll_events(&[], Language::Es, &mut toasts);
            }
        }
    }

    #[test]
    fn a_new_search_skips_the_queued_requests_of_the_previous_one() {
        let hits = Arc::new(AtomicU64::new(0));
        let counter = Arc::clone(&hits);
        let server = crate::repos::suwayomi::tests::spawn_mock(move |_| {
            counter.fetch_add(1, Ordering::Relaxed);
            std::thread::sleep(Duration::from_millis(150));
            let json = r#"{"data":{"fetchSourceManga":{"mangas":[],"hasNextPage":false}}}"#;
            (200, json.to_owned())
        });
        let ctx = Context::default();
        let mut view = ExploreView::new();
        let mut toasts = Toasts::default();
        let kind = SourceMangaKind::Popular;
        let old = (1..=12).collect();
        view.start_search(&ctx, &server, old, kind, None, false, Language::Es);
        view.start_search(&ctx, &server, vec![99], kind, None, false, Language::Es);
        while view.results_loading {
            std::thread::sleep(Duration::from_millis(5));
            view.poll_events(&[], Language::Es, &mut toasts);
        }
        // Como mucho los 4 que ya estaban en un hilo, más el nuevo.
        assert!(hits.load(Ordering::Relaxed) <= 5);
    }

    #[test]
    fn slow_sources_do_not_hold_back_the_rest_and_failures_are_named() {
        let mut view = ExploreView::new();
        let mut toasts = Toasts::default();
        let sources = [source(1, "es", "SAFE"), source(2, "es", "SAFE")];
        view.results_source_ids = vec![1, 2];
        view.results_pending = 2;
        view.results_loading = true;
        view.results_started = Instant::now() - PARTIAL_AFTER * 2;
        let send = |view: &ExploreView, source_id, result| {
            let event = ExploreEvent::SourceResults {
                epoch: view.results_epoch,
                source_id,
                append: false,
                result,
            };
            view.events_tx.send(event).unwrap();
        };
        let page = SourceMangaPage {
            mangas: vec![manga(5, Some(1))],
            has_next_page: false,
        };
        send(&view, 1, Ok(page));
        view.poll_events(&sources, Language::Es, &mut toasts);
        assert!(view.results_loading);
        assert_eq!(view.results.len(), 1);

        view.results.clear();
        view.results_buckets.clear();
        send(&view, 2, Err("tardó demasiado".into()));
        view.poll_events(&sources, Language::Es, &mut toasts);
        let error = view.results_error.clone().unwrap();
        assert_eq!(
            error,
            format!("{}: tardó demasiado", source_label(&sources[1]))
        );
    }

    #[test]
    fn a_new_search_releases_the_read_button() {
        let ctx = Context::default();
        let mut view = ExploreView::new();
        view.quick_loading = Some(9);
        let server = "http://127.0.0.1:9";
        let kind = SourceMangaKind::Popular;
        view.start_search(&ctx, server, vec![1], kind, None, false, Language::Es);
        assert_eq!(view.quick_loading, None);
    }

    #[test]
    fn regional_languages_count_as_preferred() {
        let sources = vec![source(1, "fr", "SAFE"), source(2, "pt-BR", "SAFE")];
        let settings = AppSettings {
            preferred_languages: vec!["pt".into()],
            ..Default::default()
        };
        assert_eq!(prioritized_sources(&sources, &settings)[0].id, 2);
    }

    #[test]
    fn aggregated_popular_round_robins_sources_and_deduplicates() {
        let mut buckets = HashMap::new();
        buckets.insert(
            1,
            vec![manga(1, Some(1)), manga(2, Some(1)), manga(3, Some(1))],
        );
        buckets.insert(
            2,
            vec![manga(1, Some(2)), manga(5, Some(2)), manga(6, Some(2))],
        );
        let aggregated = aggregate_balanced(&[1, 2], &buckets);
        let ids: Vec<i64> = aggregated.iter().map(|item| item.id).collect();
        assert_eq!(ids, vec![1, 2, 5, 3, 6]);
    }

    #[test]
    fn preferred_sources_filter_adult_and_prioritize_ui_language() {
        let sources = vec![
            source(1, "en", "SAFE"),
            source(2, "es", "SAFE"),
            source(3, "multi", "SAFE"),
            source(4, "en", "NSFW"),
            source(5, "fr", "SAFE"),
        ];
        let mut settings = AppSettings {
            language: Language::En,
            preferred_languages: vec!["es".into()],
            show_adult: false,
            ..Default::default()
        };
        let ordered = prioritized_sources(&sources, &settings);
        let ids: Vec<i64> = ordered.iter().map(|item| item.id).collect();
        assert_eq!(
            ids,
            vec![1, 2, 3, 5],
            "inglés (UI), español (preferido), multi, resto"
        );
        assert!(ordered.iter().all(|item| !item.is_adult()));

        settings.show_adult = true;
        let ids: Vec<i64> = prioritized_sources(&sources, &settings)
            .iter()
            .map(|item| item.id)
            .collect();
        assert!(ids.contains(&4));
        assert_eq!(ids[0], 1);
        assert_eq!(
            ids[1], 4,
            "el adulto en inglés queda junto al inglés de la UI"
        );
    }

    #[test]
    fn every_opened_or_finished_chapter_uses_exact_progress_and_unread_filter() {
        let mut library = LibraryData::default();
        let server = "http://127.0.0.1:4567";
        library.set_remote_progress(server, 101, 10, "Serie — Capítulo 1", 0, 8);
        library.set_remote_progress(server, 102, 10, "Serie — Capítulo 2", 7, 8);
        let first = library.remote_progress(server, 101).unwrap();
        let second = library.remote_progress(server, 102).unwrap();
        let completed = |progress: &RemoteProgress| {
            progress.last_page.saturating_add(1) >= progress.total_pages.max(1)
        };
        assert!(
            !completed(first),
            "abrir en la página 0 ya entra al historial"
        );
        assert!(completed(second));
        let unread: Vec<i64> = [101, 102]
            .into_iter()
            .filter(|chapter_id| {
                library
                    .remote_progress(server, *chapter_id)
                    .is_none_or(|progress| !completed(progress))
            })
            .collect();
        assert_eq!(unread, vec![101]);
    }

    #[test]
    fn explore_list_rows_stay_compact_with_actions_inside_each_row() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("koma-explore-list-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ctx = Context::default();
        let disk = std::sync::Arc::new(crate::core::cache::DiskCache::new(
            dir.clone(),
            1024 * 1024,
            1024 * 1024,
        ));
        let mut covers = RemoteImageCache::new(16, 1, &ctx, disk);
        let results: Vec<MangaSummary> = (0..3)
            .map(|id| MangaSummary {
                id,
                title: format!("Serie larga de prueba {id}"),
                thumbnail_url: None,
                author: Some("Autor".into()),
                artist: None,
                description: Some(
                    "Una descripción algo extensa para comprobar el truncado.".into(),
                ),
                genre: Vec::new(),
                status: "ONGOING".into(),
                source_id: None,
            })
            .collect();
        let palette = Palette::for_mode(true);
        let library = LibraryData::default();

        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900.0, 700.0),
                )),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let action = render_results_list(
                        ui,
                        &mut covers,
                        &results,
                        "http://127.0.0.1:1",
                        &[],
                        &library,
                        &palette,
                        Language::Es,
                        None,
                    );
                    assert!(action.is_none());
                });
            },
        );
        output.textures_delta.clear();

        let mut card_rects: Vec<egui::Rect> = output
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::epaint::Shape::Rect(rect) if rect.fill == palette.card_bg => Some(rect.rect),
                _ => None,
            })
            .collect();
        assert!(
            card_rects.len() >= results.len(),
            "deben dibujarse las tarjetas de la lista: {:?}",
            card_rects.len()
        );
        card_rects.sort_by(|a, b| a.top().total_cmp(&b.top()));
        for rect in card_rects.iter().take(results.len()) {
            assert!(
                (rect.height() - LIST_ROW_HEIGHT).abs() <= 0.5,
                "cada fila debe medir ~88 px, no una fila gigante: {rect:?}"
            );
        }
        let rows: Vec<egui::Rect> = card_rects.into_iter().take(results.len()).collect();
        for pair in rows.windows(2) {
            let gap = pair[1].top() - pair[0].top();
            let expected = LIST_ROW_HEIGHT + LIST_ROW_GAP;
            assert!(
                (gap - expected).abs() <= 2.0,
                "las filas deben estar apiladas compactas (~{expected} px entre inicios): {gap}"
            );
        }
        drop(covers);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn explore_grid_overlay_click_bookmarks_without_allocating_layout() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "koma-explore-overlay-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let ctx = Context::default();
        let disk = std::sync::Arc::new(crate::core::cache::DiskCache::new(
            dir.clone(),
            1024 * 1024,
            1024 * 1024,
        ));
        let mut covers = RemoteImageCache::new(16, 1, &ctx, disk);
        let results = vec![MangaSummary {
            id: 42,
            title: "Serie de prueba".into(),
            thumbnail_url: None,
            author: Some("Autor".into()),
            artist: None,
            description: None,
            genre: Vec::new(),
            status: "ONGOING".into(),
            source_id: None,
        }];
        let palette = Palette::for_mode(true);
        let library = LibraryData::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 700.0));

        let run = |events: Vec<egui::Event>, covers: &mut RemoteImageCache| {
            let mut action = None;
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        action = render_results_grid(
                            ui,
                            covers,
                            &results,
                            "http://127.0.0.1:1",
                            &[],
                            &library,
                            &palette,
                            Language::Es,
                            None,
                            false,
                        );
                    });
                },
            );
            output.textures_delta.clear();
            (action, output)
        };

        let (action, output) = run(Vec::new(), &mut covers);
        assert!(action.is_none());
        let cover = output
            .shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::epaint::Shape::Rect(rect)
                    if rect.fill == palette.chip_bg && rect.rect.height() > 120.0 =>
                {
                    Some(rect.rect)
                }
                _ => None,
            })
            .expect("debe dibujarse la portada de reemplazo");

        // Botón «Para leer» del overlay: mitad superior de los 64 px inferiores.
        let overlay =
            egui::Rect::from_min_max(egui::pos2(cover.left(), cover.bottom() - 64.0), cover.max);
        let inner = overlay.shrink2(egui::vec2(5.0, 4.0));
        let bookmark_center = egui::pos2(inner.center().x, inner.top() + 13.0);

        // Primero el puntero entra en la portada: el overlay aparece y sus
        // botones quedan registrados para el hit-test del siguiente frame.
        let (action, _) = run(
            vec![egui::Event::PointerMoved(bookmark_center)],
            &mut covers,
        );
        assert!(action.is_none());

        let press = vec![
            egui::Event::PointerMoved(bookmark_center),
            egui::Event::PointerButton {
                pos: bookmark_center,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ];
        let (action, _) = run(press, &mut covers);
        assert!(action.is_none(), "el clic todavía está presionado");

        let release = vec![
            egui::Event::PointerMoved(bookmark_center),
            egui::Event::PointerButton {
                pos: bookmark_center,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ];
        let (action, output) = run(release, &mut covers);
        match action {
            Some(ResultAction::ToggleBookmark(manga)) => assert_eq!(manga.id, 42),
            _ => panic!("el botón «Para leer» del overlay debe activar el bookmark"),
        }

        // La portada sigue exactamente en el mismo rectángulo: el overlay no
        // agranda ni desplaza la tarjeta.
        let cover_after = output
            .shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::epaint::Shape::Rect(rect)
                    if rect.fill == palette.chip_bg && rect.rect.height() > 120.0 =>
                {
                    Some(rect.rect)
                }
                _ => None,
            })
            .expect("la portada debe seguir dibujándose");
        assert!(
            (cover_after.top() - cover.top()).abs() < 0.5
                && (cover_after.width() - cover.width()).abs() < 0.5
                && (cover_after.height() - cover.height()).abs() < 0.5,
            "el overlay no debe alterar el layout: antes {cover:?}, después {cover_after:?}"
        );

        drop(covers);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn load_more_button_stays_inside_the_window() {
        let dir = std::env::temp_dir().join(format!("koma-load-more-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ctx = Context::default();
        let disk = std::sync::Arc::new(crate::core::cache::DiskCache::new(
            dir.clone(),
            1024 * 1024,
            1024 * 1024,
        ));
        let mut covers = RemoteImageCache::new(16, 1, &ctx, disk);
        let mut state = ExploreView::new();
        state.results = (0..40).map(|id| manga(id, None)).collect();
        state.results_next = vec![1];
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 700.0));

        for explore_grid in [true, false] {
            let mut settings = AppSettings {
                explore_grid,
                ..Default::default()
            };
            let input = egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    state.show_results_area(
                        ui,
                        &ctx,
                        "http://127.0.0.1:1",
                        &[],
                        &mut LibraryData::default(),
                        &mut settings,
                        &mut covers,
                        &Palette::for_mode(true),
                        Language::Es,
                        &mut Toasts::default(),
                        &mut ExploreOutcome::default(),
                    );
                });
            });
            output.textures_delta.clear();
            let visible = output.shapes.iter().any(|clipped| match &clipped.shape {
                egui::Shape::Text(text) => {
                    text.galley.text() == "Cargar más"
                        && screen.contains_rect(text.visual_bounding_rect())
                }
                _ => false,
            });
            assert!(visible, "explore_grid = {explore_grid}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}
