//! Avance automático y menú «Vista», comunes al lector de páginas y al de libros.

use eframe::egui::{
    self, Context, RichText, Ui,
    containers::menu::{MenuButton, MenuConfig},
};

use crate::core::settings::{AUTO_SECONDS, Language, PageFilter};
use crate::ui::Palette;
use crate::ui::widgets::{compact_button, segmented_tab, segmented_track, stepper};

/// Lugar donde espera el avance automático: capítulo y página.
type Place = (usize, usize);

#[derive(Debug, Default)]
pub struct AutoScroll {
    pub on: bool,
    /// Dónde y desde cuándo espera para pasar de página.
    waiting: Option<(Place, f64)>,
}

impl AutoScroll {
    /// `A` lo prende o apaga; `,` y `.` lo hacen más lento o más rápido.
    pub fn handle_keys(&mut self, ctx: &Context, seconds: &mut f32) {
        let pressed = |key| ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, key));
        if pressed(egui::Key::A) {
            self.on = !self.on;
            self.waiting = None;
        }
        let slower = pressed(egui::Key::Comma);
        let faster = pressed(egui::Key::Period);
        *seconds += f32::from(slower) - f32::from(faster);
        *seconds = seconds.clamp(*AUTO_SECONDS.start(), *AUTO_SECONDS.end());
    }

    /// Puntos que toca bajar en este frame para recorrer `height` en `seconds`.
    pub fn glide(&mut self, ctx: &Context, height: f32, seconds: f32) -> f32 {
        self.waiting = None;
        ctx.request_repaint();
        height * ctx.input(|input| input.stable_dt).min(0.1) / seconds
    }

    /// Espera en `place` y devuelve `true` cuando toca pasar de página.
    pub fn rest(&mut self, ctx: &Context, place: Place, seconds: f32) -> bool {
        let now = ctx.input(|input| input.time);
        let since = match self.waiting {
            Some((waiting, since)) if waiting == place => since,
            _ => now,
        };
        self.waiting = Some((place, since));
        let left = f64::from(seconds) - (now - since);
        if left <= 0.0 {
            self.waiting = None;
            return true;
        }
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(left));
        false
    }
}

/// Botón «Vista» con sus opciones y, si el avance automático está prendido, el
/// botón que lo detiene. `pages`: recorte y filtro, solo para páginas.
pub fn view_menu(
    ui: &mut Ui,
    lang: Language,
    palette: &Palette,
    auto: &mut AutoScroll,
    seconds: &mut f32,
    pages: Option<(&mut bool, &mut PageFilter)>,
) {
    let is_book = pages.is_none();
    MenuButton::from_button(compact_button(lang.pick("Vista", "View"), palette))
        .config(MenuConfig::new().close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside))
        .ui(ui, |ui| {
            ui.set_width(300.0);
            ui.spacing_mut().item_spacing.y = 8.0;
            if let Some((crop, filter)) = pages {
                ui.checkbox(crop, lang.pick("Recortar bordes", "Crop borders"));
                ui.label(
                    RichText::new(lang.pick("Filtro nocturno", "Night filter"))
                        .size(11.5)
                        .color(palette.muted),
                );
                let labels = PageFilter::ALL.map(|option| option.label(lang));
                segmented_track(ui, &labels, palette, |ui| {
                    for (option, label) in PageFilter::ALL.into_iter().zip(labels) {
                        if segmented_tab(ui, label, *filter == option, palette).clicked() {
                            *filter = option;
                        }
                    }
                });
            }
            ui.checkbox(
                &mut auto.on,
                lang.pick("Avance automático", "Automatic scrolling"),
            );
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(lang.pick("Segundos por pantalla", "Seconds per screen"))
                        .size(11.5)
                        .color(palette.muted),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    stepper(
                        ui,
                        seconds,
                        AUTO_SECONDS,
                        1.0,
                        |value| format!("{value:.0}"),
                        [
                            "",
                            lang.pick("Más rápido", "Faster"),
                            lang.pick("Más lento", "Slower"),
                        ],
                        palette,
                    );
                });
            });
            ui.separator();
            shortcuts(ui, lang, palette, is_book);
        });
    if auto.on {
        let label = format!("{} ({seconds:.0} s)", lang.pick("Detener", "Stop"));
        if ui
            .add(compact_button(&label, palette))
            .on_hover_text(lang.pick("Detener el avance automático", "Stop automatic scrolling"))
            .clicked()
        {
            auto.on = false;
        }
    }
}

fn shortcuts(ui: &mut Ui, lang: Language, palette: &Palette, is_book: bool) {
    let page_only = [
        ("C", lang.pick("Recortar bordes", "Crop borders")),
        (
            "B",
            lang.pick("Cambiar filtro nocturno", "Change night filter"),
        ),
        ("M", lang.pick("Continuo o paginado", "Continuous or paged")),
    ];
    let common = [
        ("A", lang.pick("Avance automático", "Automatic scrolling")),
        (", .", lang.pick("Más lento, más rápido", "Slower, faster")),
        ("J K", lang.pick("Bajar, subir", "Down, up")),
        (
            "N P",
            lang.pick("Capítulo siguiente, anterior", "Next, previous chapter"),
        ),
        (
            lang.pick("Inicio Fin", "Home End"),
            lang.pick("Principio, final del capítulo", "Chapter start, end"),
        ),
        (
            "+ − 0",
            if is_book {
                lang.pick("Tamaño de letra", "Text size")
            } else {
                lang.pick("Zoom", "Zoom")
            },
        ),
        ("F", lang.pick("Pantalla completa", "Full screen")),
        ("Esc", lang.pick("Salir", "Exit")),
    ];
    let page_only = if is_book { &[][..] } else { &page_only[..] };
    ui.spacing_mut().interact_size.y = 18.0;
    egui::Grid::new("koma_reader_shortcuts")
        .num_columns(2)
        .spacing([16.0, 4.0])
        .min_row_height(18.0)
        .show(ui, |ui| {
            for (keys, action) in page_only.iter().chain(&common) {
                ui.label(
                    RichText::new(*keys)
                        .monospace()
                        .size(12.0)
                        .color(palette.text),
                );
                ui.label(RichText::new(*action).size(12.0).color(palette.muted));
                ui.end_row();
            }
        });
}
