//! Aplicación principal: navegación, Biblioteca (locales, marcadores e
//! historial), Ajustes, asistente inicial y coordinación del lector.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use eframe::egui::{
    self, Align, Color32, Context, Layout, Margin, RichText, ScrollArea, Sense, Stroke, Ui,
};

use crate::core::backup::{Backup, read_backup, write_backup};
use crate::core::cache::DiskCache;
use crate::core::history::History;
use crate::core::library::{
    ScanOutcome, is_book_path, is_cbz_path, is_pdf_path, merge_scan, normalize_loaded_library,
    scan_archive, scan_root, series_siblings, sync_root,
};
use crate::core::models::{
    ItemType, LibraryData, LibraryItem, RemoteBookmark, RemoteProgress, local_key, remote_key,
};
use crate::core::settings::{
    AccentColor, AppSettings, DEFAULT_READER_ZOOM, Language, LibrarySort, PageFilter,
    ThemePreference, load_settings, save_settings,
};
use crate::core::shelf::{Comic, Kind, Shelf, categories_of};
use crate::core::storage::path_from_storage;
use crate::core::storage::{AppPaths, load_json, save_json};
use crate::core::sync::{device_id, sync};
use crate::explore::downloads::Downloads;
use crate::explore::updates::UpdateChecker;
use crate::explore::view::{ExplorePlace, ExploreView, RemoteChapterOpen};
use crate::reader::book::BookReader;
use crate::reader::cache::{
    COVER_DISK_CACHE_BYTES, COVER_DISK_ENTRY_BYTES, CoverCache, CoverState, DEFAULT_COVER_CAPACITY,
};
use crate::reader::help::Help;
use crate::reader::keys::{Action, Keys};
use crate::reader::marks;
use crate::reader::options::strength_slider;
use crate::reader::view::{
    LocalOpening, PAGE_DISK_CACHE_BYTES, PAGE_DISK_ENTRY_BYTES, ReaderProgress, ReaderState,
};
use crate::repos::anilist::AniList;
use crate::repos::images::RemoteImageCache;
use crate::repos::settings::RepoSettings;
use crate::repos::store::ReposStore;
use crate::repos::suwayomi::{ConnectionStatus, MangaSummary, SuwayomiController, thumbnail_path};
use crate::repos::view::ExtensionsView;
use crate::ui::Palette;
use crate::ui::text::{bold_font, configure_fonts};
use crate::ui::theme::{MOTION, RADIUS_CARD, apply_theme, lerp_color};
use crate::ui::toast::Toasts;
use crate::ui::widgets::{
    accent_picker, compact_button, cover_painter, cover_size, empty_state, nav_tab,
    paint_bar_edges, paint_cover_fill, paint_cover_placeholder, paint_cover_skeleton, paint_shadow,
    primary_button_sized, progress_bar, quiet_button, remote_cover, reserve_tab_indicator,
    secondary_button, segmented_tab, segmented_track, status_dot,
};
use crate::ui::window::{Icon, drag_area, icon_button, resize_edges, window_buttons};

const SAVE_DEBOUNCE: Duration = Duration::from_millis(600);
/// Espera para reintentar un guardado de la biblioteca que falló.
const SAVE_RETRY: Duration = Duration::from_secs(30);
const GRID_TARGET_WIDTH: f32 = 164.0;
const GRID_GAP: f32 = 14.0;
const CARD_PADDING: f32 = 6.0;
/// Alto reservado para texto, progreso y acción bajo la portada. Fijo para
/// que ninguna tarjeta cambie de tamaño al cargar la imagen o hacer hover.
const CARD_FIXED_EXTRA: f32 = 112.0;
const HISTORY_COVER: egui::Vec2 = egui::vec2(48.0, 72.0);
/// Caché en disco de portadas/iconos: 96 MiB totales, 8 MiB por imagen.
const IMAGE_DISK_CACHE_BYTES: u64 = 96 * 1024 * 1024;
const IMAGE_DISK_ENTRY_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum View {
    Library,
    Explore,
    Extensions,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LibraryTab {
    Library,
    Bookmarks,
    History,
    Downloads,
}

/// Metadatos de la sesión remota activa en el lector.
struct RemoteSession {
    server: String,
    manga_id: i64,
    manga_title: String,
    /// Número de cada capítulo, para anotarlo en AniList al terminarlo.
    numbers: Vec<(i64, f32)>,
}

/// Cambio de categorías pedido desde el menú de una tarjeta.
struct CategoryChange {
    name: String,
    keys: Vec<String>,
    on: bool,
}

/// Estado del menú de categorías, común a todas las tarjetas.
#[derive(Default)]
struct CategoryMenu {
    /// Nombre de la categoría que se está escribiendo.
    draft: String,
    /// En libros locales, aplicar a todos los de la carpeta.
    whole_folder: bool,
    change: Option<CategoryChange>,
}

impl CategoryMenu {
    /// Casillas de las categorías y campo para crear una nueva.
    fn show(
        &mut self,
        ui: &mut Ui,
        library: &LibraryData,
        key: &str,
        keys: impl Fn(bool) -> Vec<String>,
        palette: &Palette,
        lang: Language,
    ) {
        let current = categories_of(library, key);
        for name in library.categories.keys() {
            let mut on = current.contains(name);
            if ui.checkbox(&mut on, name).changed() {
                self.change = Some(CategoryChange {
                    name: name.clone(),
                    keys: keys(self.whole_folder),
                    on,
                });
            }
        }
        ui.horizontal(|ui| {
            let input = ui.add(
                egui::TextEdit::singleline(&mut self.draft)
                    .hint_text(lang.pick("Nueva categoría", "New category"))
                    .desired_width(140.0),
            );
            let enter = input.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let add = ui.add(compact_button(lang.pick("Agregar", "Add"), palette));
            if (enter || add.clicked()) && !self.draft.trim().is_empty() {
                self.change = Some(CategoryChange {
                    name: std::mem::take(&mut self.draft),
                    keys: keys(self.whole_folder),
                    on: true,
                });
            }
        });
    }
}

/// Menú «Opciones» de una tarjeta; no se cierra al marcar casillas.
fn options_menu(button: egui::Button<'_>) -> egui::containers::menu::MenuButton<'_> {
    egui::containers::menu::MenuButton::from_button(button).config(
        egui::containers::menu::MenuConfig::new()
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside),
    )
}

/// Unidad del progreso: un EPUB avanza por capítulos.
fn page_word(item: &LibraryItem, lang: Language) -> &'static str {
    if item.is_epub() {
        lang.pick("Capítulo", "Chapter")
    } else {
        lang.pick("Página", "Page")
    }
}

fn local_mode_key(item: &LibraryItem) -> String {
    format!("local:{}", item.series_key())
}

fn remote_mode_key(remote: &RemoteSession) -> String {
    format!("remote:{}:{}", remote.server, remote.manga_id)
}

enum LibraryRemoteAction {
    OpenDetail(String, MangaSummary),
    Resume(RemoteProgress),
}

enum HistoryRemoval {
    Remote { server: String, manga_id: i64 },
    Local { item_id: String },
}

/// Estado raíz de Koma.
/// Dónde está el usuario, para Atrás y Adelante.
#[derive(Debug, Clone)]
struct Place {
    view: View,
    tab: LibraryTab,
    local_detail: Option<String>,
    reading: Option<Reading>,
    explore: ExplorePlace,
    explore_books: bool,
}

#[derive(Debug, Clone)]
enum Reading {
    Local(String),
    Remote {
        server: String,
        manga_id: i64,
        chapter_id: i64,
        title: String,
    },
}

impl PartialEq for Place {
    fn eq(&self, other: &Self) -> bool {
        // Pasar de capítulo leyendo no es cambiar de lugar.
        match (&self.reading, &other.reading) {
            (Some(Reading::Local(a)), Some(Reading::Local(b))) => a == b,
            (
                Some(Reading::Remote {
                    server, manga_id, ..
                }),
                Some(Reading::Remote {
                    server: other_server,
                    manga_id: other_manga,
                    ..
                }),
            ) => server == other_server && manga_id == other_manga,
            (None, None) => {
                self.view == other.view
                    && match self.view {
                        View::Library => {
                            self.tab == other.tab && self.local_detail == other.local_detail
                        }
                        View::Explore => {
                            self.explore == other.explore
                                && self.explore_books == other.explore_books
                        }
                        View::Extensions | View::Settings => true,
                    }
            }
            _ => false,
        }
    }
}

pub struct KomaApp {
    paths: AppPaths,
    library: LibraryData,
    library_dirty: bool,
    save_due: Option<Instant>,
    cover_cache: CoverCache,
    /// Caché compartida de portadas/iconos remotos (memoria + disco).
    image_cache: RemoteImageCache,
    /// Caché en disco de páginas remotas, compartida entre sesiones del lector.
    page_disk_cache: Arc<DiskCache>,
    view: View,
    library_tab: LibraryTab,
    reader: Option<ReaderState>,
    /// Libro EPUB abierto; excluye a `reader`.
    book: Option<BookReader>,
    reader_remote: Option<RemoteSession>,
    help: Help,
    marks_open: bool,
    /// El capítulo remoto abierto se pidió desde Biblioteca.
    reader_from_library: bool,
    /// Ítem local que se está abriendo en segundo plano.
    opening: Option<LocalOpening>,
    repos_store: ReposStore,
    repo_settings: RepoSettings,
    suwayomi: SuwayomiController,
    extensions_view: ExtensionsView,
    explore_view: ExploreView,
    updates: UpdateChecker,
    downloads: Downloads,
    anilist: AniList,
    /// La búsqueda automática de novedades ya se hizo.
    updates_started: bool,
    settings: AppSettings,
    settings_saved: AppSettings,
    /// El último guardado falló: se reintenta con el próximo cambio o al salir.
    settings_unsaved: bool,
    theme_applied: (ThemePreference, AccentColor),
    dark_mode: bool,
    palette: Palette,
    toasts: Toasts,
    /// Ítem local cuyo detalle se muestra en Biblioteca.
    local_detail: Option<String>,
    wizard_can_cancel: bool,
    confirm_clear_history: bool,
    library_query: String,
    /// Todos, solo cómics o solo libros en la pestaña Biblioteca.
    library_kind: Kind,
    history: History<Place>,
    category_filter: Option<String>,
    category_menu: CategoryMenu,
    confirm_remove_category: bool,
    /// Copia elegida, a la espera de confirmar la restauración.
    pending_restore: Option<Box<Backup>>,
    /// Rutas que llegaron por línea de comandos y todavía no se sumaron.
    pending_import: Vec<PathBuf>,
}

impl KomaApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let ctx = &cc.egui_ctx;
        configure_fonts(ctx);

        let paths = AppPaths::discover();
        let anilist = AniList::new(&paths.data_dir);
        let mut toasts = Toasts::new();

        let mut library = match load_json::<LibraryData>(&paths.library_file) {
            Ok(Some(data)) => data,
            Ok(None) => LibraryData::default(),
            Err(error) => {
                toasts.error(format!("No se pudo cargar library.json: {error}"));
                LibraryData::default()
            }
        };
        normalize_loaded_library(&mut library);

        let (settings, settings_error) = load_settings(&paths.settings_file);
        if let Some(error) = settings_error {
            toasts.error(format!("No se pudo cargar settings.json: {error}"));
        }

        let (repos_store, repos_error) = ReposStore::load_or_default(paths.repos_file.clone());
        if let Some(error) = repos_error {
            toasts.error(format!("No se pudo cargar repos.json: {error}"));
        }

        // Antes de que se pueda abrir nada, para arrancar donde quedó el otro equipo.
        let mut synced = 0;
        if let Some(dir) = &settings.sync_dir {
            match sync(&mut library, Path::new(dir), &device_id(&paths.data_dir)) {
                Ok(changed) => synced = changed,
                Err(error) => toasts.warn(format!("Sincronización: {error}")),
            }
        }

        let dark_mode = apply_theme(ctx, settings.theme, settings.accent);
        let palette = Palette::for_mode(dark_mode).with_accent(settings.accent);

        let suwayomi_config = repos_store.suwayomi_config();
        let repo_settings = RepoSettings::new(&suwayomi_config);
        let mut suwayomi = SuwayomiController::new(suwayomi_config, paths.suwayomi_dir());
        suwayomi.probe_if_enabled(ctx);
        let explore_view = ExploreView::new();
        let extensions_view = ExtensionsView::new();
        let image_disk = Arc::new(DiskCache::new(
            paths.image_cache_dir(),
            IMAGE_DISK_CACHE_BYTES,
            IMAGE_DISK_ENTRY_BYTES,
        ));
        let image_cache = RemoteImageCache::new(320, 8, ctx, image_disk);
        let page_disk_cache = Arc::new(DiskCache::new(
            paths.page_cache_dir(),
            PAGE_DISK_CACHE_BYTES,
            PAGE_DISK_ENTRY_BYTES,
        ));
        let cover_disk = Arc::new(DiskCache::new(
            paths.cover_cache_dir(),
            COVER_DISK_CACHE_BYTES,
            COVER_DISK_ENTRY_BYTES,
        ));
        let cover_cache = CoverCache::with_disk(DEFAULT_COVER_CAPACITY, cover_disk);

        Self {
            paths,
            library,
            library_dirty: synced > 0,
            save_due: (synced > 0).then(Instant::now),
            cover_cache,
            image_cache,
            page_disk_cache,
            view: View::Library,
            library_tab: LibraryTab::Library,
            reader: None,
            reader_remote: None,
            help: Help::default(),
            marks_open: false,
            book: None,
            reader_from_library: false,
            opening: None,
            repos_store,
            repo_settings,
            suwayomi,
            extensions_view,
            explore_view,
            updates: UpdateChecker::new(),
            downloads: Downloads::new(),
            anilist,
            updates_started: false,
            settings_saved: settings.clone(),
            settings_unsaved: false,
            theme_applied: (settings.theme, settings.accent),
            settings,
            dark_mode,
            palette,
            toasts,
            local_detail: None,
            wizard_can_cancel: false,
            confirm_clear_history: false,
            library_query: String::new(),
            library_kind: Kind::All,
            history: History::default(),
            category_filter: None,
            category_menu: CategoryMenu::default(),
            confirm_remove_category: false,
            pending_restore: None,
            // `koma archivo.cbz` o «Abrir con» del administrador de archivos.
            pending_import: std::env::args_os().skip(1).map(PathBuf::from).collect(),
        }
    }

    fn poll_downloads(&mut self, ctx: &Context) {
        if !self.suwayomi.status.is_connected() {
            return;
        }
        for error in self.downloads.tick(ctx, &self.suwayomi.config.url) {
            self.toasts.error(error);
        }
    }

    /// Suma a la biblioteca los libros OPDS que terminaron de bajar y abre el
    /// que se está esperando.
    fn poll_books(&mut self, ctx: &Context) {
        let lang = self.settings.language;
        for result in self.explore_view.books.poll() {
            let done = match result {
                Ok(done) => done,
                Err(error) => {
                    self.toasts.error(format!(
                        "{}: {error}",
                        lang.pick(
                            "No se pudo descargar el libro",
                            "Could not download the book"
                        )
                    ));
                    continue;
                }
            };
            let (id, title) = (done.item.id.clone(), done.item.title.clone());
            let outcome = ScanOutcome {
                items: vec![done.item],
                ..ScanOutcome::default()
            };
            merge_scan(&mut self.library, &outcome);
            sync_root(&mut self.library, &self.paths.books_dir(), &outcome);
            self.library_dirty = true;
            self.sync_folder(ctx, false);

            let waiting = done.on_screen
                && self.view == View::Explore
                && self.settings.explore_books
                && self.settings.onboarding_done
                && self.reader.is_none()
                && self.book.is_none();
            if waiting {
                self.open_reader(ctx, &id);
            } else {
                self.toasts.success(format!(
                    "«{title}» {}",
                    lang.pick("ya está en tu biblioteca.", "is now in your library.")
                ));
            }
        }
    }

    fn poll_updates(&mut self, ctx: &Context) {
        if !self.updates_started && self.suwayomi.status.is_connected() {
            self.updates_started = true;
            self.updates
                .start(ctx, &self.suwayomi.config.url, &self.library);
        }
        let (changed, failed) = self.updates.poll(&mut self.library);
        if changed {
            self.mark_library_dirty(ctx, false);
        }
        if let Some(first) = failed.first() {
            let lang = self.settings.language;
            self.toasts.warn(format!(
                "{} ({}): {first}",
                lang.pick("Sin revisar", "Not checked"),
                failed.len()
            ));
        }
    }

    fn mark_library_dirty(&mut self, ctx: &Context, immediate: bool) {
        self.library_dirty = true;
        if immediate {
            self.save_library(ctx);
        } else {
            self.save_due = Some(Instant::now() + SAVE_DEBOUNCE);
            ctx.request_repaint_after(SAVE_DEBOUNCE);
        }
    }

    fn sync_settings(&mut self, ctx: &Context) {
        let (theme, accent) = (self.settings.theme, self.settings.accent);
        if (theme, accent) != self.theme_applied {
            self.dark_mode = apply_theme(ctx, theme, accent);
            self.palette = Palette::for_mode(self.dark_mode).with_accent(accent);
            self.theme_applied = (theme, accent);
        }
        if self.settings != self.settings_saved {
            self.settings.normalize();
            let saved = save_settings(&self.paths.settings_file, &self.settings);
            self.settings_unsaved = saved.is_err();
            if let Err(error) = saved {
                self.toasts
                    .error(format!("No se pudo guardar settings.json: {error}"));
            }
            self.settings_saved = self.settings.clone();
        }
    }

    fn drain_suwayomi_notice(&mut self) {
        for notice in self.suwayomi.take_notices() {
            if notice.error {
                self.toasts.error(notice.text);
            } else {
                self.toasts.info(notice.text);
            }
        }
    }

    fn show_navigation(&mut self, ui: &mut Ui) {
        let palette = self.palette;
        let lang = self.settings.language;
        let mut navigate: Option<View> = None;
        let mut step = None;
        let panel = egui::Panel::top("koma_nav")
            .frame(
                egui::Frame::new()
                    .fill(palette.bar_bg())
                    .inner_margin(Margin::symmetric(24, 8)),
            )
            .show(ui, |ui| {
                // La fila nace con el alto de las pestañas: el logo queda centrado.
                ui.spacing_mut().interact_size.y = 36.0;
                let full = egui::Rect::from_min_size(
                    ui.max_rect().min - egui::vec2(24.0, 8.0),
                    egui::vec2(ui.max_rect().width() + 48.0, 52.0),
                );
                drag_area(ui, full);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.label(
                        RichText::new("Koma")
                            .font(bold_font(20.0))
                            .color(palette.text),
                    );
                    ui.label(RichText::new("v0.2").size(11.5).color(palette.muted));
                    ui.add_space(16.0);
                    ui.spacing_mut().item_spacing.x = 2.0;
                    let back = lang.pick("Atrás (Alt + ←)", "Back (Alt + ←)");
                    if icon_button(ui, Icon::Back, back, self.history.can_go_back(), &palette)
                        .clicked()
                    {
                        step = Some(false);
                    }
                    let next = lang.pick("Adelante (Alt + →)", "Forward (Alt + →)");
                    let ahead = self.history.can_go_forward();
                    if icon_button(ui, Icon::Forward, next, ahead, &palette).clicked() {
                        step = Some(true);
                    }
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.add_space(8.0);

                    let tabs = [
                        (View::Library, lang.pick("Biblioteca", "Library")),
                        (View::Explore, lang.pick("Explorar", "Explore")),
                        (View::Extensions, lang.pick("Extensiones", "Extensions")),
                        (View::Settings, lang.pick("Ajustes", "Settings")),
                    ];
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        reserve_tab_indicator(ui);
                        for (view, label) in tabs {
                            if nav_tab(ui, label, self.view == view, &palette).clicked() {
                                navigate = Some(view);
                            }
                        }
                    });

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        window_buttons(ui, &palette, lang);
                        if self.suwayomi.config.enabled && !self.suwayomi.status.is_connected() {
                            ui.add_space(12.0);
                            let (label, color) =
                                suwayomi_status(&self.suwayomi.status, lang, &palette);
                            status_dot(ui, color, label, &palette);
                        }
                    });
                });
            });
        paint_bar_edges(ui.painter(), panel.response.rect, &palette);
        if let Some(view) = navigate
            && view != self.view
        {
            self.switch_view(view);
        }
        if let Some(forward) = step {
            self.navigate(&ui.ctx().clone(), forward);
        }
    }

    /// Cambia de pestaña y descarta descargas de portadas de la vista anterior.
    fn switch_view(&mut self, view: View) {
        if self.view != view {
            if self.view == View::Explore {
                self.explore_view.cancel_resume();
            }
            // Tocar otra pestaña cierra el detalle local.
            if view != View::Library {
                self.local_detail = None;
            }
            self.view = view;
            self.opening = None;
            self.image_cache.cancel_pending();
            self.confirm_clear_history = false;
        }
    }

    /// El lugar actual, o nada mientras algo se está abriendo.
    fn place(&self) -> Option<Place> {
        let reading = if let Some(book) = &self.book {
            Some(Reading::Local(book.item_id().to_owned()))
        } else if let Some(reader) = &self.reader {
            Some(match &self.reader_remote {
                Some(remote) => Reading::Remote {
                    server: remote.server.clone(),
                    manga_id: remote.manga_id,
                    chapter_id: reader.current_progress().chapter_id?,
                    title: remote.manga_title.clone(),
                },
                None => Reading::Local(reader.item_id().to_owned()),
            })
        } else {
            None
        };
        let loading =
            self.opening.is_some() || (self.view == View::Explore && self.explore_view.busy());
        if reading.is_none() && loading {
            return None;
        }
        Some(Place {
            view: self.view,
            tab: self.library_tab,
            local_detail: self.local_detail.clone(),
            reading,
            explore: self.explore_view.place(),
            explore_books: self.settings.explore_books,
        })
    }

    fn navigate(&mut self, ctx: &Context, forward: bool) {
        let place = if forward {
            self.history.forward()
        } else {
            self.history.back()
        };
        let Some(place) = place else {
            return;
        };
        if let Some(reader) = self.reader.as_ref() {
            let progress = reader.current_progress();
            if self.apply_reader_progress(&progress) {
                self.mark_library_dirty(ctx, false);
            }
        }
        if self.reader.is_some() || self.book.is_some() {
            self.reader = None;
            self.reader_remote = None;
            self.book = None;
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
            self.sync_folder(ctx, false);
        }
        self.opening = None;
        self.reader_from_library = false;
        self.switch_view(place.view);
        self.library_tab = place.tab;
        self.local_detail = place.local_detail;
        if place.view == View::Explore {
            self.settings.explore_books = place.explore_books;
            self.explore_view.restore(place.explore);
        }
        match place.reading {
            None => {}
            Some(Reading::Local(id)) => self.open_reader(ctx, &id),
            Some(Reading::Remote {
                server,
                manga_id,
                chapter_id,
                title,
            }) => {
                self.switch_view(View::Explore);
                self.settings.explore_books = false;
                self.explore_view
                    .request_resume_chapter(server, chapter_id, manga_id, title);
            }
        }
        ctx.request_repaint();
    }

    /// Alt+flechas y los botones laterales del mouse. Se consumen antes de que
    /// el lector los tome como flechas sueltas.
    fn history_keys(&mut self, ctx: &Context) {
        let (back, forward) = ctx.input_mut(history_request);
        if back || forward {
            self.navigate(ctx, forward && !back);
        }
    }

    fn show_wizard(&mut self, ui: &mut Ui) {
        let palette = self.palette;
        let lang = self.settings.language;
        egui::Panel::top("koma_wizard_bar")
            .frame(
                egui::Frame::new()
                    .fill(palette.panel_bg)
                    .inner_margin(Margin::same(8)),
            )
            .show(ui, |ui| {
                drag_area(
                    ui,
                    ui.available_rect_before_wrap()
                        .with_max_y(ui.max_rect().top() + 30.0),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    window_buttons(ui, &palette, lang);
                });
            });
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(palette.panel_bg))
            .show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(64.0);
                    ui.heading(lang.pick("Configurá Koma", "Set up Koma"));
                    ui.add_space(16.0);

                    egui::Frame::new()
                        .fill(palette.card_bg)
                        .stroke(Stroke::new(1.0, palette.border))
                        .corner_radius(RADIUS_CARD)
                        .inner_margin(Margin::same(24))
                        .shadow(palette.shadows(1.0)[0])
                        .show(ui, |ui| {
                            ui.set_width(432.0);
                            ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;

                            ui.label(
                                RichText::new(lang.pick(
                                    "Idioma de la interfaz",
                                    "Interface language",
                                ))
                                .strong(),
                            );
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                for language in [Language::Es, Language::En] {
                                    if ui
                                        .add(
                                            secondary_button(language.native_name(), &palette)
                                                .min_size(egui::vec2(212.0, 32.0))
                                                .selected(self.settings.language == language),
                                        )
                                        .clicked()
                                    {
                                        self.settings.language = language;
                                    }
                                }
                            });

                            ui.add_space(16.0);
                            ui.label(RichText::new(lang.pick("Tema", "Theme")).strong());
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                for theme in [
                                    ThemePreference::Light,
                                    ThemePreference::Dark,
                                    ThemePreference::System,
                                ] {
                                    if ui
                                        .add(
                                            secondary_button(theme.label(lang), &palette)
                                                .min_size(egui::vec2(138.6, 32.0))
                                                .selected(self.settings.theme == theme),
                                        )
                                        .clicked()
                                    {
                                        self.settings.theme = theme;
                                    }
                                }
                            });
                            ui.label(
                                RichText::new(lang.pick(
                                    "«Sistema» detecta el tema del escritorio; si no puede, usa oscuro.",
                                    "“System” follows your desktop theme and falls back to dark.",
                                ))
                                .small()
                                .color(palette.muted),
                            );

                            ui.add_space(16.0);
                            ui.label(
                                RichText::new(lang.pick("Color de acento", "Accent color"))
                                    .strong(),
                            );
                            ui.add_space(4.0);
                            if let Some(accent) =
                                accent_picker(ui, self.settings.accent, &palette, lang)
                            {
                                self.settings.accent = accent;
                            }

                            ui.add_space(24.0);
                            ui.horizontal(|ui| {
                                if primary_button_sized(
                                    ui,
                                    lang.pick("Empezar", "Get started"),
                                    Some(140.0),
                                    &palette,
                                )
                                .clicked()
                                {
                                    self.settings.onboarding_done = true;
                                    self.wizard_can_cancel = false;
                                }
                                if self.wizard_can_cancel
                                    && ui
                                        .add(secondary_button(
                                            lang.pick("Cancelar", "Cancel"),
                                            &palette,
                                        ))
                                        .clicked()
                                {
                                    self.settings.onboarding_done = true;
                                    self.wizard_can_cancel = false;
                                }
                            });
                            });
                        });
                });
            });
    }

    fn show_settings(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let palette = self.palette;
        let lang = self.settings.language;
        ScrollArea::vertical()
            .id_salt("koma_settings_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.vertical(|ui| {
                    ui.set_max_width(ui.available_width().min(860.0));
                    ui.horizontal(|ui| ui.heading(lang.pick("Ajustes", "Settings")));

                    settings_card(ui, &palette, |ui| {
                        ui.label(
                            RichText::new(lang.pick("Idioma", "Language"))
                                .font(bold_font(14.0))
                                .color(palette.text),
                        );
                        ui.horizontal(|ui| {
                            for language in [Language::Es, Language::En] {
                                if ui
                                    .add(
                                        secondary_button(language.native_name(), &palette)
                                            .selected(self.settings.language == language),
                                    )
                                    .clicked()
                                {
                                    self.settings.language = language;
                                }
                            }
                        });
                    });

                    settings_card(ui, &palette, |ui| {
                        ui.label(
                            RichText::new(lang.pick("Tema", "Theme"))
                                .font(bold_font(14.0))
                                .color(palette.text),
                        );
                        ui.horizontal(|ui| {
                            for theme in [
                                ThemePreference::Light,
                                ThemePreference::Dark,
                                ThemePreference::System,
                            ] {
                                if ui
                                    .add(
                                        secondary_button(theme.label(lang), &palette)
                                            .selected(self.settings.theme == theme),
                                    )
                                    .clicked()
                                {
                                    self.settings.theme = theme;
                                }
                            }
                        });
                    });

                    settings_card(ui, &palette, |ui| {
                        ui.label(
                            RichText::new(lang.pick("Color de acento", "Accent color"))
                                .font(bold_font(14.0))
                                .color(palette.text),
                        );
                        if let Some(accent) =
                            accent_picker(ui, self.settings.accent, &palette, lang)
                        {
                            self.settings.accent = accent;
                        }
                    });

                    settings_card(ui, &palette, |ui| {
                        ui.label(
                            RichText::new(lang.pick("Contenido", "Content"))
                                .font(bold_font(14.0))
                                .color(palette.text),
                        );
                        ui.checkbox(
                            &mut self.settings.show_adult,
                            lang.pick(
                                "Incluir contenido adulto (18+) en Explorar y Extensiones",
                                "Include adult content (18+) in Explore and Extensions",
                            ),
                        );
                    });

                    settings_card(ui, &palette, |ui| {
                        ui.label(
                            RichText::new(lang.pick("Lector", "Reader"))
                                .font(bold_font(14.0))
                                .color(palette.text),
                        );
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(if lang == Language::Es {
                                    format!(
                                        "Zoom guardado: {}%",
                                        (self.settings.reader_page_zoom * 100.0).round() as i32
                                    )
                                } else {
                                    format!(
                                        "Saved zoom: {}%",
                                        (self.settings.reader_page_zoom * 100.0).round() as i32
                                    )
                                })
                                .color(palette.muted),
                            );
                            ui.add_space(4.0);
                            if ui
                                .add(secondary_button(
                                    &format!(
                                        "{} {}%",
                                        lang.pick("Restablecer a", "Reset to"),
                                        (DEFAULT_READER_ZOOM * 100.0).round() as i32
                                    ),
                                    &palette,
                                ))
                                .clicked()
                            {
                                self.settings.reader_page_zoom = DEFAULT_READER_ZOOM;
                            }
                        });
                        egui::Grid::new("reader_steps")
                            .num_columns(2)
                            .show(ui, |ui| {
                                {
                                    let mut percent =
                                        (self.settings.reader_scroll_step * 100.0).round() as i32;
                                    ui.label(
                                        RichText::new(lang.pick("Paso de scroll", "Scroll step"))
                                            .color(palette.muted),
                                    );
                                    let slider = egui::Slider::new(&mut percent, 25..=100)
                                        .step_by(5.0)
                                        .suffix("%");
                                    if ui
                                        .add(slider)
                                        .on_hover_text(lang.pick(
                                            "Cuánto avanzan las teclas de bajar y subir.",
                                            "How far the down and up keys move.",
                                        ))
                                        .changed()
                                    {
                                        self.settings.reader_scroll_step = percent as f32 / 100.0;
                                    }
                                    ui.end_row();
                                }
                                {
                                    let mut percent =
                                        (self.settings.reader_wheel_step * 100.0).round() as i32;
                                    ui.label(
                                        RichText::new(
                                            lang.pick("Velocidad de la rueda", "Wheel speed"),
                                        )
                                        .color(palette.muted),
                                    );
                                    let slider = egui::Slider::new(&mut percent, 5..=50)
                                        .step_by(5.0)
                                        .suffix("%");
                                    if ui
                                .add(slider)
                                .on_hover_text(lang.pick(
                                    "Parte de la ventana que avanza cada muesca de la rueda.",
                                    "Share of the window each wheel notch moves.",
                                ))
                                .changed()
                            {
                                self.settings.reader_wheel_step = percent as f32 / 100.0;
                            }
                                    ui.end_row();
                                }
                            });
                    });

                    settings_card(ui, &palette, |ui| {
                        ui.label(
                            RichText::new(lang.pick("Lectura visual", "Reading looks"))
                                .font(bold_font(14.0))
                                .color(palette.text),
                        );
                        let view = &mut self.settings.reader_view;
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(lang.pick("Filtro nocturno", "Night filter"))
                                    .color(palette.muted),
                            );
                            for filter in PageFilter::ALL {
                                let button = secondary_button(filter.label(lang), &palette);
                                if ui.add(button.selected(view.filter == filter)).clicked() {
                                    view.filter = filter;
                                }
                            }
                        });
                        if view.filter != PageFilter::Off {
                            let filter = view.filter;
                            strength_slider(ui, &mut view.filter_strength, filter, lang, &palette);
                        }
                        ui.checkbox(
                            &mut view.solid_bars,
                            lang.pick(
                                "Barras del lector opacas (sin transparencia)",
                                "Opaque reader bars (no transparency)",
                            ),
                        );
                    });

                    settings_card(ui, &palette, |ui| {
                        ui.label(
                            RichText::new(lang.pick("Atajos de teclado", "Keyboard shortcuts"))
                                .font(bold_font(14.0))
                                .color(palette.text),
                        );
                        if ui
                            .add(secondary_button(
                                lang.pick("Ver y cambiar atajos", "View and change shortcuts"),
                                &palette,
                            ))
                            .clicked()
                        {
                            self.help.open = true;
                        }
                    });

                    settings_card(ui, &palette, |ui| {
                        ui.label(
                            RichText::new(lang.pick("Asistente inicial", "First-run wizard"))
                                .font(bold_font(14.0))
                                .color(palette.text),
                        );
                        ui.horizontal(|ui| {
                            if ui
                                .add(secondary_button(
                                    lang.pick(
                                        "Volver a mostrar el asistente",
                                        "Show the wizard again",
                                    ),
                                    &palette,
                                ))
                                .clicked()
                            {
                                self.settings.onboarding_done = false;
                                self.wizard_can_cancel = true;
                            }
                        });
                    });

                    settings_card(ui, &palette, |ui| self.show_backup(ui));
                    settings_card(ui, &palette, |ui| self.show_sync(ui));
                    let lang = self.settings.language;
                    settings_card(ui, &palette, |ui| {
                        self.anilist.show_settings(ui, &palette, lang)
                    });

                    // Toda la gestión de Repositorios y servidor vive en Ajustes.
                    self.repo_settings.show(
                        ui,
                        &ctx,
                        &mut self.repos_store,
                        &mut self.suwayomi,
                        &palette,
                        lang,
                        &mut self.toasts,
                    );
                });
            });
    }

    fn show_sync(&mut self, ui: &mut Ui) {
        let palette = self.palette;
        let lang = self.settings.language;
        ui.label(
            RichText::new(lang.pick("Sincronizar entre computadoras", "Sync between computers"))
                .font(bold_font(14.0))
                .color(palette.text),
        );
        ui.label(
            RichText::new(lang.pick(
                "Elegí una carpeta que se copie sola entre tus equipos (Syncthing, Dropbox…). Viajan el progreso y los marcadores de tu biblioteca local, no los archivos ni las series de Suwayomi. Cada cómic se reconoce por su nombre y el de la carpeta que lo contiene.",
                "Pick a folder that is copied between your computers (Syncthing, Dropbox…). Progress and bookmarks of your local library travel, not the files or Suwayomi series. Each comic is matched by its name and its parent folder's name.",
            ))
            .color(palette.muted),
        );
        if let Some(dir) = &self.settings.sync_dir {
            ui.label(RichText::new(dir).color(palette.text));
        }
        let ctx = ui.ctx().clone();
        ui.horizontal(|ui| {
            let choose = lang.pick("Elegir carpeta…", "Choose folder…");
            if ui.add(secondary_button(choose, &palette)).clicked()
                && let Some(dir) = rfd::FileDialog::new().pick_folder()
            {
                self.settings.sync_dir = Some(dir.to_string_lossy().into_owned());
                self.sync_folder(&ctx, true);
            }
            if self.settings.sync_dir.is_none() {
                return;
            }
            let now = lang.pick("Sincronizar ahora", "Sync now");
            if ui.add(secondary_button(now, &palette)).clicked() {
                self.sync_folder(&ctx, true);
            }
            let stop = lang.pick("Dejar de sincronizar", "Stop syncing");
            if ui.add(quiet_button(stop, &palette)).clicked() {
                self.settings.sync_dir = None;
            }
        });
    }

    fn show_backup(&mut self, ui: &mut Ui) {
        let palette = self.palette;
        let lang = self.settings.language;
        ui.label(
            RichText::new(lang.pick("Copia de seguridad", "Backup"))
                .font(bold_font(14.0))
                .color(palette.text),
        );
        ui.label(
            RichText::new(lang.pick(
                "Guarda biblioteca, series seguidas, categorías, progreso y ajustes. No incluye tus archivos ni las descargas.",
                "Saves library, followed series, categories, progress and settings. Not your files or downloads.",
            ))
            .color(palette.muted),
        );
        ui.horizontal(|ui| {
            let save = lang.pick("Guardar copia…", "Save backup…");
            if ui.add(secondary_button(save, &palette)).clicked() {
                self.save_backup();
            }
            let restore = lang.pick("Restaurar copia…", "Restore backup…");
            if ui.add(secondary_button(restore, &palette)).clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("Koma", &["json"])
                    .pick_file()
            {
                match read_backup(&path) {
                    Ok(backup) => self.pending_restore = Some(Box::new(backup)),
                    Err(error) => self.toasts.error(format!(
                        "{}: {error}",
                        lang.pick("No es una copia de Koma", "Not a Koma backup")
                    )),
                }
            }
        });
        let Some(backup) = &self.pending_restore else {
            return;
        };
        let (books, series) = (
            backup.library.items.len(),
            backup.library.remote_bookmarks.len(),
        );
        let mut restore = false;
        let mut cancel = false;
        ui.label(if lang == Language::Es {
            format!(
                "La copia tiene {books} libros y {series} series seguidas. Reemplaza tu biblioteca y ajustes actuales; antes se guarda una copia de ellos."
            )
        } else {
            format!(
                "The backup has {books} books and {series} followed series. It replaces your current library and settings; a copy of them is saved first."
            )
        });
        ui.horizontal(|ui| {
            let yes = lang.pick("Sí, restaurar", "Yes, restore");
            restore = ui.add(compact_button(yes, &palette)).clicked();
            let no = lang.pick("Cancelar", "Cancel");
            cancel = ui.add(quiet_button(no, &palette)).clicked();
        });
        if restore && let Some(backup) = self.pending_restore.take() {
            self.restore_backup(ui.ctx(), *backup);
        } else if cancel {
            self.pending_restore = None;
        }
    }

    fn save_backup(&mut self) {
        let lang = self.settings.language;
        let name = format!(
            "koma-copia-{}.json",
            chrono::Local::now().format("%Y-%m-%d")
        );
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Koma", &["json"])
            .set_file_name(name)
            .save_file()
        else {
            return;
        };
        match write_backup(&path, &self.library, &self.settings) {
            Ok(()) => self
                .toasts
                .success(lang.pick("Copia guardada.", "Backup saved.")),
            Err(error) => self.toasts.error(error),
        }
    }

    fn restore_backup(&mut self, ctx: &Context, backup: Backup) {
        let lang = self.settings.language;
        // Sin la copia de lo actual no se reemplaza nada.
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
        let safety = self
            .paths
            .data_dir
            .join("backups")
            .join(format!("antes-de-restaurar-{stamp}.json"));
        if let Err(error) = write_backup(&safety, &self.library, &self.settings) {
            self.toasts.error(error);
            return;
        }
        self.library = backup.library;
        normalize_loaded_library(&mut self.library);
        self.settings = backup.settings;
        self.settings.onboarding_done = true;
        self.settings.normalize();
        self.opening = None;
        self.local_detail = None;
        self.category_filter = None;
        self.cover_cache.clear();
        self.updates_started = false;
        self.mark_library_dirty(ctx, true);
        self.toasts.success(format!(
            "{} {}",
            lang.pick(
                "Copia restaurada. Lo anterior quedó en",
                "Backup restored. The previous data is in"
            ),
            safety.display()
        ));
    }

    /// Sin archivos propios ni series leídas en Suwayomi.
    fn library_is_empty(&self) -> bool {
        self.library.items.is_empty() && self.library.remote_progress.is_empty()
    }

    fn show_library(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let palette = self.palette;
        let lang = self.settings.language;

        let mut choose_folder = false;
        let mut open_files = false;
        let mut rescan = false;
        let mut remove_series: Option<(String, i64)> = None;
        let mut remove_local: Option<(String, bool)> = None;
        let mut open_item_id: Option<String> = None;
        let mut remove_bookmark: Option<(String, i64)> = None;
        let mut remote_action: Option<LibraryRemoteAction> = None;
        let mut remove_history: Option<HistoryRemoval> = None;
        let mut request_clear_history = false;
        let mut confirm_clear_history = false;
        let mut cancel_clear_history = false;
        let mut open_local_detail: Option<String> = None;

        if let Some(id) = self.local_detail.clone() {
            if let Some(item) = self.library.items.iter().find(|item| item.id == id) {
                let (back, read) = show_local_detail(
                    ui,
                    &ctx,
                    &mut self.cover_cache,
                    item,
                    &self.library.items,
                    &palette,
                    lang,
                );
                if back {
                    self.local_detail = None;
                }
                if let Some(read) = read {
                    self.open_reader(&ctx, &read);
                }
                return;
            }
            self.local_detail = None;
        }

        ui.horizontal(|ui| {
            ui.heading(lang.pick("Biblioteca", "Library"));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                // Con la biblioteca vacía, el botón principal es el del aviso.
                let empty = self.library_tab == LibraryTab::Library && self.library_is_empty();
                let label = lang.pick("Elegir carpeta", "Choose folder");
                if !empty && primary_button_sized(ui, label, Some(152.0), &palette).clicked() {
                    choose_folder = true;
                }
                if ui
                    .add(secondary_button(
                        lang.pick("Abrir archivo", "Open file"),
                        &palette,
                    ))
                    .on_hover_text(lang.pick(
                        "Suma un .cbz, .cbr, .pdf o .epub sin elegir su carpeta.",
                        "Adds a .cbz, .cbr, .pdf or .epub without choosing its folder.",
                    ))
                    .clicked()
                {
                    open_files = true;
                }
                if !self.library.library_roots.is_empty()
                    && ui
                        .add(secondary_button(
                            lang.pick("Actualizar", "Refresh"),
                            &palette,
                        ))
                        .on_hover_text(lang.pick(
                            "Vuelve a leer las carpetas elegidas.",
                            "Reads the chosen folders again.",
                        ))
                        .clicked()
                {
                    rescan = true;
                }
            });
        });
        ui.add_space(8.0);

        if let Some(opening) = &self.opening {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(format!(
                    "{} «{}»…",
                    lang.pick("Abriendo", "Opening"),
                    opening.item().title
                ));
            });
            ui.add_space(8.0);
        }

        let library_tabs = [
            (
                LibraryTab::Library,
                format!(
                    "{} ({})",
                    lang.pick("Biblioteca", "Library"),
                    self.library.items.len() + self.library.remote_history().len()
                ),
            ),
            (
                LibraryTab::Bookmarks,
                format!(
                    "{} ({})",
                    lang.pick("Siguiendo", "Following"),
                    self.library.remote_bookmarks.len()
                ),
            ),
            (
                LibraryTab::History,
                format!(
                    "{} ({})",
                    lang.pick("Historial", "History"),
                    self.library.history_count()
                ),
            ),
            (
                LibraryTab::Downloads,
                format!(
                    "{} ({})",
                    lang.pick("Descargas", "Downloads"),
                    self.downloads.downloaded_count()
                ),
            ),
        ];
        let label_refs: Vec<&str> = library_tabs.iter().map(|(_, l)| l.as_str()).collect();
        segmented_track(ui, &label_refs, &palette, |ui| {
            for (tab, label) in &library_tabs {
                if segmented_tab(ui, label, self.library_tab == *tab, &palette).clicked()
                    && self.library_tab != *tab
                {
                    self.library_tab = *tab;
                    self.confirm_clear_history = false;
                    if *tab == LibraryTab::Downloads {
                        self.downloads.request(&ctx, None);
                    }
                }
            }
        });
        ui.add_space(12.0);

        let filterable = match self.library_tab {
            LibraryTab::Library => !self.library_is_empty(),
            LibraryTab::Bookmarks => !self.library.remote_bookmarks.is_empty(),
            LibraryTab::History | LibraryTab::Downloads => false,
        };
        if filterable {
            self.show_library_filters(ui);
        }

        match self.library_tab {
            LibraryTab::Downloads => {
                if !self.suwayomi.status.is_connected() {
                    empty_state(
                        ui,
                        &palette,
                        lang.pick("Suwayomi no está conectado", "Suwayomi is not connected"),
                        lang.pick(
                            "Las descargas las guarda Suwayomi. Revisalo en Ajustes.",
                            "Downloads are kept by Suwayomi. Check it in Settings.",
                        ),
                        None,
                    );
                } else if let Some(manga) =
                    self.downloads
                        .show_tab(ui, &mut self.image_cache, &palette, lang)
                {
                    remote_action = Some(LibraryRemoteAction::OpenDetail(
                        self.suwayomi.config.url.clone(),
                        manga,
                    ));
                }
            }
            LibraryTab::Library => {
                if self.library_is_empty() {
                    if empty_state(
                        ui,
                        &palette,
                        lang.pick("Tu biblioteca local está vacía", "Your local library is empty"),
                        lang.pick(
                            "Elegí una carpeta con subcarpetas de imágenes (JPG, PNG, WebP) o archivos .cbz, .cbr, .pdf y .epub. Koma detecta la portada y ordena las páginas.",
                            "Choose a folder with image subfolders (JPG, PNG, WebP) or .cbz, .cbr, .pdf and .epub files. Koma detects covers and sorts pages.",
                        ),
                        Some(lang.pick("Elegir carpeta", "Choose folder")),
                    ) {
                        choose_folder = true;
                    }
                } else {
                    let shelf = Shelf {
                        query: &self.library_query,
                        category: self.category_filter.as_deref(),
                        sort: self.settings.library_sort,
                    };
                    let all = shelf.local(&self.library);
                    let kind = self.library_kind;
                    let (books, files): (Vec<_>, Vec<_>) = all
                        .into_iter()
                        .filter(|item| kind.keeps(item))
                        .partition(|item| item.item_type == ItemType::Book);
                    let comics = if kind == Kind::Books {
                        Vec::new()
                    } else {
                        shelf.comics(&self.library, files)
                    };
                    if books.is_empty() && comics.is_empty() {
                        no_matches(ui, &palette, lang);
                    }
                    let mut sections = Vec::new();
                    for (title, items) in [
                        (
                            lang.pick("Libros", "Books"),
                            books.into_iter().map(Comic::File).collect(),
                        ),
                        ("Manhwa / Manga", comics),
                    ] {
                        let items: Vec<_> = items;
                        if !items.is_empty() {
                            sections.push((title, items));
                        }
                    }
                    render_library_grid(
                        ui,
                        &ctx,
                        &mut self.cover_cache,
                        &sections,
                        &self.library,
                        &mut self.category_menu,
                        &palette,
                        lang,
                        &mut open_item_id,
                        &mut open_local_detail,
                        &mut remove_local,
                        &mut self.image_cache,
                        &mut remote_action,
                        &mut remove_series,
                    );
                }
            }
            LibraryTab::Bookmarks => {
                if self.library.remote_bookmarks.is_empty() {
                    empty_state(
                        ui,
                        &palette,
                        lang.pick("Todavía no seguís series", "You follow no series yet"),
                        lang.pick(
                            "Tocá «Seguir» en una serie desde Explorar y aparecerá acá.",
                            "Follow a series from Explore and it will show up here.",
                        ),
                        None,
                    );
                } else {
                    let connected = self.suwayomi.status.is_connected();
                    let checking = self.updates.is_checking();
                    ui.horizontal(|ui| {
                        let button = secondary_button(
                            lang.pick("Buscar novedades", "Check for new chapters"),
                            &palette,
                        );
                        if ui
                            .add_enabled(connected && !checking, button)
                            .on_disabled_hover_text(
                                lang.pick(
                                    "Necesita Suwayomi conectado.",
                                    "Needs Suwayomi connected.",
                                ),
                            )
                            .clicked()
                        {
                            let server = &self.suwayomi.config.url;
                            if self.updates.start(&ctx, server, &self.library) == 0 {
                                self.toasts.info(lang.pick(
                                    "No seguís series de este servidor.",
                                    "You follow no series on this server.",
                                ));
                            }
                        }
                        if checking {
                            ui.spinner();
                        }
                    });
                    ui.add_space(8.0);
                    let new_counts = self.updates.new_counts(&self.library);
                    let shelf = Shelf {
                        query: &self.library_query,
                        category: self.category_filter.as_deref(),
                        sort: self.settings.library_sort,
                    };
                    let shown = shelf.followed(&self.library, |bookmark| {
                        let key = (bookmark.server.clone(), bookmark.manga_id);
                        new_counts.get(&key).copied().unwrap_or(0)
                    });
                    if shown.is_empty() {
                        no_matches(ui, &palette, lang);
                    }
                    render_bookmarks_grid(
                        ui,
                        &mut self.image_cache,
                        &shown,
                        &new_counts,
                        &self.library,
                        &mut self.category_menu,
                        &palette,
                        lang,
                        &mut remote_action,
                        &mut remove_bookmark,
                    );
                }
            }
            LibraryTab::History => {
                let has_history = self.library.history_count() > 0;
                if !has_history {
                    empty_state(
                        ui,
                        &palette,
                        lang.pick("Todavía no hay historial", "No reading history yet"),
                        lang.pick(
                            "Los capítulos que abras se registran acá con su página exacta.",
                            "Chapters you open are recorded here with their exact page.",
                        ),
                        None,
                    );
                } else {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(if lang == Language::Es {
                                format!("{} series en el historial", self.library.history_count())
                            } else {
                                format!("{} series in history", self.library.history_count())
                            })
                            .size(12.5)
                            .color(palette.muted),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .add(secondary_button(
                                    lang.pick("Limpiar historial", "Clear history"),
                                    &palette,
                                ))
                                .clicked()
                            {
                                request_clear_history = true;
                            }
                        });
                    });
                    if self.confirm_clear_history {
                        ui.add_space(4.0);
                        egui::Frame::new()
                            .fill(palette.card_bg)
                            .stroke(Stroke::new(1.0, lerp_color(palette.border, palette.warn, 0.6)))
                            .corner_radius(RADIUS_CARD)
                            .inner_margin(Margin::symmetric(12, 10))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(
                                        RichText::new(lang.pick(
                                            "¿Borrar todo el historial? Se borra el progreso de Suwayomi y esas series salen de Biblioteca.",
                                            "Delete all history? Suwayomi progress is removed and those series leave the Library.",
                                        ))
                                        .color(palette.text),
                                    );
                                    if ui
                                        .add(compact_button(lang.pick("Sí, limpiar", "Yes, clear"), &palette))
                                        .clicked()
                                    {
                                        confirm_clear_history = true;
                                    }
                                    if ui
                                        .add(quiet_button(lang.pick("Cancelar", "Cancel"), &palette))
                                        .clicked()
                                    {
                                        cancel_clear_history = true;
                                    }
                                });
                            });
                    }
                    ui.add_space(8.0);
                    render_history(
                        ui,
                        &ctx,
                        &mut self.cover_cache,
                        &mut self.image_cache,
                        &self.library,
                        &palette,
                        lang,
                        &mut remote_action,
                        &mut open_item_id,
                        &mut open_local_detail,
                        &mut remove_history,
                    );
                }
            }
        }

        if let Some(change) = self.category_menu.change.take()
            && self
                .library
                .set_category(&change.name, &change.keys, change.on)
        {
            self.mark_library_dirty(&ctx, true);
        }
        if request_clear_history {
            self.confirm_clear_history = true;
        }
        if cancel_clear_history {
            self.confirm_clear_history = false;
        }
        if confirm_clear_history {
            self.confirm_clear_history = false;
            if self.library.clear_history() {
                self.mark_library_dirty(&ctx, true);
                self.toasts
                    .info(lang.pick("Historial limpiado.", "History cleared."));
            }
        }
        if let Some(removal) = remove_history {
            let removed = match removal {
                HistoryRemoval::Remote { server, manga_id } => {
                    self.library.remove_remote_history(&server, manga_id) > 0
                }
                HistoryRemoval::Local { item_id } => self.library.remove_local_history(&item_id),
            };
            if removed {
                self.mark_library_dirty(&ctx, true);
                self.toasts
                    .info(lang.pick("Entrada quitada del historial.", "History entry removed."));
            }
        }
        if rescan {
            let roots = self.library.library_roots.iter();
            let roots = roots.map(|root| path_from_storage(root)).collect();
            self.scan_folders(&ctx, roots);
        }
        if let Some((server, manga_id)) = remove_series
            && self.library.remove_remote_history(&server, manga_id) > 0
        {
            self.mark_library_dirty(&ctx, true);
            self.toasts
                .info(lang.pick("Quitada de la biblioteca.", "Removed from the library."));
        }
        if let Some((id, whole_folder)) = remove_local {
            let removed = self.library.remove_local(&id, whole_folder);
            self.opening = None;
            self.mark_library_dirty(&ctx, true);
            self.toasts.info(format!(
                "{}: {removed}",
                lang.pick("Quitados de la biblioteca", "Removed from the library")
            ));
        }
        if open_files {
            self.pick_files(&ctx);
        }
        if choose_folder {
            self.pick_and_scan(&ctx);
        }
        if let Some((server, manga_id)) = remove_bookmark
            && self.library.remove_bookmark(&server, manga_id)
        {
            self.mark_library_dirty(&ctx, true);
            self.toasts
                .info(lang.pick("Dejaste de seguirla.", "Unfollowed."));
        }
        if let Some(action) = remote_action {
            self.switch_view(View::Explore);
            match action {
                LibraryRemoteAction::OpenDetail(server, summary) => {
                    self.explore_view.request_open_detail(server, summary);
                }
                LibraryRemoteAction::Resume(progress) => {
                    self.explore_view.request_resume_chapter(
                        progress.server,
                        progress.chapter_id,
                        progress.manga_id,
                        progress.title,
                    );
                }
            }
        }
        if let Some(item_id) = open_item_id {
            self.open_reader(&ctx, &item_id);
        }
        if open_local_detail.is_some() {
            self.local_detail = open_local_detail;
        }
    }

    /// Búsqueda, orden y categorías de Biblioteca y Siguiendo.
    fn show_library_filters(&mut self, ui: &mut Ui) {
        let palette = self.palette;
        let lang = self.settings.language;
        ui.horizontal(|ui| {
            if self.library_tab == LibraryTab::Library {
                let kinds = [
                    (Kind::All, lang.pick("Todos", "All")),
                    (Kind::Comics, "Manhwa/Manga"),
                    (Kind::Books, lang.pick("Libros", "Books")),
                ];
                segmented_track(ui, &kinds.map(|(_, label)| label), &palette, |ui| {
                    for (kind, label) in kinds {
                        let selected = self.library_kind == kind;
                        if segmented_tab(ui, label, selected, &palette).clicked() {
                            self.library_kind = kind;
                        }
                    }
                });
                ui.add_space(8.0);
            }
            ui.add(
                egui::TextEdit::singleline(&mut self.library_query)
                    .hint_text(
                        lang.pick("Buscar por título o autor…", "Search by title or author…"),
                    )
                    .desired_width(240.0),
            );
            let label = format!(
                "{}: {}",
                lang.pick("Orden", "Sort"),
                self.settings.library_sort.label(lang)
            );
            egui::containers::menu::MenuButton::from_button(secondary_button(&label, &palette)).ui(
                ui,
                |ui| {
                    for sort in LibrarySort::ALL {
                        let selected = self.settings.library_sort == sort;
                        if ui.selectable_label(selected, sort.label(lang)).clicked() {
                            self.settings.library_sort = sort;
                        }
                    }
                },
            );
        });
        if self.library.categories.is_empty() {
            self.category_filter = None;
            ui.add_space(8.0);
            return;
        }
        ui.add_space(6.0);
        let mut remove = None;
        ui.horizontal_wrapped(|ui| {
            let mut chosen = self.category_filter.clone();
            let all = secondary_button(lang.pick("Todas", "All"), &palette);
            if ui.add(all.selected(chosen.is_none())).clicked() {
                chosen = None;
            }
            for name in self.library.categories.keys() {
                let selected = chosen.as_ref() == Some(name);
                if ui
                    .add(secondary_button(name, &palette).selected(selected))
                    .clicked()
                {
                    chosen = Some(name.clone());
                }
            }
            if chosen != self.category_filter {
                self.category_filter = chosen;
                self.confirm_remove_category = false;
            }
            let Some(name) = &self.category_filter else {
                return;
            };
            ui.add_space(12.0);
            if !self.confirm_remove_category {
                let button =
                    quiet_button(lang.pick("Borrar categoría", "Delete category"), &palette);
                self.confirm_remove_category = ui.add(button).clicked();
            } else {
                ui.label(lang.pick("Los libros no se borran.", "The books are not deleted."));
                let yes = compact_button(lang.pick("Sí, borrar", "Yes, delete"), &palette);
                if ui.add(yes).clicked() {
                    remove = Some(name.clone());
                }
                if ui
                    .add(quiet_button(lang.pick("Cancelar", "Cancel"), &palette))
                    .clicked()
                {
                    self.confirm_remove_category = false;
                }
            }
        });
        if let Some(name) = remove
            && self.library.remove_category(&name)
        {
            self.category_filter = None;
            self.confirm_remove_category = false;
            let ctx = ui.ctx().clone();
            self.mark_library_dirty(&ctx, true);
        }
        ui.add_space(8.0);
    }

    fn show_explore(&mut self, ui: &mut Ui, ctx: &Context) {
        let palette = self.palette;
        let lang = self.settings.language;
        let mut go_extensions = false;
        let mut go_settings = false;
        let outcome = self.explore_view.show(
            ui,
            ctx,
            &mut self.suwayomi,
            &mut self.library,
            &mut self.settings,
            &mut self.image_cache,
            &palette,
            lang,
            &mut self.toasts,
            &mut go_extensions,
            &mut go_settings,
            &mut self.downloads,
            &mut self.anilist,
            &mut self.repos_store,
            &self.paths.books_dir(),
        );
        if let Some(item_id) = &outcome.open_item {
            self.open_reader(ctx, item_id);
        }
        if outcome.library_changed {
            self.mark_library_dirty(ctx, false);
        }
        if outcome.back_to_library {
            self.switch_view(View::Library);
        }
        if go_extensions {
            self.switch_view(View::Extensions);
        } else if go_settings {
            self.switch_view(View::Settings);
        }
        if let Some(open) = outcome.open_chapter {
            self.reader_from_library = outcome.from_library;
            self.open_remote_reader(ctx, open);
            if let Some(reader) = &mut self.reader {
                reader.returns_to_library = self.reader_from_library;
            }
        }
    }

    fn pick_and_scan(&mut self, ctx: &Context) {
        let lang = self.settings.language;
        let Some(folder) = rfd::FileDialog::new()
            .set_title(lang.pick("Elegir carpeta de la biblioteca", "Choose library folder"))
            .pick_folder()
        else {
            return;
        };

        self.scan_folders(ctx, vec![folder]);
    }

    /// Suma archivos y carpetas sueltos (soltados, elegidos o por línea de
    /// comandos). Un único archivo además se abre.
    fn import_paths(&mut self, ctx: &Context, paths: Vec<PathBuf>) {
        let lang = self.settings.language;
        // Por línea de comandos pueden venir relativas y la biblioteca guarda la ruta.
        let (folders, files): (Vec<_>, Vec<_>) = paths
            .into_iter()
            .map(|path| std::path::absolute(&path).unwrap_or(path))
            .partition(|path| path.is_dir());
        if !folders.is_empty() {
            self.scan_folders(ctx, folders);
        }
        if files.is_empty() {
            return;
        }
        let mut outcome = ScanOutcome::default();
        for file in &files {
            if !(is_cbz_path(file) || is_book_path(file)) {
                self.toasts.warn(format!(
                    "{}: {}",
                    lang.pick(
                        "Solo se abren .cbz, .cbr, .pdf, .epub y carpetas",
                        "Only .cbz, .cbr, .pdf, .epub and folders can be opened",
                    ),
                    file.display()
                ));
                continue;
            }
            match scan_archive(file) {
                Ok(item) => outcome.items.push(item),
                Err(error) => self.toasts.error(format!("{}: {error}", file.display())),
            }
        }
        if outcome.items.is_empty() {
            return;
        }
        merge_scan(&mut self.library, &outcome);
        self.library_dirty = true;
        self.save_due = None;
        // Antes de abrirlo: otro equipo puede haberlo dejado por la mitad.
        self.sync_folder(ctx, false);
        if let [item] = outcome.items.as_slice() {
            self.open_reader(ctx, &item.id);
        }
        ctx.request_repaint();
    }

    fn pick_files(&mut self, ctx: &Context) {
        let lang = self.settings.language;
        let extensions = ["cbz", "cbr", "pdf", "epub"];
        if let Some(files) = rfd::FileDialog::new()
            .set_title(lang.pick("Abrir archivos", "Open files"))
            .add_filter("Koma", &extensions)
            .pick_files()
        {
            self.import_paths(ctx, files);
        }
    }

    fn scan_folders(&mut self, ctx: &Context, folders: Vec<PathBuf>) {
        let lang = self.settings.language;
        let (mut found, mut added, mut updated, mut removed) = (0, 0, 0, 0);
        let mut warnings = Vec::new();
        for folder in folders {
            let outcome = scan_root(&folder);
            let summary = merge_scan(&mut self.library, &outcome);
            removed += sync_root(&mut self.library, &folder, &outcome);
            found += outcome.items.len();
            added += summary.added;
            updated += summary.updated;
            warnings.extend(outcome.warnings);
        }
        let total = self.library.items.len();

        if found == 0 {
            self.toasts.warn(lang.pick(
                "No se encontraron carpetas con imágenes ni archivos .cbz, .cbr, .pdf o .epub compatibles.",
                "No folders with images or compatible .cbz, .cbr, .pdf or .epub files were found.",
            ));
        } else if lang == Language::Es {
            self.toasts.success(format!(
                "Biblioteca actualizada: {added} nuevos, {updated} actualizados, {removed} quitados · {total} en total."
            ));
        } else {
            self.toasts.success(format!(
                "Library updated: {added} new, {updated} updated, {removed} removed · {total} total."
            ));
        }
        if let Some(warning) = warnings.first() {
            if lang == Language::Es {
                self.toasts.warn(format!(
                    "{} aviso(s); por ejemplo: {warning}",
                    warnings.len()
                ));
            } else {
                self.toasts.warn(format!(
                    "{} warning(s); for example: {warning}",
                    warnings.len()
                ));
            }
        }

        if found > 0 {
            self.cover_cache.clear();
            self.library_dirty = true;
            self.save_due = None;
            self.sync_folder(ctx, false);
        }
        ctx.request_repaint();
    }

    fn open_reader(&mut self, ctx: &Context, item_id: &str) {
        if self.library_dirty {
            self.save_library(ctx);
        }

        let Some(item) = self
            .library
            .items
            .iter()
            .find(|item| item.id == item_id)
            .cloned()
        else {
            return;
        };

        if item.is_epub() {
            self.opening = None;
            self.image_cache.cancel_pending();
            self.book = Some(BookReader::open(ctx, item));
            return;
        }
        self.opening = Some(LocalOpening::start(ctx, item));
    }

    fn poll_opening(&mut self, ctx: &Context) {
        let Some(result) = self
            .opening
            .as_ref()
            .and_then(|opening| opening.poll(ctx, self.settings.reader_page_zoom))
        else {
            return;
        };
        let Some(opening) = self.opening.take() else {
            return;
        };
        let item = opening.item().clone();
        match result {
            Ok(mut reader) => {
                reader.set_series(series_siblings(&self.library.items, &item));
                let key = local_mode_key(&item);
                // Las tiras largas se leen de corrido aunque sean manga.
                let manga = item.item_type == ItemType::Manga && !reader.is_strip();
                reader.set_paged(if is_pdf_path(Path::new(&item.path)) {
                    self.settings.pdf_reading_mode(&key)
                } else {
                    self.settings.reading_mode(&key, manga)
                });
                reader.set_crop(self.settings.cropped_series.contains(&key));
                if let Some(stored) = self
                    .library
                    .items
                    .iter_mut()
                    .find(|stored| stored.id == item.id)
                {
                    stored.touch_history();
                    self.mark_library_dirty(ctx, false);
                }
                // El lector ocupa toda la ventana: no hace falta seguir
                // descargando portadas de la vista anterior.
                self.image_cache.cancel_pending();
                self.reader_remote = None;
                self.reader = Some(reader);
            }
            Err(error) => {
                self.toasts
                    .error(if self.settings.language == Language::Es {
                        format!("No se pudo abrir «{}»: {error}", item.title)
                    } else {
                        format!("Could not open “{}”: {error}", item.title)
                    });
            }
        }
    }

    /// Abre un capítulo remoto en el lector continuo y restaura su progreso.
    fn open_remote_reader(&mut self, ctx: &Context, open: RemoteChapterOpen) {
        let saved = self
            .library
            .remote_progress(&open.server, open.start_chapter_id)
            .cloned();
        let start_page = saved
            .as_ref()
            .map(|progress| progress.last_page)
            .unwrap_or(0);
        if saved.is_some()
            && self
                .library
                .touch_remote_progress(&open.server, open.start_chapter_id)
        {
            // Reabrir un capítulo guardado lo deja como entrada más reciente
            // del historial de su serie.
            self.mark_library_dirty(ctx, false);
        }
        let session = RemoteSession {
            server: open.server.clone(),
            manga_id: open.manga_id,
            manga_title: open.manga_title.clone(),
            numbers: open
                .chapters
                .iter()
                .filter_map(|chapter| Some((chapter.id, chapter.number?)))
                .collect(),
        };
        match ReaderState::open_remote_with_options(
            ctx,
            open,
            start_page,
            self.settings.reader_page_zoom,
            Some(Arc::clone(&self.page_disk_cache)),
        ) {
            Ok(mut reader) => {
                reader.restore_offset(saved.as_ref().map_or(0, |progress| progress.permille));
                let key = remote_mode_key(&session);
                reader.set_paged(self.settings.reading_mode(&key, false));
                reader.set_crop(self.settings.cropped_series.contains(&key));
                self.image_cache.cancel_pending();
                self.reader = Some(reader);
                self.reader_remote = Some(session);
            }
            Err(error) => {
                let message = if self.settings.language == Language::Es {
                    format!("No se pudo abrir el capítulo: {error}")
                } else {
                    format!("Could not open the chapter: {error}")
                };
                self.explore_view.report_error(message, &mut self.toasts);
            }
        }
    }

    /// Clave en ajustes de la serie que está abierta en el lector.
    fn reading_mode_key(&self) -> Option<String> {
        if let Some(remote) = &self.reader_remote {
            return Some(remote_mode_key(remote));
        }
        let item_id = self.reader.as_ref()?.item_id();
        let item = self.library.items.iter().find(|item| item.id == item_id)?;
        Some(local_mode_key(item))
    }

    fn apply_reader_progress(&mut self, progress: &ReaderProgress) -> bool {
        if let Some(remote) = &self.reader_remote {
            let Some(chapter_id) = progress.chapter_id else {
                return false;
            };
            if progress.page.saturating_add(1) >= progress.total_pages
                && let Some((_, number)) = remote.numbers.iter().find(|(id, _)| *id == chapter_id)
            {
                self.anilist
                    .reached(&remote.server, remote.manga_id, *number);
            }
            let title = format!("{} — {}", remote.manga_title, progress.chapter_name);
            let turned = self.library.set_remote_progress(
                &remote.server,
                chapter_id,
                remote.manga_id,
                &title,
                progress.page,
                progress.total_pages,
            );
            return self
                .library
                .set_remote_permille(&remote.server, chapter_id, progress.permille)
                || turned;
        }
        let Some(item_id) = self
            .reader
            .as_ref()
            .map(|reader| reader.item_id().to_owned())
        else {
            return false;
        };
        if let Some(item) = self
            .library
            .items
            .iter_mut()
            .find(|item| item.id == item_id)
        {
            // Al encadenar capítulos, el que se está leyendo pasa al historial.
            let touched = item.touch_history();
            return item.set_book_progress(progress.page, progress.total_pages, progress.permille)
                || touched;
        }
        false
    }

    fn show_reader(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let palette = self.palette;
        let lang = self.settings.language;
        let Some(reader) = self.reader.as_mut() else {
            return;
        };

        reader.set_scroll_steps(
            self.settings.reader_scroll_step,
            self.settings.reader_wheel_step,
        );
        reader.view = self.settings.reader_view;
        reader.keys = Keys::from_settings(&self.settings.shortcuts);
        // Prestados por este frame: el lector los pinta y los cambia.
        std::mem::swap(&mut reader.highlights, &mut self.library.highlights);
        let outcome = reader.show(ui, lang, &palette);
        std::mem::swap(&mut reader.highlights, &mut self.library.highlights);
        self.settings.reader_view = reader.view;
        if let Some(zoom) = outcome.zoom_changed {
            self.settings.reader_page_zoom = zoom;
        }
        if let Some(error) = outcome.error {
            self.toasts.error(error);
        }
        if let Some(mode) = outcome.paged_changed
            && let Some(key) = self.reading_mode_key()
        {
            self.settings.choose_reading_mode(key, mode);
        }
        if let Some(crop) = outcome.crop_changed
            && let Some(key) = self.reading_mode_key()
        {
            if crop {
                self.settings.cropped_series.insert(key);
            } else {
                self.settings.cropped_series.remove(&key);
            }
        }
        let mut progress_changed = false;
        if let Some(progress) = &outcome.progress {
            progress_changed = self.apply_reader_progress(progress);
        }
        if progress_changed || outcome.highlights_changed {
            self.library_dirty = true;
            // Sin correr el plazo: un scroll continuo no puede postergar el
            // guardado para siempre.
            self.save_due
                .get_or_insert_with(|| Instant::now() + SAVE_DEBOUNCE);
            ctx.request_repaint_after(SAVE_DEBOUNCE);
        }

        if outcome.back {
            let was_remote = self.reader_remote.is_some();
            self.reader = None;
            self.reader_remote = None;
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
            if !was_remote || std::mem::take(&mut self.reader_from_library) {
                self.view = View::Library;
            }
            self.sync_folder(&ctx, false);
        }
    }

    fn show_book(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let lang = self.settings.language;
        let Some(book) = self.book.as_mut() else {
            return;
        };
        let back_label = if self.view == View::Explore {
            lang.pick("Volver a Explorar", "Back to Explore")
        } else {
            lang.pick("Volver a Biblioteca", "Back to Library")
        };
        let steps = (
            self.settings.reader_scroll_step,
            self.settings.reader_wheel_step,
        );
        let style = &mut self.settings.book_style;
        book.view = self.settings.reader_view;
        book.keys = Keys::from_settings(&self.settings.shortcuts);
        std::mem::swap(&mut book.highlights, &mut self.library.text_highlights);
        let outcome = book.show(ui, style, steps, back_label, lang, &self.palette);
        std::mem::swap(&mut book.highlights, &mut self.library.text_highlights);
        self.settings.reader_view = book.view;
        let mut items = self.library.items.iter_mut();
        if let Some((chapter, total, permille)) = outcome.progress
            && let Some(item) = items.find(|item| item.id == book.item_id())
        {
            let opened = !std::mem::replace(&mut book.in_history, true) && item.touch_history();
            if item.set_book_progress(chapter, total, permille) || opened {
                self.mark_library_dirty(&ctx, false);
            }
        }
        if outcome.highlights_changed {
            self.mark_library_dirty(&ctx, false);
        }
        if let Some(error) = &outcome.failed {
            self.toasts.error(format!(
                "{}: {error}",
                lang.pick("No se pudo abrir el libro", "Could not open the book")
            ));
        }
        if outcome.back || outcome.failed.is_some() {
            self.book = None;
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
            self.sync_folder(&ctx, false);
        }
    }

    fn poll_library_save(&mut self, ctx: &Context) {
        let Some(due) = self.save_due else {
            return;
        };
        let now = Instant::now();
        if now >= due {
            self.save_library(ctx);
        } else {
            ctx.request_repaint_after(due - now);
        }
    }

    /// Atajos y ventana de marcadores, sobre un libro o un cómic de la biblioteca.
    fn show_marks(&mut self, ctx: &Context, keys: &Keys, held: Option<Vec<egui::Event>>) {
        let asked = marks::requested(ctx);
        // Título abierto y punto actual; los capítulos remotos no tienen marcadores.
        let spot = if let Some(book) = &self.book {
            book.progress()
                .map(|(chapter, _, permille)| (book.item_id().to_owned(), chapter, permille))
        } else if let Some(reader) = self.reader.as_ref().filter(|reader| !reader.is_remote()) {
            let progress = reader.current_progress();
            let permille = if reader.is_paged() {
                0
            } else {
                progress.permille
            };
            Some((reader.item_id().to_owned(), progress.page, permille))
        } else {
            None
        };
        let Some((id, page, permille)) = spot else {
            self.marks_open = false;
            return;
        };
        let lang = self.settings.language;
        let mut add = false;
        if let Some(held) = held {
            ctx.input_mut(|input| input.events.extend(held));
        } else if !self.help.open && !ctx.egui_wants_keyboard_input() {
            add = keys.pressed(ctx, Action::Mark);
            self.marks_open |= keys.pressed(ctx, Action::Marks) || asked;
        }
        if self.marks_open {
            let list = self.library.marks.entry(id.clone()).or_default();
            let by_chapter = self.book.is_some();
            let outcome = marks::show(ctx, list, by_chapter, lang, &self.palette);
            add |= outcome.add;
            if outcome.changed {
                self.library.marks_at.insert(id.clone(), chrono::Utc::now());
                self.mark_library_dirty(ctx, false);
            }
            if let Some((page, permille)) = outcome.go {
                if let Some(book) = self.book.as_mut() {
                    book.go_to_mark(ctx, page, permille);
                } else if let Some(reader) = self.reader.as_mut() {
                    reader.go_to_mark(page, permille);
                }
                ctx.request_repaint();
            }
            self.marks_open = !outcome.close && outcome.go.is_none();
        }
        if add && self.library.add_mark(&id, page, permille) {
            self.mark_library_dirty(ctx, false);
            self.toasts
                .success(lang.pick("Página marcada", "Page bookmarked").to_owned());
        }
        self.library.marks.retain(|_, list| !list.is_empty());
    }

    /// Cruza progreso y marcadores con la carpeta compartida y guarda lo
    /// pendiente. Con `report` avisa también cuando sale bien.
    fn sync_folder(&mut self, ctx: &Context, report: bool) {
        if let Some(dir) = &self.settings.sync_dir {
            let device = device_id(&self.paths.data_dir);
            let lang = self.settings.language;
            match sync(&mut self.library, Path::new(dir), &device) {
                Ok(changed) => {
                    self.library_dirty |= changed > 0;
                    if report {
                        self.toasts.success(format!(
                            "{}: {changed}",
                            lang.pick(
                                "Sincronizado. Cambios recibidos",
                                "Synced. Changes received"
                            )
                        ));
                    }
                }
                Err(error) => self.toasts.warn(format!(
                    "{}: {error}",
                    lang.pick("No se pudo sincronizar", "Could not sync")
                )),
            }
        }
        if self.library_dirty {
            self.save_library(ctx);
        }
    }

    fn save_library(&mut self, ctx: &Context) {
        match save_json(&self.paths.library_file, &self.library) {
            Ok(()) => {
                self.library_dirty = false;
                self.save_due = None;
            }
            Err(error) => {
                self.save_due = Some(Instant::now() + SAVE_RETRY);
                self.toasts
                    .error(format!("No se pudo guardar library.json: {error}"));
                ctx.request_repaint();
            }
        }
    }
}

impl eframe::App for KomaApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let reading = self.reader.is_some() || self.book.is_some();
        let held = self.marks_open.then(|| marks::hold_keys(&ctx));
        let help_keys = match held {
            Some(_) => Vec::new(),
            None => self.help.take_keys(&ctx, reading),
        };
        self.suwayomi.poll(&ctx);
        self.image_cache.poll(&ctx);
        // Con un lector abierto no se cambia de libro por soltar algo encima.
        if self.reader.is_none() && self.book.is_none() {
            let mut paths = std::mem::take(&mut self.pending_import);
            ctx.input(|input| {
                paths.extend(
                    input
                        .raw
                        .dropped_files
                        .iter()
                        .map(|file| file.path().to_path_buf()),
                );
            });
            if !paths.is_empty() {
                self.import_paths(&ctx, paths);
            }
        }
        self.poll_opening(&ctx);
        self.poll_updates(&ctx);
        self.poll_downloads(&ctx);
        for error in self.anilist.tick(&ctx) {
            self.toasts.warn(error);
        }
        self.poll_books(&ctx);
        if held.is_none() && self.settings.onboarding_done {
            self.history_keys(&ctx);
        }

        if self.book.is_some() {
            self.show_book(ui);
        } else if self.reader.is_some() {
            self.show_reader(ui);
        } else if !self.settings.onboarding_done {
            self.show_wizard(ui);
        } else {
            self.show_navigation(ui);
            let palette = self.palette;
            egui::CentralPanel::default()
                .frame(
                    egui::Frame::new()
                        .fill(palette.panel_bg)
                        .inner_margin(Margin::symmetric(24, 16)),
                )
                .show(ui, |ui| match self.view {
                    View::Library => self.show_library(ui),
                    View::Explore => self.show_explore(ui, &ctx),
                    View::Extensions => {
                        let lang = self.settings.language;
                        let outcome = self.extensions_view.show(
                            ui,
                            &ctx,
                            &mut self.suwayomi,
                            &mut self.settings,
                            &mut self.image_cache,
                            &palette,
                            lang,
                            &mut self.toasts,
                        );
                        if outcome.go_server_settings {
                            self.switch_view(View::Settings);
                        }
                    }
                    View::Settings => self.show_settings(ui),
                });
        }

        let mut keys = Keys::from_settings(&self.settings.shortcuts);
        self.show_marks(&ctx, &keys, held);
        let before = keys;
        self.help.show(
            &ctx,
            &help_keys,
            &mut keys,
            self.settings.language,
            &self.palette,
        );
        if keys != before {
            self.settings.shortcuts = keys.to_settings();
        }
        self.drain_suwayomi_notice();
        self.sync_settings(&ctx);
        self.poll_library_save(&ctx);
        self.toasts
            .show(&ctx, &self.palette, self.settings.language);
        if let Some(place) = self.place() {
            self.history.observe(place);
        }
        resize_edges(&ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if let Some(reader) = self.reader.as_ref() {
            let progress = reader.current_progress();
            if self.apply_reader_progress(&progress) {
                self.library_dirty = true;
            }
        }
        self.reader = None;
        self.reader_remote = None;

        if self.library_dirty {
            let _ = save_json(&self.paths.library_file, &self.library);
        }
        if let Some(dir) = &self.settings.sync_dir {
            let device = device_id(&self.paths.data_dir);
            if sync(&mut self.library, Path::new(dir), &device).is_ok_and(|changed| changed > 0) {
                let _ = save_json(&self.paths.library_file, &self.library);
            }
        }
        if self.settings_unsaved || self.settings != self.settings_saved {
            self.settings.normalize();
            let _ = save_settings(&self.paths.settings_file, &self.settings);
        }

        // Si Koma lanzó Suwayomi-Server, se detiene junto con la aplicación.
        self.suwayomi.shutdown();
    }
}

/// Grupo de ajustes sin caja: separación por título, espacio y una línea fina.
fn settings_card(ui: &mut Ui, palette: &Palette, add: impl FnOnce(&mut Ui)) {
    ui.add_space(14.0);
    ui.vertical(|ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 10.0;
        add(ui);
    });
    ui.add_space(14.0);
    let y = ui.cursor().min.y + 0.5;
    let left = ui.cursor().min.x;
    let right = left + ui.available_width();
    ui.painter().line_segment(
        [egui::pos2(left, y), egui::pos2(right, y)],
        Stroke::new(1.0, palette.border),
    );
    ui.add_space(1.0);
}

fn suwayomi_status(
    status: &ConnectionStatus,
    lang: Language,
    palette: &Palette,
) -> (&'static str, Color32) {
    match status {
        ConnectionStatus::Disabled => (lang.pick("Desactivado", "Disabled"), palette.muted),
        ConnectionStatus::Checking => (lang.pick("Comprobando…", "Checking…"), palette.warn),
        ConnectionStatus::Starting => (lang.pick("Iniciando…", "Starting…"), palette.warn),
        ConnectionStatus::Connected { .. } => (lang.pick("Conectado", "Connected"), palette.ok),
        ConnectionStatus::Disconnected(_) => {
            (lang.pick("Desconectado", "Disconnected"), palette.warn)
        }
        ConnectionStatus::Error(_) => ("Error", palette.error),
    }
}

fn grid_metrics(available: f32) -> (usize, f32) {
    let available = available.max(230.0);
    let columns =
        (((available + GRID_GAP) / (GRID_TARGET_WIDTH + GRID_GAP)).floor() as usize).clamp(2, 8);
    let cell_width =
        ((available - GRID_GAP * (columns.saturating_sub(1) as f32)) / columns as f32).max(96.0);
    (columns, cell_width)
}

fn no_matches(ui: &mut Ui, palette: &Palette, lang: Language) {
    ui.label(
        RichText::new(lang.pick(
            "Nada coincide con la búsqueda o la categoría.",
            "Nothing matches the search or category.",
        ))
        .color(palette.muted),
    );
}

fn item_type_label(item_type: ItemType, lang: Language) -> &'static str {
    match (item_type, lang) {
        (ItemType::Manhwa, _) => "Manhwa",
        (ItemType::Manga, _) => "Manga",
        (ItemType::Book, Language::Es) => "Libro",
        (ItemType::Book, Language::En) => "Book",
    }
}

const SECTION_HEIGHT: f32 = 22.0;

#[allow(clippy::too_many_arguments)]
fn render_library_grid(
    ui: &mut Ui,
    ctx: &Context,
    cache: &mut CoverCache,
    sections: &[(&str, Vec<Comic>)],
    library: &LibraryData,
    menu: &mut CategoryMenu,
    palette: &Palette,
    lang: Language,
    open_item: &mut Option<String>,
    open_detail: &mut Option<String>,
    remove_local: &mut Option<(String, bool)>,
    remote_covers: &mut RemoteImageCache,
    remote_action: &mut Option<LibraryRemoteAction>,
    remove_series: &mut Option<(String, i64)>,
) {
    let (columns, cell_width) = grid_metrics(ui.available_width());
    let cover_width = (cell_width - CARD_PADDING * 2.0 - 2.0).max(72.0);
    let cover = cover_size(cover_width);
    let card_height = cover.y + CARD_FIXED_EXTRA;
    // Cada fila es el título de una sección o hasta `columns` portadas.
    let rows: Vec<_> = sections
        .iter()
        .flat_map(|(title, items)| {
            std::iter::once(Err(*title)).chain(items.chunks(columns).map(Ok))
        })
        .collect();

    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = GRID_GAP;
        ScrollArea::vertical()
            .id_salt("koma_library_grid")
            .auto_shrink([false, false])
            .show_viewport(ui, |ui, viewport| {
                // Alturas distintas por fila: se dibuja solo lo que se ve.
                let height = |row: &Result<_, _>| match row {
                    Ok(_) => card_height,
                    Err(_) => SECTION_HEIGHT,
                };
                let total: f32 = rows.iter().map(|row| height(row) + GRID_GAP).sum();
                ui.set_height((total - GRID_GAP).max(0.0));
                let mut y = 0.0;
                for row in &rows {
                    let h = height(row);
                    if y + h >= viewport.min.y && y <= viewport.max.y {
                        let top = ui.max_rect().top() + y;
                        let rect =
                            egui::Rect::from_x_y_ranges(ui.max_rect().x_range(), top..=top + h);
                        ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| match row {
                            Err(title) => {
                                ui.label(
                                    RichText::new(*title)
                                        .font(bold_font(15.0))
                                        .color(palette.text),
                                );
                            }
                            Ok(items) => {
                                ui.horizontal_top(|ui| {
                                    ui.spacing_mut().item_spacing.x = GRID_GAP;
                                    for comic in items.iter() {
                                        ui.allocate_ui_with_layout(
                                            egui::vec2(cell_width, card_height),
                                            Layout::top_down(Align::LEFT),
                                            |ui| {
                                                let item = match comic {
                                                    Comic::File(item) => *item,
                                                    Comic::Series(progress) => {
                                                        let (read, details) = show_series_card(
                                                            ui,
                                                            remote_covers,
                                                            progress,
                                                            library,
                                                            menu,
                                                            cover,
                                                            cell_width,
                                                            palette,
                                                            lang,
                                                            remove_series,
                                                        );
                                                        if read {
                                                            *remote_action =
                                                                Some(LibraryRemoteAction::Resume(
                                                                    (*progress).clone(),
                                                                ));
                                                        } else if details {
                                                            *remote_action = Some(history_detail(
                                                                library, progress,
                                                            ));
                                                        }
                                                        return;
                                                    }
                                                };
                                                let (read, details) = show_library_card(
                                                    ui,
                                                    ctx,
                                                    cache,
                                                    item,
                                                    library,
                                                    menu,
                                                    cover,
                                                    cell_width,
                                                    palette,
                                                    lang,
                                                    remove_local,
                                                );
                                                if read {
                                                    *open_item = Some(item.id.clone());
                                                } else if details {
                                                    *open_detail = Some(item.id.clone());
                                                }
                                            },
                                        );
                                    }
                                });
                            }
                        });
                    }
                    y += h + GRID_GAP;
                }
            });
    });
}

#[allow(clippy::too_many_arguments)]
fn show_library_card(
    ui: &mut Ui,
    ctx: &Context,
    cache: &mut CoverCache,
    item: &LibraryItem,
    library: &LibraryData,
    menu: &mut CategoryMenu,
    cover_size: egui::Vec2,
    cell_width: f32,
    palette: &Palette,
    lang: Language,
    remove_local: &mut Option<(String, bool)>,
) -> (bool, bool) {
    let card_height = cover_size.y + CARD_FIXED_EXTRA;
    let card_rect = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(cell_width, card_height));
    let load_cover = ui.is_rect_visible(card_rect);
    let mut button_clicked = false;

    // Se registra antes que los hijos para que el botón «Leer/Continuar» tenga
    // prioridad de clic sobre la tarjeta completa.
    let card_response = ui
        .interact(
            card_rect,
            ui.make_persistent_id(("koma_local_card", &item.id)),
            Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let hovered = card_response.hovered();
    let t = ctx.animate_bool_with_time(card_response.id.with("hover_t"), hovered, MOTION);
    paint_shadow(ui.painter(), card_rect, palette, t);

    egui::Frame::new()
        .fill(lerp_color(palette.card_bg, palette.card_hover, t))
        .stroke(Stroke::new(
            1.0,
            lerp_color(palette.border, palette.accent, t * 0.6),
        ))
        .corner_radius(RADIUS_CARD)
        .inner_margin(Margin::same(CARD_PADDING as i8))
        .show(ui, |ui| {
            ui.set_width(cover_size.x);
            ui.set_height(card_height - CARD_PADDING * 2.0 - 2.0);
            ui.spacing_mut().item_spacing.y = 0.0;

            let (cover_rect, _) = ui.allocate_exact_size(cover_size, Sense::hover());
            if load_cover {
                if !cache.contains(&item.id) {
                    cache.load(ctx, item);
                }
                let state = cache.get(&item.id);
                let painter = cover_painter(ui, cover_rect, &item.id, state.is_none(), palette);
                match state {
                    Some(CoverState::Ready(texture)) => {
                        paint_cover_fill(&painter, texture, cover_rect)
                    }
                    Some(CoverState::Failed(error)) => {
                        paint_cover_placeholder(
                            &painter,
                            cover_rect,
                            palette,
                            lang.pick("Sin portada", "No cover"),
                        );
                        ui.interact(
                            cover_rect,
                            ui.make_persistent_id(("cover_error", &item.id)),
                            Sense::hover(),
                        )
                        .on_hover_text(error);
                    }
                    None => {}
                }
            } else {
                paint_cover_skeleton(ui, cover_rect, palette);
            }

            let fraction = item.fraction();
            let action = if item.started() {
                lang.pick("Continuar", "Continue")
            } else {
                lang.pick("Leer", "Read")
            };
            let page = format!(
                "{} {}/{}",
                if item.is_epub() {
                    lang.pick("Cap.", "Ch.")
                } else {
                    lang.pick("Pág.", "Page")
                },
                item.display_page(),
                item.total_pages.max(1)
            );
            button_clicked = card_body(
                ui,
                &item.title,
                |ui| {
                    crate::ui::widgets::chip(ui, item_type_label(item.item_type, lang), palette);
                },
                &page,
                fraction,
                action,
                cover_size.x,
                palette,
                lang,
                |ui| {
                    let folder = item.series_key();
                    let siblings = || {
                        library
                            .items
                            .iter()
                            .filter(|other| other.series_key() == folder)
                    };
                    let count = siblings().count();
                    let name = folder.rsplit('/').next().unwrap_or(folder);
                    if count > 1 {
                        ui.checkbox(
                            &mut menu.whole_folder,
                            format!(
                                "{} «{name}» ({count})",
                                lang.pick("Toda la carpeta", "Whole folder")
                            ),
                        );
                        ui.separator();
                    }
                    let keys = |whole_folder: bool| {
                        if whole_folder && count > 1 {
                            siblings().map(|other| local_key(&other.id)).collect()
                        } else {
                            vec![local_key(&item.id)]
                        }
                    };
                    menu.show(ui, library, &local_key(&item.id), keys, palette, lang);
                    ui.separator();
                    if ui
                        .button(lang.pick("Quitar solo este", "Remove this one"))
                        .clicked()
                    {
                        *remove_local = Some((item.id.clone(), false));
                        ui.close();
                    }
                    if count > 1
                        && ui
                            .button(format!(
                                "{} «{name}» ({count})",
                                lang.pick("Quitar toda la carpeta", "Remove whole folder")
                            ))
                            .clicked()
                    {
                        *remove_local = Some((item.id.clone(), true));
                        ui.close();
                    }
                    ui.label(lang.pick("Los archivos no se borran.", "Files are not deleted."));
                },
            );
        });

    (button_clicked, card_response.clicked())
}

/// Título, una línea de datos, progreso y botones de una tarjeta. Devuelve si
/// se tocó el botón de leer.
#[allow(clippy::too_many_arguments)]
fn card_body(
    ui: &mut Ui,
    title: &str,
    meta: impl FnOnce(&mut Ui),
    page: &str,
    fraction: f32,
    action: &str,
    width: f32,
    palette: &Palette,
    lang: Language,
    menu: impl FnOnce(&mut Ui),
) -> bool {
    ui.add_space(8.0);
    ui.add(
        egui::Label::new(
            RichText::new(title)
                .font(bold_font(13.0))
                .color(palette.text),
        )
        .truncate(),
    )
    .on_hover_text(title);

    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(RichText::new(page).size(11.5).color(palette.muted));
            ui.with_layout(Layout::left_to_right(Align::Center), meta);
        });
    });

    ui.add_space(6.0);
    progress_bar(ui, fraction, width, palette);

    ui.add_space(10.0);
    let mut clicked = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.spacing_mut().interact_size.y = 28.0;
        let size = egui::vec2((width - 4.0) / 2.0, 28.0);
        clicked = ui
            .add_sized(size, compact_button(action, palette))
            .clicked();
        let label = lang.pick("Opciones", "Options");
        options_menu(compact_button(label, palette).min_size(size)).ui(ui, menu);
    });
    clicked
}

/// Tarjeta de una serie leída en Suwayomi. Devuelve (leer, abrir detalle).
#[allow(clippy::too_many_arguments)]
fn show_series_card(
    ui: &mut Ui,
    covers: &mut RemoteImageCache,
    progress: &RemoteProgress,
    library: &LibraryData,
    menu: &mut CategoryMenu,
    cover: egui::Vec2,
    cell_width: f32,
    palette: &Palette,
    lang: Language,
    remove_series: &mut Option<(String, i64)>,
) -> (bool, bool) {
    let card_height = cover.y + CARD_FIXED_EXTRA;
    let card_rect = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(cell_width, card_height));
    // Antes que los hijos, para que los botones reciban su clic.
    let card = ui
        .interact(
            card_rect,
            ui.make_persistent_id(("koma_series_card", &progress.server, progress.manga_id)),
            Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let t = ui
        .ctx()
        .animate_bool_with_time(card.id.with("hover_t"), card.hovered(), MOTION);
    paint_shadow(ui.painter(), card_rect, palette, t);
    let mut read = false;
    egui::Frame::new()
        .fill(lerp_color(palette.card_bg, palette.card_hover, t))
        .stroke(Stroke::new(
            1.0,
            lerp_color(palette.border, palette.accent, t * 0.6),
        ))
        .corner_radius(RADIUS_CARD)
        .inner_margin(Margin::same(CARD_PADDING as i8))
        .show(ui, |ui| {
            ui.set_width(cover.x);
            ui.set_height(card_height - CARD_PADDING * 2.0 - 2.0);
            ui.spacing_mut().item_spacing.y = 0.0;
            remote_cover(
                ui,
                covers,
                &progress.server,
                // Por ID: casi ninguna serie leída tiene marcador.
                Some(&thumbnail_path(progress.manga_id)),
                cover,
                260,
                palette,
                lang,
                Sense::hover(),
            );
            let total = progress.total_pages.max(1);
            let page = progress.last_page.saturating_add(1).min(total);
            let title = match progress.series_title() {
                "" => lang.pick("Serie remota", "Remote series"),
                title => title,
            };
            read = card_body(
                ui,
                title,
                |ui| {
                    let chapter = progress.chapter_name();
                    ui.add(
                        egui::Label::new(RichText::new(chapter).size(11.5).color(palette.muted))
                            .truncate(),
                    )
                    .on_hover_text(chapter);
                },
                &format!("{page}/{total}"),
                page as f32 / total as f32,
                lang.pick("Continuar", "Continue"),
                cover.x,
                palette,
                lang,
                |ui| {
                    let key = remote_key(&progress.server, progress.manga_id);
                    let keys = |_| vec![key.clone()];
                    menu.show(ui, library, &key, keys, palette, lang);
                    ui.separator();
                    if ui
                        .button(lang.pick("Quitar de la biblioteca", "Remove from the library"))
                        .clicked()
                    {
                        *remove_series = Some((progress.server.clone(), progress.manga_id));
                        ui.close();
                    }
                    ui.label(lang.pick(
                        "Se borra su progreso y sale del Historial.",
                        "Its progress is deleted and it leaves History.",
                    ));
                },
            );
        });
    (read, card.clicked())
}

#[allow(clippy::too_many_arguments)]
fn render_bookmarks_grid(
    ui: &mut Ui,
    covers: &mut RemoteImageCache,
    ordered: &[&RemoteBookmark],
    new_counts: &HashMap<(String, i64), usize>,
    library: &LibraryData,
    menu: &mut CategoryMenu,
    palette: &Palette,
    lang: Language,
    open_detail: &mut Option<LibraryRemoteAction>,
    remove_bookmark: &mut Option<(String, i64)>,
) {
    let new_of = |bookmark: &RemoteBookmark| {
        new_counts
            .get(&(bookmark.server.clone(), bookmark.manga_id))
            .copied()
            .unwrap_or(0)
    };

    let (columns, cell_width) = grid_metrics(ui.available_width());
    let cover_width = (cell_width - CARD_PADDING * 2.0 - 2.0).max(72.0);
    let cover = cover_size(cover_width);
    let card_height = cover.y + CARD_FIXED_EXTRA;
    let row_count = ordered.len().div_ceil(columns);

    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = GRID_GAP;
        ScrollArea::vertical()
            .id_salt("koma_bookmarks_grid")
            .auto_shrink([false, false])
            .show_rows(ui, card_height, row_count, |ui, range| {
                for row in range {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = GRID_GAP;
                        for column in 0..columns {
                            let index = row * columns + column;
                            let Some(bookmark) = ordered.get(index).copied() else {
                                break;
                            };
                            ui.allocate_ui_with_layout(
                                egui::vec2(cell_width, card_height),
                                Layout::top_down(Align::LEFT),
                                |ui| {
                                    let card_rect = egui::Rect::from_min_size(
                                        ui.cursor().min,
                                        egui::vec2(cell_width, card_height),
                                    );
                                    let mut open_clicked = false;
                                    let mut remove_clicked = false;
                                    let key = remote_key(&bookmark.server, bookmark.manga_id);

                                    // El padre se registra antes que los botones para
                                    // que «Quitar» y «Abrir» reciban el clic.
                                    let card_response = ui
                                        .interact(
                                            card_rect,
                                            ui.make_persistent_id((
                                                "koma_bookmark_card",
                                                &bookmark.server,
                                                bookmark.manga_id,
                                            )),
                                            Sense::click(),
                                        )
                                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                                    let t = ui.ctx().animate_bool_with_time(
                                        card_response.id.with("hover_t"),
                                        card_response.hovered(),
                                        MOTION,
                                    );
                                    paint_shadow(ui.painter(), card_rect, palette, t);

                                    egui::Frame::new()
                                        .fill(lerp_color(palette.card_bg, palette.card_hover, t))
                                        .stroke(Stroke::new(
                                            1.0,
                                            lerp_color(palette.border, palette.accent, t * 0.6),
                                        ))
                                        .corner_radius(RADIUS_CARD)
                                        .inner_margin(Margin::same(CARD_PADDING as i8))
                                        .show(ui, |ui| {
                                            ui.set_width(cover.x);
                                            ui.set_height(card_height - CARD_PADDING * 2.0 - 2.0);
                                            ui.spacing_mut().item_spacing.y = 0.0;

                                            let (_, cover_response) = remote_cover(
                                                ui,
                                                covers,
                                                &bookmark.server,
                                                bookmark.thumbnail_url.as_deref(),
                                                cover,
                                                260,
                                                palette,
                                                lang,
                                                Sense::click(),
                                            );
                                            if cover_response
                                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                                .clicked()
                                            {
                                                open_clicked = true;
                                            }

                                            ui.add_space(8.0);
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(&bookmark.title)
                                                        .font(bold_font(13.0))
                                                        .color(palette.text),
                                                )
                                                .truncate(),
                                            )
                                            .on_hover_text(&bookmark.title);

                                            ui.add_space(4.0);
                                            let new = new_of(bookmark);
                                            let meta = bookmark
                                                .author
                                                .as_deref()
                                                .map(str::trim)
                                                .filter(|value| !value.is_empty())
                                                .map(str::to_owned)
                                                .unwrap_or_else(|| {
                                                    status_label(&bookmark.status, lang)
                                                });
                                            let meta = if new == 0 {
                                                RichText::new(meta).color(palette.muted)
                                            } else {
                                                let text = match (lang, new) {
                                                    (Language::Es, 1) => "1 nuevo".to_owned(),
                                                    (Language::Es, n) => format!("{n} nuevos"),
                                                    (_, n) => format!("{n} new"),
                                                };
                                                RichText::new(text)
                                                    .font(bold_font(11.5))
                                                    .color(palette.accent)
                                            };
                                            ui.add(egui::Label::new(meta.size(11.5)).truncate());

                                            if let Some(genre) = bookmark.genre.first() {
                                                ui.add_space(2.0);
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(genre)
                                                            .size(11.5)
                                                            .color(palette.muted),
                                                    )
                                                    .truncate(),
                                                );
                                            }

                                            ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
                                                ui.spacing_mut().item_spacing =
                                                    egui::vec2(4.0, 0.0);
                                                ui.horizontal(|ui| {
                                                    if ui
                                                        .add_sized(
                                                            [76.0, 28.0],
                                                            compact_button(
                                                                lang.pick("Abrir", "Open"),
                                                                palette,
                                                            ),
                                                        )
                                                        .clicked()
                                                    {
                                                        open_clicked = true;
                                                    }
                                                    let label = lang.pick("Opciones", "Options");
                                                    options_menu(quiet_button(label, palette)).ui(
                                                        ui,
                                                        |ui| {
                                                            menu.show(
                                                                ui,
                                                                library,
                                                                &key,
                                                                |_| vec![key.clone()],
                                                                palette,
                                                                lang,
                                                            );
                                                            ui.separator();
                                                            let stop = lang.pick(
                                                                "Dejar de seguir",
                                                                "Unfollow",
                                                            );
                                                            if ui.button(stop).clicked() {
                                                                remove_clicked = true;
                                                                ui.close();
                                                            }
                                                        },
                                                    );
                                                });
                                            });
                                        });

                                    if remove_clicked {
                                        *remove_bookmark =
                                            Some((bookmark.server.clone(), bookmark.manga_id));
                                    } else if open_clicked || card_response.clicked() {
                                        *open_detail = Some(open_bookmark(bookmark));
                                    }
                                },
                            );
                        }
                    });
                }
            });
    });
}

struct HistoryRow {
    updated_at: DateTime<Utc>,
    kind: HistoryKind,
}

enum HistoryKind {
    Remote {
        progress: RemoteProgress,
    },
    Local {
        item: LibraryItem,
        series: Option<String>,
    },
}

#[allow(clippy::too_many_arguments)]
fn render_history(
    ui: &mut Ui,
    ctx: &Context,
    cover_cache: &mut CoverCache,
    remote_covers: &mut RemoteImageCache,
    library: &LibraryData,
    palette: &Palette,
    lang: Language,
    remote_action: &mut Option<LibraryRemoteAction>,
    open_local: &mut Option<String>,
    open_detail: &mut Option<String>,
    remove_history: &mut Option<HistoryRemoval>,
) {
    let mut rows: Vec<HistoryRow> = Vec::new();
    // Una fila por serie remota: el capítulo más reciente de cada manga.
    for progress in library.remote_history() {
        rows.push(HistoryRow {
            updated_at: progress.updated_at,
            kind: HistoryKind::Remote {
                progress: progress.clone(),
            },
        });
    }
    // Y una por serie local, con su último capítulo abierto.
    for item in library.local_history() {
        let chapters = library
            .items
            .iter()
            .filter(|other| other.history_key() == item.history_key())
            .count();
        let series = item.series_key().rsplit('/').next().unwrap_or_default();
        rows.push(HistoryRow {
            updated_at: item
                .opened_at
                .unwrap_or(item.updated_at)
                .max(item.updated_at),
            kind: HistoryKind::Local {
                item: item.clone(),
                series: (chapters > 1 && !series.is_empty()).then(|| series.to_owned()),
            },
        });
    }
    rows.sort_by_key(|row| Reverse(row.updated_at));

    let inner_height = HISTORY_COVER.y;
    ScrollArea::vertical()
        .id_salt("koma_history_list")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for row in &rows {
                let row_width = ui.available_width();
                let row_rect = egui::Rect::from_min_size(
                    ui.cursor().min,
                    egui::vec2(row_width, inner_height + 22.0),
                );
                let id = match &row.kind {
                    HistoryKind::Remote { progress, .. } => {
                        format!("remote:{}:{}", progress.server, progress.manga_id)
                    }
                    HistoryKind::Local { item, .. } => format!("local:{}", item.id),
                };
                let row_response = ui.interact(
                    row_rect,
                    ui.make_persistent_id(("koma_history_row", id)),
                    Sense::click(),
                );
                let t = ui.ctx().animate_bool_with_time(
                    row_response.id.with("hover_t"),
                    row_response.hovered(),
                    MOTION,
                );
                paint_shadow(ui.painter(), row_rect, palette, t);
                let mut continue_clicked = false;
                let mut details_clicked = row_response.clicked();
                let mut remove_clicked = false;

                egui::Frame::new()
                    .fill(lerp_color(palette.card_bg, palette.card_hover, t))
                    .stroke(Stroke::new(
                        1.0,
                        lerp_color(palette.border, palette.accent, t * 0.45),
                    ))
                    .corner_radius(RADIUS_CARD)
                    .inner_margin(Margin::same(10))
                    .show(ui, |ui| {
                        ui.set_width((row_width - 22.0).max(60.0));
                        ui.set_height(inner_height);
                        ui.spacing_mut().item_spacing = egui::vec2(12.0, 0.0);
                        ui.horizontal_top(|ui| {
                            let cover_response = match &row.kind {
                                HistoryKind::Remote { progress } => {
                                    let (_, response) = remote_cover(
                                        ui,
                                        remote_covers,
                                        &progress.server,
                                        // Por ID: casi ninguna serie leída tiene marcador.
                                        Some(&thumbnail_path(progress.manga_id)),
                                        HISTORY_COVER,
                                        140,
                                        palette,
                                        lang,
                                        Sense::click(),
                                    );
                                    response
                                }
                                HistoryKind::Local { item, .. } => {
                                    let (rect, response) =
                                        ui.allocate_exact_size(HISTORY_COVER, Sense::click());
                                    if ui.is_rect_visible(rect) {
                                        if !cover_cache.contains(&item.id) {
                                            cover_cache.load(ctx, item);
                                        }
                                        let state = cover_cache.get(&item.id);
                                        let painter = cover_painter(
                                            ui,
                                            rect,
                                            &item.id,
                                            state.is_none(),
                                            palette,
                                        );
                                        match state {
                                            Some(CoverState::Ready(texture)) => {
                                                paint_cover_fill(&painter, texture, rect)
                                            }
                                            Some(CoverState::Failed(error)) => {
                                                paint_cover_placeholder(
                                                    &painter,
                                                    rect,
                                                    palette,
                                                    lang.pick("Sin portada", "No cover"),
                                                );
                                                ui.interact(
                                                    rect,
                                                    ui.make_persistent_id((
                                                        "history_cover_err",
                                                        &item.id,
                                                    )),
                                                    Sense::hover(),
                                                )
                                                .on_hover_text(error);
                                            }
                                            None => {}
                                        }
                                    }
                                    response
                                }
                            };
                            // La portada y el resto de la fila abren el detalle;
                            // solo el botón continúa la lectura.
                            let cover_clicked = cover_response
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked();
                            details_clicked |= cover_clicked;

                            let remaining = ui.available_width().max(140.0);
                            let actions_width = (remaining * 0.30).clamp(182.0, 220.0);
                            let info_width = (remaining - actions_width - 12.0).max(60.0);
                            ui.allocate_ui_with_layout(
                                egui::vec2(info_width, inner_height),
                                Layout::top_down(Align::LEFT),
                                |ui| {
                                    ui.set_width(info_width);
                                    ui.set_height(inner_height);
                                    ui.spacing_mut().item_spacing.y = 3.0;
                                    match &row.kind {
                                        HistoryKind::Remote { progress, .. } => {
                                            let (manga_title, chapter_name) =
                                                split_progress_title(&progress.title);
                                            let title = if manga_title.is_empty() {
                                                lang.pick("Serie remota", "Remote series")
                                                    .to_owned()
                                            } else {
                                                manga_title
                                            };
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(title)
                                                        .font(bold_font(13.5))
                                                        .color(palette.text),
                                                )
                                                .truncate(),
                                            )
                                            .on_hover_text(&progress.title);
                                            if !chapter_name.is_empty() {
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(chapter_name)
                                                            .size(12.5)
                                                            .color(palette.text),
                                                    )
                                                    .truncate(),
                                                );
                                            }
                                            let page = progress
                                                .last_page
                                                .saturating_add(1)
                                                .min(progress.total_pages.max(1));
                                            ui.add_space(2.0);
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(format!(
                                                        "{} {}/{} · {}",
                                                        lang.pick("Página", "Page"),
                                                        page,
                                                        progress.total_pages.max(1),
                                                        row.updated_at.format("%d/%m %H:%M")
                                                    ))
                                                    .size(11.5)
                                                    .color(palette.muted),
                                                )
                                                .truncate(),
                                            );
                                            ui.add_space(4.0);
                                            let fraction =
                                                page as f32 / progress.total_pages.max(1) as f32;
                                            progress_bar(
                                                ui,
                                                fraction,
                                                info_width.min(220.0),
                                                palette,
                                            );
                                        }
                                        HistoryKind::Local { item, series } => {
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(
                                                        series.as_ref().unwrap_or(&item.title),
                                                    )
                                                    .font(bold_font(13.5))
                                                    .color(palette.text),
                                                )
                                                .truncate(),
                                            )
                                            .on_hover_text(&item.path);
                                            if series.is_some() {
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(&item.title)
                                                            .size(12.5)
                                                            .color(palette.text),
                                                    )
                                                    .truncate(),
                                                );
                                            }
                                            ui.add_space(2.0);
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(format!(
                                                        "{} · {} {}/{} · {}",
                                                        item_type_label(item.item_type, lang),
                                                        page_word(item, lang),
                                                        item.display_page(),
                                                        item.total_pages.max(1),
                                                        row.updated_at.format("%d/%m %H:%M")
                                                    ))
                                                    .size(11.5)
                                                    .color(palette.muted),
                                                )
                                                .truncate(),
                                            );
                                            ui.add_space(6.0);
                                            let fraction = item.fraction();
                                            progress_bar(
                                                ui,
                                                fraction,
                                                info_width.min(220.0),
                                                palette,
                                            );
                                        }
                                    }
                                },
                            );

                            let action_label = match &row.kind {
                                HistoryKind::Remote { .. } => lang.pick("Continuar", "Continue"),
                                HistoryKind::Local { item, .. } if item.started() => {
                                    lang.pick("Continuar", "Continue")
                                }
                                HistoryKind::Local { .. } => lang.pick("Leer", "Read"),
                            };
                            ui.allocate_ui_with_layout(
                                egui::vec2(actions_width, inner_height),
                                Layout::right_to_left(Align::Center),
                                |ui| {
                                    ui.set_width(actions_width);
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    if ui
                                        .add(quiet_button(lang.pick("Quitar", "Remove"), palette))
                                        .on_hover_text(lang.pick(
                                            "Eliminar esta entrada del historial",
                                            "Remove this entry from history",
                                        ))
                                        .clicked()
                                    {
                                        remove_clicked = true;
                                    }
                                    if ui
                                        .add_sized(
                                            [106.0, 28.0],
                                            compact_button(action_label, palette),
                                        )
                                        .clicked()
                                    {
                                        continue_clicked = true;
                                    }
                                },
                            );
                        });
                    });

                if remove_clicked {
                    match &row.kind {
                        HistoryKind::Remote { progress, .. } => {
                            *remove_history = Some(HistoryRemoval::Remote {
                                server: progress.server.clone(),
                                manga_id: progress.manga_id,
                            });
                        }
                        HistoryKind::Local { item, .. } => {
                            *remove_history = Some(HistoryRemoval::Local {
                                item_id: item.id.clone(),
                            });
                        }
                    }
                } else if continue_clicked {
                    match &row.kind {
                        HistoryKind::Remote { progress, .. } => {
                            *remote_action = Some(LibraryRemoteAction::Resume(progress.clone()));
                        }
                        HistoryKind::Local { item, .. } => {
                            *open_local = Some(item.id.clone());
                        }
                    }
                } else if details_clicked {
                    match &row.kind {
                        HistoryKind::Remote { progress, .. } => {
                            *remote_action = Some(history_detail(library, progress));
                        }
                        HistoryKind::Local { item, .. } => {
                            *open_detail = Some(item.id.clone());
                        }
                    }
                }
            }
        });
}

/// Si este frame se pidió ir atrás o adelante.
fn history_request(input: &mut egui::InputState) -> (bool, bool) {
    let alt = egui::Modifiers::ALT;
    // Al apretar, no al soltar: un «clic» se cancela si el mouse se mueve unos
    // píxeles, y con el pulgar en el botón lateral se mueve seguido.
    let side = |button| input.pointer.button_pressed(button);
    let mouse = (
        side(egui::PointerButton::Extra1),
        side(egui::PointerButton::Extra2),
    );
    (
        input.consume_key(alt, egui::Key::ArrowLeft) | mouse.0,
        input.consume_key(alt, egui::Key::ArrowRight) | mouse.1,
    )
}

fn split_progress_title(title: &str) -> (String, String) {
    if let Some((manga, chapter)) = title.split_once(" — ") {
        (manga.trim().to_owned(), chapter.trim().to_owned())
    } else {
        (title.trim().to_owned(), String::new())
    }
}

fn status_label(status: &str, lang: Language) -> String {
    match status.trim().to_ascii_uppercase().as_str() {
        "ONGOING" => lang.pick("En curso", "Ongoing").to_owned(),
        "COMPLETED" | "PUBLISHING_FINISHED" => lang.pick("Finalizado", "Completed").to_owned(),
        "LICENSED" => lang.pick("Licenciado", "Licensed").to_owned(),
        "CANCELLED" => lang.pick("Cancelado", "Cancelled").to_owned(),
        "ON_HIATUS" => lang.pick("En pausa", "On hiatus").to_owned(),
        _ => lang.pick("Sin estado", "No status").to_owned(),
    }
}

/// Detalle de una serie marcada, con los metadatos guardados en el marcador.
fn open_bookmark(bookmark: &RemoteBookmark) -> LibraryRemoteAction {
    let summary = MangaSummary {
        id: bookmark.manga_id,
        title: bookmark.title.clone(),
        thumbnail_url: bookmark.thumbnail_url.clone(),
        author: bookmark.author.clone(),
        artist: None,
        description: bookmark.description.clone(),
        genre: bookmark.genre.clone(),
        status: bookmark.status.clone(),
        source_id: bookmark.source_id,
    };
    LibraryRemoteAction::OpenDetail(bookmark.server.clone(), summary)
}

/// Detalle de una serie del historial. Sin marcador se abre con el ID y el
/// título; Suwayomi completa el resto al cargar.
fn history_detail(library: &LibraryData, progress: &RemoteProgress) -> LibraryRemoteAction {
    if let Some(bookmark) = library
        .remote_bookmarks
        .iter()
        .find(|b| b.server == progress.server && b.manga_id == progress.manga_id)
    {
        return open_bookmark(bookmark);
    }
    let summary = MangaSummary {
        id: progress.manga_id,
        title: split_progress_title(&progress.title).0,
        thumbnail_url: Some(thumbnail_path(progress.manga_id)),
        author: None,
        artist: None,
        description: None,
        genre: Vec::new(),
        status: String::new(),
        source_id: None,
    };
    LibraryRemoteAction::OpenDetail(progress.server.clone(), summary)
}

/// Detalle de un título local: portada, datos, progreso y los capítulos de su
/// carpeta. Devuelve si se pidió volver y qué ítem leer.
fn show_local_detail(
    ui: &mut Ui,
    ctx: &Context,
    cache: &mut CoverCache,
    item: &LibraryItem,
    items: &[LibraryItem],
    palette: &Palette,
    lang: Language,
) -> (bool, Option<String>) {
    let mut read = None;
    let back = ui
        .add(secondary_button(
            lang.pick("Volver a Biblioteca", "Back to Library"),
            palette,
        ))
        .clicked();
    ui.add_space(10.0);

    let page_label = |item: &LibraryItem| {
        format!(
            "{} {}/{}",
            page_word(item, lang),
            item.display_page(),
            item.total_pages.max(1)
        )
    };
    ScrollArea::vertical()
        .id_salt(("koma_local_detail", &item.id))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                let (rect, _) = ui.allocate_exact_size(cover_size(180.0), Sense::hover());
                if !cache.contains(&item.id) {
                    cache.load(ctx, item);
                }
                let state = cache.get(&item.id);
                let painter = cover_painter(ui, rect, &item.id, state.is_none(), palette);
                match state {
                    Some(CoverState::Ready(texture)) => paint_cover_fill(&painter, texture, rect),
                    Some(CoverState::Failed(_)) => paint_cover_placeholder(
                        &painter,
                        rect,
                        palette,
                        lang.pick("Sin portada", "No cover"),
                    ),
                    None => {}
                }
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 8.0;
                    ui.label(
                        RichText::new(&item.title)
                            .font(bold_font(20.0))
                            .color(palette.text),
                    );
                    if let Some(author) = &item.author {
                        ui.label(RichText::new(author).color(palette.text));
                    }
                    crate::ui::widgets::chip(ui, item_type_label(item.item_type, lang), palette);
                    ui.label(RichText::new(page_label(item)).color(palette.muted));
                    let fraction = item.fraction();
                    progress_bar(ui, fraction, 220.0, palette);
                    ui.label(RichText::new(&item.path).size(11.5).color(palette.muted));
                    let label = if item.started() {
                        lang.pick("Continuar leyendo", "Continue reading")
                    } else {
                        lang.pick("Leer", "Read")
                    };
                    if primary_button_sized(ui, label, Some(176.0), palette).clicked() {
                        read = Some(item.id.clone());
                    }
                });
            });

            let siblings = series_siblings(items, item);
            if siblings.len() > 1 {
                ui.add_space(18.0);
                ui.label(
                    RichText::new(format!(
                        "{} ({})",
                        lang.pick("En la misma carpeta", "In the same folder"),
                        siblings.len()
                    ))
                    .font(bold_font(14.0))
                    .color(palette.text),
                );
                ui.add_space(6.0);
                for other in &siblings {
                    let text = format!("{}  ({})", other.title, page_label(other));
                    let row = egui::Button::selectable(other.id == item.id, text)
                        .min_size(egui::vec2(ui.available_width(), 32.0))
                        .truncate();
                    if ui.add(row).clicked() {
                        read = Some(other.id.clone());
                    }
                }
            }
        });
    (back, read)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn side_buttons_navigate_even_if_the_mouse_moves_while_pressed() {
        use egui::{Event, PointerButton, pos2};
        for (button, expected) in [
            (PointerButton::Extra1, (true, false)),
            (PointerButton::Extra2, (false, true)),
        ] {
            let ctx = Context::default();
            let press = |pos, pressed| Event::PointerButton {
                pos,
                button,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            let start = pos2(10.0, 10.0);
            let mut asked = Vec::new();
            for events in [
                vec![Event::PointerMoved(start), press(start, true)],
                vec![Event::PointerMoved(pos2(60.0, 10.0))],
                vec![press(pos2(60.0, 10.0), false)],
            ] {
                let input = egui::RawInput {
                    events,
                    ..egui::RawInput::default()
                };
                let mut output = ctx.run_ui(input, |ui| {
                    asked.push(ui.ctx().input_mut(history_request));
                });
                output.textures_delta.clear();
            }
            assert_eq!(asked, [expected, (false, false), (false, false)]);
        }
    }
}
