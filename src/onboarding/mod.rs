//! Primera apertura: saludo, idioma, tema, acento, carpeta, repositorio de
//! extensiones (opcional) y primera lectura. Lo que toca disco o red lo resuelve la app
//! a partir de la [`Action`] devuelta.

mod backdrop;

use eframe::egui::{
    self, Align, Align2, Color32, CursorIcon, Layout, Rect, Response, RichText, ScrollArea, Sense,
    Shape, Stroke, StrokeKind, Ui, UiBuilder, Vec2, WidgetInfo, pos2, vec2,
};

use crate::core::library::is_book_path;
use crate::core::models::LibraryItem;
use crate::core::settings::{AccentColor, AppSettings, Language, ThemePreference};
use crate::repos::store::validate_repo_url;
use crate::repos::suwayomi::ConnectionStatus;
use crate::ui::Palette;
use crate::ui::text::{bold_font, title_font};
use crate::ui::theme::{RADIUS_CARD, RADIUS_COVER};
use crate::ui::widgets::{primary_button_sized, quiet_button, secondary_button, text_input};
use crate::ui::window::{drag_area, window_buttons};
use backdrop::{Backdrop, Scene};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Step {
    #[default]
    Hello,
    Language,
    Theme,
    Accent,
    Folder,
    Repo,
    End,
}

const NUMBERED: [Step; 5] = [
    Step::Language,
    Step::Theme,
    Step::Accent,
    Step::Folder,
    Step::Repo,
];

/// Lo que encontró la carpeta o el archivo elegido.
#[derive(Debug, Default)]
pub struct Found {
    pub ids: Vec<String>,
    /// Primer aviso de algo que se omitió.
    pub warning: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepoPhase {
    Pick,
    Adding,
    Offline,
    Done,
}

/// En qué está el agregado del repositorio pegado.
pub fn repo_phase(
    asked: bool,
    added: bool,
    tried: bool,
    busy: bool,
    status: &ConnectionStatus,
) -> RepoPhase {
    match status {
        _ if !asked => RepoPhase::Pick,
        _ if added => RepoPhase::Done,
        ConnectionStatus::Starting | ConnectionStatus::Checking => RepoPhase::Adding,
        ConnectionStatus::Connected { .. } if busy || !tried => RepoPhase::Adding,
        _ => RepoPhase::Offline,
    }
}

pub enum Action {
    None,
    PickFolder,
    PickFile,
    /// Terminó y quiere leer este título.
    Open(String),
    Finish,
    /// Volver a intentar agregar el repositorio pendiente.
    Retry,
}

#[derive(Default)]
pub struct Onboarding {
    pub step: Step,
    /// Se volvió a abrir desde Ajustes: se puede cancelar.
    pub again: bool,
    pub found: Option<Found>,
    /// Nombre de la carpeta elegida cuando no tenía nada legible.
    pub nothing: Option<String>,
    /// Dirección de repositorio que se está escribiendo.
    url: String,
    bad_url: bool,
    /// Se pidió agregar el repositorio pegado.
    pub asked: bool,
    /// Ya se mandó al menos un intento desde que se pidió.
    pub tried: bool,
    reduced: bool,
    born: Option<f64>,
    entered: Option<f64>,
    backdrop: Backdrop,
}

/// Lo que las pantallas necesitan de la app.
pub struct View<'a> {
    pub settings: &'a mut AppSettings,
    pub palette: Palette,
    pub status: &'a ConnectionStatus,
    pub startup_detail: Option<&'a str>,
    pub added: bool,
    pub busy: bool,
    pub items: &'a [LibraryItem],
    /// Pinta la portada de un título dentro del rectángulo.
    pub cover: &'a mut dyn FnMut(&mut Ui, Rect, &LibraryItem),
}

impl Onboarding {
    pub fn new(reduced: bool) -> Self {
        Self {
            reduced,
            ..Self::default()
        }
    }

    /// Vuelve a empezar desde Ajustes.
    pub fn restart(&mut self, reduced: bool) {
        *self = Self {
            again: true,
            ..Self::new(reduced)
        };
    }

    fn go(&mut self, step: Step) {
        self.step = step;
        self.entered = None;
        if step == Step::Hello {
            self.born = None;
        }
    }

    pub fn show(&mut self, ui: &mut Ui, mut view: View<'_>) -> Action {
        let ctx = ui.ctx().clone();
        let palette = view.palette;
        let rect = ui.max_rect();
        let (now, dt) = ctx.input(|input| (input.time, input.stable_dt.min(0.05)));
        let born = *self.born.get_or_insert(now);
        let entered = *self.entered.get_or_insert(now);
        let size = match self.step {
            Step::Hello => vec2(640.0, 460.0),
            Step::Folder => vec2(640.0, 560.0),
            Step::End => vec2(880.0, 560.0),
            _ => vec2(640.0, 540.0),
        };
        let lit: &'static [usize] = match self.step {
            Step::Hello => &[1, 6],
            Step::Language => &[2],
            Step::Theme => &[3],
            Step::Accent => &[0, 3, 5, 8],
            Step::Folder => &[5],
            Step::Repo => &[7],
            Step::End => &[2, 4, 7],
        };
        let animating = self.backdrop.paint(
            ui.painter(),
            rect,
            &palette,
            &Scene {
                shape: self.step as usize,
                size,
                lit,
                mouse: ctx.pointer_hover_pos(),
                age: (now - born) as f32,
                dt,
                still: self.reduced,
            },
        );
        if animating {
            ctx.request_repaint();
        }

        let top = Rect::from_min_size(rect.min, vec2(rect.width(), 40.0));
        drag_area(ui, top);
        let lang = view.settings.language;
        ui.scope_builder(
            UiBuilder::new()
                .max_rect(top.shrink(8.0))
                .layout(Layout::right_to_left(Align::Center)),
            |ui| window_buttons(ui, &palette, lang),
        );

        let body = Rect::from_center_size(
            rect.center(),
            vec2(
                size.x.min(rect.width() - 48.0),
                size.y.min(rect.height() - 72.0),
            ),
        );
        let fade = if self.reduced {
            1.0
        } else {
            ((now - entered) / 0.3).clamp(0.0, 1.0) as f32
        };
        if fade < 1.0 {
            ctx.request_repaint();
        }

        let mut action = Action::None;
        ui.scope_builder(UiBuilder::new().max_rect(body), |ui| match self.step {
            Step::Hello => self.hello(ui, &view, now - born, &mut action),
            step => {
                let numbered = NUMBERED.contains(&step);
                if numbered {
                    self.progress(ui, &view);
                }
                let height = (body.bottom() - ui.cursor().top() - 56.0).max(0.0);
                ui.allocate_ui(vec2(body.width(), height), |ui| {
                    ui.set_min_height(height);
                    ScrollArea::vertical()
                        .id_salt(("koma_onboarding", step as u8))
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.multiply_opacity(fade);
                            ui.add_space(16.0 + 10.0 * (1.0 - fade));
                            margin(ui, |ui| match step {
                                Step::Language => language(ui, &mut view),
                                Step::Theme => theme(ui, &mut view),
                                Step::Accent => accent(ui, &mut view),
                                Step::Folder => self.folder(ui, &mut view, &mut action),
                                Step::Repo => self.repository(ui, &view),
                                _ => end(ui, &mut view, &mut action),
                            });
                        });
                });
                ui.add_space(14.0);
                margin(ui, |ui| self.footer(ui, &mut view, &mut action));
            }
        });
        action
    }

    fn hello(&mut self, ui: &mut Ui, view: &View<'_>, age: f64, action: &mut Action) {
        let palette = view.palette;
        let lang = view.settings.language;
        let still = self.reduced;
        let height = ui.available_height();
        ui.vertical_centered(|ui| {
            ui.add_space(((height - 340.0) / 2.0).max(0.0));
            let (mark, _) = ui.allocate_exact_size(vec2(76.0, 76.0), Sense::hover());
            // La marca entra en tres piezas: el lomo de arriba, las solapas y el
            // acento desde la derecha.
            let slide = |delay: f64| {
                if still {
                    0.0
                } else {
                    let t = ((age - delay) / 0.6).clamp(0.0, 1.0) as f32;
                    (1.0 - t).powi(3)
                }
            };
            logo(
                ui,
                mark,
                &palette,
                [
                    vec2(0.0, -26.0 * slide(0.0)),
                    vec2(26.0 * slide(0.12), 0.0),
                    vec2(26.0 * slide(0.3), 0.0),
                ],
            );
            ui.add_space(14.0);

            // El saludo alterna los dos idiomas de Koma.
            const EVERY: f64 = 2.6;
            let turn = if still { 0 } else { (age / EVERY) as u64 };
            let word = if turn.is_multiple_of(2) {
                "Hola"
            } else {
                "Hello"
            };
            let font = title_font((ui.ctx().content_rect().width() * 0.12).clamp(84.0, 136.0));
            let (line, response) = ui
                .allocate_exact_size(vec2(ui.available_width(), font.size * 1.25), Sense::hover());
            response.widget_info(|| WidgetInfo::labeled(egui::Role::Label, true, "Hola"));
            let into = if still {
                1.0
            } else {
                age - turn as f64 * EVERY
            };
            let wipe = (into / 0.5).clamp(0.0, 1.0) as f32;
            let galley = ui
                .painter()
                .layout_no_wrap(word.to_owned(), font, palette.text);
            let at = line.center() - galley.size() / 2.0;
            let shown = Rect::from_min_size(
                at - vec2(10.0, 10.0),
                vec2((galley.size().x + 20.0) * wipe, galley.size().y + 20.0),
            );
            ui.painter()
                .with_clip_rect(shown)
                .galley(at, galley, palette.text);
            if !still {
                let next = if wipe < 1.0 { 0.0 } else { EVERY - into };
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_secs_f64(next.max(0.0)));
                if age < 1.0 {
                    ui.ctx().request_repaint();
                }
            }

            ui.add_space(4.0);
            ui.label(
                RichText::new(lang.pick(
                    "Todas tus lecturas, en un solo lugar.",
                    "Everything you read, in one place.",
                ))
                .size(18.0)
                .color(palette.text_soft),
            );
            ui.add_space(28.0);
            let width = if self.again { 232.0 } else { 140.0 };
            ui.allocate_ui(vec2(width, 34.0), |ui| {
                ui.horizontal(|ui| {
                    let start = lang.pick("Empezar", "Get started");
                    if primary_button_sized(ui, start, Some(140.0), &palette).clicked() {
                        self.go(Step::Language);
                    }
                    if self.again
                        && ui
                            .add(quiet_button(lang.pick("Cancelar", "Cancel"), &palette))
                            .clicked()
                    {
                        *action = Action::Finish;
                    }
                });
            });
        });
    }

    fn progress(&mut self, ui: &mut Ui, view: &View<'_>) {
        let palette = view.palette;
        let lang = view.settings.language;
        let at = NUMBERED.iter().position(|s| *s == self.step).unwrap_or(0);
        ui.add_space(24.0);
        margin(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let each = (ui.available_width() - 56.0) / NUMBERED.len() as f32 - 4.0;
                for (i, step) in NUMBERED.into_iter().enumerate() {
                    let sense = if i < at {
                        Sense::click()
                    } else {
                        Sense::hover()
                    };
                    let (rect, response) = ui.allocate_exact_size(vec2(each, 20.0), sense);
                    let (tall, fill) = match i.cmp(&at) {
                        std::cmp::Ordering::Less => (8.0, palette.accent.gamma_multiply(0.55)),
                        std::cmp::Ordering::Equal => (14.0, palette.accent),
                        std::cmp::Ordering::Greater => (8.0, palette.selected),
                    };
                    ui.painter().rect_filled(
                        Rect::from_center_size(rect.center(), vec2(each, tall)),
                        3.0,
                        fill,
                    );
                    let label = format!("{} {}", lang.pick("Paso", "Step"), i + 1);
                    response.widget_info(|| {
                        WidgetInfo::labeled(egui::Role::Button, i < at, label.clone())
                    });
                    if i < at {
                        focus_ring(ui, &response, &palette);
                        if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                            self.go(step);
                        }
                    }
                }
                ui.add_space(10.0);
                ui.label(
                    RichText::new(format!("{} / {}", at + 1, NUMBERED.len()))
                        .color(palette.text_soft),
                );
            });
        });
    }

    fn folder(&mut self, ui: &mut Ui, view: &mut View<'_>, action: &mut Action) {
        let palette = view.palette;
        let lang = view.settings.language;
        if let Some(found) = &self.found {
            let items: Vec<&LibraryItem> = found
                .ids
                .iter()
                .filter_map(|id| view.items.iter().find(|item| &item.id == id))
                .collect();
            let books = items
                .iter()
                .filter(|item| is_book_path(std::path::Path::new(&item.path)))
                .count();
            let comics = items.len() - books;
            if let [only] = items.as_slice() {
                heading(
                    ui,
                    &palette,
                    lang.pick("Tu primera lectura", "Your first title"),
                    &match lang {
                        Language::Es => format!("«{}» ya está en tu Biblioteca.", only.title),
                        Language::En => format!("“{}” is in your Library.", only.title),
                    },
                );
            } else {
                let (title, detail) = match lang {
                    Language::Es => (
                        format!("Koma encontró {} lecturas", items.len()),
                        format!(
                            "Hay {} y {comics} de manga o manhwa.",
                            plural(books, "libro", "libros")
                        ),
                    ),
                    Language::En => (
                        format!("{} titles found", items.len()),
                        format!(
                            "{} and {comics} manga or manhwa.",
                            plural(books, "book", "books")
                        ),
                    ),
                };
                heading(ui, &palette, &title, &detail);
            }
            let each = (ui.available_width() - 6.0 * 8.0) / 7.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                for item in items.iter().take(7) {
                    let (rect, _) = ui.allocate_exact_size(vec2(each, each * 1.5), Sense::hover());
                    (view.cover)(ui, rect, item);
                }
            });
            if let Some(warning) = &found.warning {
                ui.add_space(16.0);
                ui.horizontal(|ui| {
                    warn_icon(ui, palette.warn);
                    ui.add(
                        egui::Label::new(RichText::new(warning).color(palette.text_soft)).wrap(),
                    );
                });
            }
            return;
        }

        heading(
            ui,
            &palette,
            lang.pick("¿Dónde están tus lecturas?", "Where are your books?"),
            lang.pick(
                "Koma arma tu biblioteca con esa carpeta y sus subcarpetas. Tus archivos quedan donde están.",
                "Koma builds your library from that folder and its subfolders. Your files stay where they are.",
            ),
        );
        if let Some(name) = &self.nothing {
            egui::Frame::new()
                .fill(palette.card_bg)
                .stroke(Stroke::new(1.0, palette.border))
                .corner_radius(RADIUS_CARD)
                .inner_margin(egui::Margin::symmetric(16, 12))
                .show(ui, |ui| {
                    ui.horizontal_top(|ui| {
                        warn_icon(ui, palette.warn);
                        ui.vertical(|ui| {
                            let title = match lang {
                                Language::Es => {
                                    format!("En «{name}» no hay nada que Koma pueda leer")
                                }
                                Language::En => format!("Koma found nothing to read in “{name}”"),
                            };
                            ui.label(RichText::new(title).strong());
                            ui.label(
                                RichText::new(lang.pick(
                                    "Elegí otra, con imágenes o archivos .cbz, .cbr, .pdf o .epub.",
                                    "Choose another one, with images or .cbz, .cbr, .pdf or .epub files.",
                                ))
                                .color(palette.text_soft),
                            );
                        });
                    });
                });
            ui.add_space(18.0);
        }
        ui.horizontal(|ui| {
            let choose = if self.nothing.is_some() {
                lang.pick("Elegir otra carpeta", "Choose another folder")
            } else {
                lang.pick("Elegir carpeta", "Choose folder")
            };
            if primary_button_sized(ui, choose, Some(140.0), &palette).clicked() {
                *action = Action::PickFolder;
            }
            if ui
                .add(secondary_button(
                    lang.pick("Abrir archivo", "Open file"),
                    &palette,
                ))
                .clicked()
            {
                *action = Action::PickFile;
            }
        });
        ui.add_space(10.0);
        ui.label(
            RichText::new(lang.pick(
                "También podés soltar una carpeta o un archivo en la ventana.",
                "You can also drop a folder or a file on the window.",
            ))
            .color(palette.muted),
        );
        ui.add_space(12.0);
        ui.separator();
        ui.add_space(8.0);
        egui::Grid::new("koma_onboarding_formats")
            .spacing(vec2(20.0, 6.0))
            .show(ui, |ui| {
                ui.label(RichText::new(lang.pick("Libros", "Books")).color(palette.muted));
                ui.label("EPUB, PDF");
                ui.end_row();
                ui.label(RichText::new("Manga, manhwa").color(palette.muted));
                ui.label(lang.pick(
                    "CBZ, CBR o carpetas con imágenes JPG, PNG o WebP",
                    "CBZ, CBR, or folders with JPG, PNG or WebP images",
                ));
                ui.end_row();
            });
        if ui.ctx().input(|input| !input.raw.hovered_files.is_empty()) {
            ui.ctx().debug_painter().rect_stroke(
                ui.ctx().content_rect().shrink(10.0),
                RADIUS_CARD,
                Stroke::new(3.0, palette.accent),
                StrokeKind::Inside,
            );
        }
    }

    fn repo_phase(&self, view: &View<'_>) -> RepoPhase {
        repo_phase(self.asked, view.added, self.tried, view.busy, view.status)
    }

    fn repository(&mut self, ui: &mut Ui, view: &View<'_>) {
        let palette = view.palette;
        let lang = view.settings.language;
        let phase = self.repo_phase(view);
        if phase == RepoPhase::Pick {
            heading(
                ui,
                &palette,
                lang.pick("¿Leés series en línea?", "Do you read series online?"),
                lang.pick(
                    "Es opcional. Si tenés la dirección de un repositorio de extensiones, pegala acá.",
                    "It is optional. If you have the address of an extension repository, paste it here.",
                ),
            );
            let width = ui.available_width();
            if ui
                .add(text_input(&mut self.url, "https://…/index.pb").desired_width(width))
                .changed()
            {
                self.bad_url = false;
            }
            if self.bad_url {
                ui.label(
                    RichText::new(lang.pick(
                        "Esa dirección no sirve: tiene que empezar con http:// o https://, sin espacios.",
                        "That address does not work: it must start with http:// or https://, without spaces.",
                    ))
                    .color(palette.warn),
                );
            }
            ui.add_space(8.0);
            ui.label(
                RichText::new(lang.pick(
                    "La primera vez, Koma descarga lo que hace falta para leer en línea, hasta 240 MB. Podés hacerlo después en Ajustes.",
                    "The first time, Koma downloads what it needs for reading online, up to 240 MB. You can do this later in Settings.",
                ))
                .color(palette.muted),
            );
            return;
        }

        // Sin servidor el problema no es internet: se dice lo que pasó.
        let server_down = phase == RepoPhase::Offline && !view.status.is_connected();
        let (title, detail) = match (phase, lang) {
            (RepoPhase::Adding, Language::Es) => (
                "Agregando el repositorio".to_owned(),
                "Koma descarga la lista de extensiones.".to_owned(),
            ),
            (RepoPhase::Adding, Language::En) => (
                "Adding the repository".to_owned(),
                "Koma is downloading the extension list.".to_owned(),
            ),
            (RepoPhase::Done, Language::Es) => (
                "El repositorio quedó agregado".to_owned(),
                "Las extensiones se instalan desde la pestaña Extensiones.".to_owned(),
            ),
            (RepoPhase::Done, Language::En) => (
                "The repository was added".to_owned(),
                "Install extensions from the Extensions tab.".to_owned(),
            ),
            (_, Language::Es) if server_down => (
                "Suwayomi no responde".to_owned(),
                "El repositorio queda pendiente hasta que arranque. Reintentá.".to_owned(),
            ),
            (_, Language::En) if server_down => (
                "Suwayomi is not responding".to_owned(),
                "The repository stays pending until it starts. Retry.".to_owned(),
            ),
            (_, Language::Es) => (
                "No se pudo agregar".to_owned(),
                "Koma no pudo descargar la lista. Revisá la dirección y tu internet.".to_owned(),
            ),
            (_, Language::En) => (
                "Could not add it".to_owned(),
                "Koma could not download the list. Check the address and your internet.".to_owned(),
            ),
        };
        heading(ui, &palette, &title, &detail);

        let engine = match view.status {
            ConnectionStatus::Connected { .. } => {
                (lang.pick("En marcha", "Running").to_owned(), palette.ok)
            }
            ConnectionStatus::Starting | ConnectionStatus::Checking => (
                view.startup_detail
                    .unwrap_or(lang.pick("Arrancando…", "Starting…"))
                    .to_owned(),
                palette.muted,
            ),
            ConnectionStatus::Disabled => (
                lang.pick("Desactivado en Ajustes", "Disabled in Settings")
                    .to_owned(),
                palette.warn,
            ),
            ConnectionStatus::Disconnected(error) | ConnectionStatus::Error(error) => {
                (error.clone(), palette.warn)
            }
        };
        status_row(ui, &palette, "Suwayomi", &engine.0, engine.1);
        let (state, color) = match phase {
            RepoPhase::Done => (lang.pick("Agregado", "Added"), palette.ok),
            RepoPhase::Offline => (lang.pick("Pendiente", "Pending"), palette.warn),
            _ => (lang.pick("Agregando…", "Adding…"), palette.muted),
        };
        status_row(
            ui,
            &palette,
            lang.pick("Repositorio", "Repository"),
            state,
            color,
        );
        if phase != RepoPhase::Done {
            ui.add_space(14.0);
            ui.label(
                RichText::new(lang.pick(
                    "Si seguís sin agregarlo, Koma lo agrega cuando vuelva internet.",
                    "If you continue without it, Koma adds it once you are back online.",
                ))
                .color(palette.muted),
            );
        }
    }

    fn footer(&mut self, ui: &mut Ui, view: &mut View<'_>, action: &mut Action) {
        let palette = view.palette;
        let lang = view.settings.language;
        let phase = self.repo_phase(view);
        ui.horizontal(|ui| {
            if self.step != Step::End
                && ui
                    .add(quiet_button(lang.pick("Volver", "Back"), &palette))
                    .clicked()
            {
                match self.step {
                    Step::Folder if self.found.is_some() => self.found = None,
                    Step::Repo if phase != RepoPhase::Pick => {
                        self.asked = false;
                        view.settings.pending_repository = None;
                    }
                    Step::Language => self.go(Step::Hello),
                    Step::Theme => self.go(Step::Language),
                    Step::Accent => self.go(Step::Theme),
                    Step::Folder => self.go(Step::Accent),
                    _ => self.go(Step::Folder),
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let next = |ui: &mut Ui, label: &str| {
                    primary_button_sized(ui, label, Some(140.0), &palette).clicked()
                };
                let alt =
                    |ui: &mut Ui, label: &str| ui.add(quiet_button(label, &palette)).clicked();
                let forward = lang.pick("Continuar", "Continue");
                match self.step {
                    Step::Language if next(ui, forward) => self.go(Step::Theme),
                    Step::Theme if next(ui, forward) => self.go(Step::Accent),
                    Step::Accent if next(ui, forward) => self.go(Step::Folder),
                    Step::Folder if self.found.is_some() => {
                        if next(ui, forward) {
                            self.go(Step::Repo);
                        }
                        if alt(
                            ui,
                            lang.pick("Elegir otra carpeta", "Choose another folder"),
                        ) {
                            *action = Action::PickFolder;
                        }
                    }
                    Step::Folder if alt(ui, lang.pick("Elegir después", "Choose later")) => {
                        self.nothing = None;
                        self.go(Step::Repo);
                    }
                    Step::Repo => match phase {
                        RepoPhase::Pick if self.url.trim().is_empty() => {
                            if next(ui, lang.pick("Saltear", "Skip")) {
                                self.go(Step::End);
                            }
                        }
                        RepoPhase::Pick => {
                            if next(ui, lang.pick("Agregar", "Add")) {
                                match validate_repo_url(&self.url) {
                                    Ok(url) => {
                                        view.settings.pending_repository = Some(url);
                                        self.asked = true;
                                        self.tried = false;
                                        *action = Action::Retry;
                                    }
                                    Err(_) => self.bad_url = true,
                                }
                            }
                        }
                        RepoPhase::Adding => {
                            // El primer arranque puede bajar el servidor: no se
                            // encierra a nadie mientras tanto.
                            if !view.status.is_connected()
                                && alt(ui, lang.pick("Seguir mientras tanto", "Continue meanwhile"))
                            {
                                self.go(Step::End);
                            }
                        }
                        RepoPhase::Offline => {
                            if next(ui, lang.pick("Reintentar", "Retry")) {
                                self.tried = false;
                                *action = Action::Retry;
                            }
                            if alt(ui, lang.pick("Seguir sin conexión", "Continue offline")) {
                                self.go(Step::End);
                            }
                        }
                        RepoPhase::Done => {
                            if next(ui, forward) {
                                self.go(Step::End);
                            }
                        }
                    },
                    Step::End => {
                        let label = lang.pick("Ir a la Biblioteca", "Go to Library");
                        let clicked = if view.items.is_empty() {
                            next(ui, label)
                        } else {
                            ui.add(secondary_button(label, &palette)).clicked()
                        };
                        if clicked {
                            *action = Action::Finish;
                        }
                    }
                    _ => {}
                }
            });
        });
    }
}

fn plural(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

/// Columna con los márgenes laterales de la caja.
fn margin(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(36, 0))
        .show(ui, content);
}

fn heading(ui: &mut Ui, palette: &Palette, title: &str, detail: &str) {
    ui.label(
        RichText::new(title)
            .font(title_font(32.0))
            .color(palette.text),
    );
    ui.add_space(2.0);
    ui.label(RichText::new(detail).size(15.0).color(palette.text_soft));
    ui.add_space(16.0);
}

fn focus_ring(ui: &Ui, response: &Response, palette: &Palette) {
    if response.has_focus() {
        ui.painter().rect_stroke(
            response.rect.expand(2.0),
            RADIUS_CARD,
            Stroke::new(2.0, palette.accent),
            StrokeKind::Outside,
        );
    }
}

/// Tarjeta elegible: fondo, borde de acento en la elegida y foco visible.
fn card(
    ui: &mut Ui,
    palette: &Palette,
    size: Vec2,
    selected: bool,
    label: &str,
) -> (Rect, Response) {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let fill = if selected || response.hovered() {
        palette.card_hover
    } else {
        palette.card_bg
    };
    let stroke = if selected {
        Stroke::new(2.0, palette.accent)
    } else {
        Stroke::new(1.0, palette.border)
    };
    ui.painter()
        .rect(rect, RADIUS_CARD, fill, stroke, StrokeKind::Inside);
    focus_ring(ui, &response, palette);
    response.widget_info(|| WidgetInfo::selected(egui::Role::RadioButton, true, selected, label));
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    (rect, response)
}

fn option(
    ui: &mut Ui,
    palette: &Palette,
    height: f32,
    selected: bool,
    label: &str,
) -> (Rect, Response) {
    let size = vec2(ui.available_width(), height);
    card(ui, palette, size, selected, label)
}

fn check(ui: &Ui, center: egui::Pos2, color: Color32) {
    ui.painter().add(Shape::line(
        vec![
            center + vec2(-7.0, 0.5),
            center + vec2(-2.5, 5.0),
            center + vec2(7.0, -4.5),
        ],
        Stroke::new(2.0, color),
    ));
}

fn warn_icon(ui: &mut Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(20.0, 18.0), Sense::hover());
    let painter = ui.painter();
    let stroke = Stroke::new(1.6, color);
    painter.add(Shape::closed_line(
        vec![rect.center_top(), rect.right_bottom(), rect.left_bottom()],
        stroke,
    ));
    let c = rect.center();
    painter.line_segment([c + vec2(0.0, -2.0), c + vec2(0.0, 3.0)], stroke);
    painter.circle_filled(c + vec2(0.0, 6.0), 1.0, color);
}

fn status_row(ui: &mut Ui, palette: &Palette, name: &str, state: &str, color: Color32) {
    ui.separator();
    ui.horizontal(|ui| {
        ui.set_min_height(44.0);
        let (dot, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
        ui.painter().circle_filled(dot.center(), 5.0, color);
        ui.label(RichText::new(name).size(15.0));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add(egui::Label::new(RichText::new(state).color(palette.muted)).wrap());
        });
    });
}

/// La marca de Koma sobre una grilla de 24; cada pieza con su desplazamiento.
fn logo(ui: &Ui, rect: Rect, palette: &Palette, shift: [Vec2; 3]) {
    let scale = rect.width() / 24.0;
    let shape = |piece: usize, color: Color32, points: &[(f32, f32)]| {
        let points = points
            .iter()
            .map(|(x, y)| rect.min + vec2(*x, *y) * scale + shift[piece])
            .collect();
        ui.painter()
            .add(Shape::convex_polygon(points, color, Stroke::NONE));
    };
    let ink = palette.text;
    shape(0, ink, &[(2.0, 2.0), (7.9, 2.0), (7.9, 22.0), (2.0, 22.0)]);
    shape(1, ink, &[(9.65, 2.0), (20.6, 2.0), (9.65, 10.85)]);
    shape(1, ink, &[(9.65, 13.15), (20.6, 22.0), (9.65, 22.0)]);
    shape(
        2,
        palette.accent,
        &[(11.1, 12.0), (22.0, 3.15), (22.0, 20.85)],
    );
}

fn language(ui: &mut Ui, view: &mut View<'_>) {
    let palette = view.palette;
    let lang = view.settings.language;
    heading(
        ui,
        &palette,
        lang.pick("¿En qué idioma?", "Which language?"),
        lang.pick(
            "Es el idioma de los menús. Tus lecturas no cambian.",
            "This is the language of the menus. Your books stay as they are.",
        ),
    );
    for option_lang in [Language::Es, Language::En] {
        let selected = option_lang == lang;
        let name = option_lang.native_name();
        let (rect, response) = option(ui, &palette, 66.0, selected, name);
        ui.painter().text(
            pos2(rect.left() + 20.0, rect.center().y),
            Align2::LEFT_CENTER,
            name,
            title_font(22.0),
            palette.text,
        );
        if selected {
            check(
                ui,
                pos2(rect.right() - 30.0, rect.center().y),
                palette.accent,
            );
        }
        if response.clicked() {
            view.settings.language = option_lang;
        }
        ui.add_space(4.0);
    }
}

fn theme(ui: &mut Ui, view: &mut View<'_>) {
    let palette = view.palette;
    let lang = view.settings.language;
    heading(
        ui,
        &palette,
        lang.pick("¿Claro u oscuro?", "Light or dark?"),
        lang.pick(
            "«Sistema» sigue el tema de tu escritorio.",
            "“System” follows your desktop theme.",
        ),
    );
    let width = (ui.available_width() - 24.0) / 3.0;
    let tall = (width - 20.0) * 96.0 / 150.0 + 50.0;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        for choice in [
            ThemePreference::Light,
            ThemePreference::Dark,
            ThemePreference::System,
        ] {
            let selected = view.settings.theme == choice;
            let label = choice.label(lang);
            let (rect, response) = card(ui, &palette, vec2(width, tall), selected, label);
            preview(ui, rect.shrink(10.0), choice, view.settings.accent);
            ui.painter().text(
                pos2(rect.center().x, rect.bottom() - 20.0),
                Align2::CENTER_CENTER,
                label,
                bold_font(14.0),
                palette.text,
            );
            if response.clicked() {
                view.settings.theme = choice;
            }
        }
    });
}

/// Miniatura de la app en ese tema; «Sistema» muestra mitad y mitad.
fn preview(ui: &Ui, rect: Rect, choice: ThemePreference, accent: AccentColor) {
    let scale = rect.width() / 150.0;
    let dark = Palette::for_mode(true).with_accent(accent);
    let light = Palette::for_mode(false).with_accent(accent);
    let base = if choice == ThemePreference::Light {
        light
    } else {
        dark
    };
    let painter = ui.painter();
    let block = |x: f32, y: f32, w: f32, h: f32, color: Color32| {
        painter.rect_filled(
            Rect::from_min_size(rect.min + vec2(x, y) * scale, vec2(w, h) * scale),
            1.0,
            color,
        );
    };
    block(0.0, 0.0, 150.0, 96.0, base.panel_bg);
    block(0.0, 0.0, 34.0, 96.0, base.rail);
    if choice == ThemePreference::System {
        painter.add(Shape::convex_polygon(
            [(92.0, 0.0), (150.0, 0.0), (150.0, 96.0), (60.0, 96.0)]
                .map(|(x, y)| rect.min + vec2(x, y) * scale)
                .to_vec(),
            light.panel_bg,
            Stroke::NONE,
        ));
    }
    let right = if choice == ThemePreference::Dark {
        dark.text
    } else {
        light.text
    };
    block(46.0, 14.0, 40.0, 7.0, base.text.gamma_multiply(0.85));
    let ink = base.text.gamma_multiply(0.28);
    block(46.0, 32.0, 26.0, 39.0, ink);
    block(8.0, 16.0, 18.0, 4.0, ink);
    block(8.0, 28.0, 18.0, 4.0, ink);
    block(79.0, 32.0, 26.0, 39.0, right.gamma_multiply(0.28));
    block(112.0, 32.0, 26.0, 39.0, right.gamma_multiply(0.28));
    block(46.0, 77.0, 26.0, 4.0, base.accent);
}

fn accent(ui: &mut Ui, view: &mut View<'_>) {
    let palette = view.palette;
    let lang = view.settings.language;
    heading(
        ui,
        &palette,
        lang.pick("Elegí tu color", "Pick your color"),
        lang.pick(
            "Marca los botones y tu progreso de lectura.",
            "It marks buttons and your reading progress.",
        ),
    );
    let width = (ui.available_width() - 30.0) / 4.0;
    for row in AccentColor::ALL.chunks(4) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            for &choice in row {
                let selected = view.settings.accent == choice;
                let label = choice.label(lang);
                let (rect, response) = card(ui, &palette, vec2(width, 88.0), selected, label);
                let mark =
                    Rect::from_center_size(rect.center() - vec2(0.0, 12.0), vec2(36.0, 36.0));
                logo(ui, mark, &palette.with_accent(choice), [Vec2::ZERO; 3]);
                ui.painter().text(
                    pos2(rect.center().x, rect.bottom() - 18.0),
                    Align2::CENTER_CENTER,
                    label,
                    egui::FontId::proportional(14.0),
                    palette.text,
                );
                if response.clicked() {
                    view.settings.accent = choice;
                }
            }
        });
        ui.add_space(4.0);
    }
}

/// Última pantalla: portadas para empezar a leer.
fn end(ui: &mut Ui, view: &mut View<'_>, action: &mut Action) {
    let palette = view.palette;
    let lang = view.settings.language;
    if view.items.is_empty() {
        heading(
            ui,
            &palette,
            lang.pick("Koma está listo", "Koma is ready"),
            lang.pick(
                "Tu Biblioteca está vacía. Sumá una carpeta cuando quieras.",
                "Your Library is empty. Add a folder whenever you like.",
            ),
        );
        return;
    }
    heading(
        ui,
        &palette,
        lang.pick("¿Con cuál empezás?", "What will you read first?"),
        lang.pick(
            "Koma está listo. Elegí una portada para empezar a leer.",
            "Koma is ready. Pick a cover to start reading.",
        ),
    );
    let width = (ui.available_width() - 4.0 * 16.0) / 5.0;
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 16.0;
        for item in view.items.iter().take(5) {
            ui.vertical(|ui| {
                ui.set_width(width);
                let (rect, response) =
                    ui.allocate_exact_size(vec2(width, width * 1.5), Sense::click());
                (view.cover)(ui, rect, item);
                let read = lang.pick("Leer", "Read");
                if response.hovered() || response.has_focus() {
                    let pill = Rect::from_min_max(
                        rect.left_bottom() + vec2(8.0, -40.0),
                        rect.right_bottom() - vec2(8.0, 8.0),
                    );
                    ui.painter().rect_filled(pill, RADIUS_COVER, palette.accent);
                    ui.painter().text(
                        pill.center(),
                        Align2::CENTER_CENTER,
                        read,
                        bold_font(14.0),
                        palette.on_accent,
                    );
                }
                focus_ring(ui, &response, &palette);
                response.widget_info(|| {
                    WidgetInfo::labeled(egui::Role::Button, true, format!("{read} {}", item.title))
                });
                if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    *action = Action::Open(item.id.clone());
                }
                ui.add_space(8.0);
                ui.add(egui::Label::new(RichText::new(&item.title)).truncate());
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repository_step_follows_the_server() {
        let up = ConnectionStatus::Connected {
            name: "Suwayomi".into(),
            version: "2.4".into(),
        };
        let down = ConnectionStatus::Error("sin Java".into());
        let starting = ConnectionStatus::Starting;
        assert_eq!(repo_phase(false, true, true, false, &up), RepoPhase::Pick);
        assert_eq!(
            repo_phase(true, false, false, false, &starting),
            RepoPhase::Adding
        );
        assert_eq!(repo_phase(true, false, true, true, &up), RepoPhase::Adding);
        assert_eq!(
            repo_phase(true, false, true, false, &up),
            RepoPhase::Offline
        );
        assert_eq!(
            repo_phase(true, false, false, false, &down),
            RepoPhase::Offline
        );
        assert_eq!(repo_phase(true, true, true, false, &down), RepoPhase::Done);
    }

    /// Lo que pinta el saludo ya quieto y 60 ms después de mover el mouse a una
    /// viñeta, y si en ese momento pide otro cuadro.
    fn hello_with_the_mouse(reduced: bool) -> (Vec<egui::epaint::ClippedShape>, bool) {
        let ctx = egui::Context::default();
        let mut onboarding = Onboarding::new(reduced);
        let mut settings = AppSettings::default();
        let status = ConnectionStatus::Starting;
        let mut shapes = Vec::new();
        let mut moving = false;
        // La entrada dura 1,5 s y el saludo cambia a los 2,6.
        for frame in 0..=128 {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1180.0, 800.0))),
                time: Some(f64::from(frame) / 60.0),
                events: (frame == 125)
                    .then(|| egui::Event::PointerMoved(pos2(90.0, 250.0)))
                    .into_iter()
                    .collect(),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                let view = View {
                    settings: &mut settings,
                    palette: Palette::for_mode(true),
                    status: &status,
                    startup_detail: None,
                    added: false,
                    busy: false,
                    items: &[],
                    cover: &mut |_, _, _| {},
                };
                onboarding.show(ui, view);
            });
            output.textures_delta.clear();
            if frame == 124 {
                shapes = output.shapes;
            } else if frame == 128 {
                moving = output
                    .viewport_output
                    .values()
                    .any(|viewport| viewport.repaint_delay.is_zero());
                let before = std::mem::replace(&mut shapes, output.shapes);
                shapes.retain(|shape| !before.contains(shape));
            }
        }
        (shapes, moving)
    }

    #[test]
    fn backdrop_follows_the_mouse_unless_motion_is_reduced() {
        let (changed, moving) = hello_with_the_mouse(false);
        assert!(changed.len() > 100, "cambiaron {} formas", changed.len());
        assert!(moving);
        let (changed, moving) = hello_with_the_mouse(true);
        assert!(changed.is_empty(), "cambiaron {} formas", changed.len());
        assert!(!moving);
    }
}
