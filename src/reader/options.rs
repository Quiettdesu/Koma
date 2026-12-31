//! Avance automático, menú de filtros y cuándo se ven los controles, comunes al lector de páginas y al de libros.

use eframe::egui::{self, Context, RichText, Ui};

use super::help;
use super::keys::{Action, Keys};
use crate::core::settings::{AUTO_SECONDS, Background, Language, PageFilter};
use crate::ui::Palette;
use crate::ui::widgets::{compact_button, segmented, stepper};

/// Lugar donde espera el avance automático: capítulo y página.
type Place = (usize, usize);

#[derive(Debug, Default)]
pub struct AutoScroll {
    pub on: bool,
    /// Dónde y desde cuándo espera para pasar de página.
    waiting: Option<(Place, f64)>,
}

impl AutoScroll {
    /// Lo prende o apaga y lo hace más lento o más rápido.
    pub fn handle_keys(&mut self, ctx: &Context, keys: &Keys, seconds: &mut f32) {
        if keys.pressed(ctx, Action::Auto) {
            self.on = !self.on;
            self.waiting = None;
        }
        let slower = keys.pressed(ctx, Action::Slower);
        let faster = keys.pressed(ctx, Action::Faster);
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

/// Lo que cambia del menú según lo que se lee.
pub enum ViewExtras<'a> {
    Pages(&'a mut bool, &'a mut PageFilter, &'a mut f32),
    /// La letra del libro tiene su propio menú.
    Book,
}

/// Fila de opciones excluyentes con su nombre arriba.
fn choice<T: Copy + PartialEq, const N: usize>(
    ui: &mut Ui,
    title: &str,
    options: [(T, &str); N],
    value: &mut T,
    palette: &Palette,
) {
    ui.label(RichText::new(title).size(12.0).color(palette.muted));
    segmented(ui, options, value, palette);
}

/// Intensidad del filtro, con su vuelta al 100 %.
pub fn strength_slider(
    ui: &mut Ui,
    strength: &mut f32,
    filter: PageFilter,
    lang: Language,
    palette: &Palette,
) {
    ui.horizontal(|ui| {
        // Invertir es entero o nada: lo que se gradúa es cuánto se atenúa.
        let name = if filter == PageFilter::Invert {
            lang.pick("Atenuación", "Dimming")
        } else {
            lang.pick("Intensidad", "Intensity")
        };
        let label = ui.label(RichText::new(name).size(11.5).color(palette.muted));
        let mut percent = (*strength * 100.0).round() as i32;
        let slider = egui::Slider::new(&mut percent, 0..=100).suffix("%");
        if ui.add(slider).labelled_by(label.id).changed() {
            *strength = percent as f32 / 100.0;
        }
        let reset = compact_button(lang.pick("Restablecer", "Reset"), palette);
        if ui.add_enabled(*strength < 1.0, reset).clicked() {
            *strength = 1.0;
        }
    });
}

/// Opciones del menú de filtros: fondo, lo propio de las páginas, avance
/// automático y la ayuda de atajos.
pub fn view_options(
    ui: &mut Ui,
    lang: Language,
    palette: &Palette,
    auto: &mut AutoScroll,
    seconds: &mut f32,
    background: &mut Background,
    extras: ViewExtras<'_>,
) {
    ui.set_width(300.0);
    ui.spacing_mut().item_spacing.y = 8.0;
    choice(
        ui,
        lang.pick("Fondo", "Background"),
        Background::ALL.map(|option| (option, option.label(lang))),
        background,
        palette,
    );
    if let ViewExtras::Pages(crop, filter, strength) = extras {
        ui.checkbox(crop, lang.pick("Recortar bordes", "Crop borders"));
        choice(
            ui,
            lang.pick("Filtro nocturno", "Night filter"),
            PageFilter::ALL.map(|option| (option, option.label(lang))),
            filter,
            palette,
        );
        if *filter != PageFilter::Off {
            strength_slider(ui, strength, *filter, lang, palette);
        }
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
    if ui
        .add(compact_button(
            lang.pick("Atajos de teclado (?)", "Keyboard shortcuts (?)"),
            palette,
        ))
        .clicked()
    {
        help::request(ui.ctx());
        ui.close();
    }
}

/// Segundos que los controles se ven al abrir, para saber que están.
const INTRO_SECONDS: f64 = 3.0;
/// Franjas de los bordes que muestran cada barra; cubren la barra entera.
const TOP_ZONE: f32 = 110.0;
const BOTTOM_ZONE: f32 = 150.0;

/// Qué barras se dibujan.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Shown {
    pub top: bool,
    pub bottom: bool,
}

/// Controles del lector: escondidos mientras se lee.
#[derive(Debug, Default)]
pub struct Controls {
    /// Fijados con su atajo.
    pinned: bool,
    intro_until: Option<f64>,
}

impl Controls {
    /// Cada barra aparece con el mouse en su borde; las dos, con el atajo, un
    /// menú abierto, el foco del teclado o `hold`.
    pub fn update(&mut self, ctx: &Context, keys: &Keys, hold: bool) -> Shown {
        let now = ctx.input(|input| input.time);
        let mut until = *self.intro_until.get_or_insert(now + INTRO_SECONDS);
        if keys.pressed(ctx, Action::Pin) {
            self.pinned = !self.pinned;
            until = now;
            self.intro_until = Some(now);
        }
        let screen = ctx.content_rect();
        let pointer = ctx.input(|input| input.pointer.hover_pos());
        if now < until {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(until - now));
        }
        let both = self.pinned
            || hold
            || now < until
            || egui::Popup::is_any_open(ctx)
            || ctx.memory(|memory| memory.focused().is_some());
        Shown {
            top: both || pointer.is_some_and(|at| at.y < screen.top() + TOP_ZONE),
            bottom: both || pointer.is_some_and(|at| at.y > screen.bottom() - BOTTOM_ZONE),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn controls_hide_while_reading_and_come_back_at_the_edges_or_with_h() {
        let ctx = Context::default();
        let mut controls = Controls::default();
        let mut time = 0.0;
        let mut at = |events: Vec<egui::Event>, after: f64| {
            time += after;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900.0, 700.0),
                )),
                time: Some(time),
                events,
                ..Default::default()
            };
            let mut visible = Shown::default();
            let mut output = ctx.run_ui(input, |ui| {
                visible = controls.update(ui.ctx(), &Keys::default(), false)
            });
            output.textures_delta.clear();
            visible
        };
        let pointer = |y| vec![egui::Event::PointerMoved(egui::pos2(400.0, y))];
        let h = || {
            vec![egui::Event::Key {
                key: egui::Key::H,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]
        };

        let both = Shown {
            top: true,
            bottom: true,
        };
        let none = Shown::default();
        assert_eq!(at(Vec::new(), 0.1), both, "se presentan al abrir");
        assert_eq!(
            at(pointer(350.0), INTRO_SECONDS),
            none,
            "después se esconden"
        );
        let top = Shown {
            top: true,
            bottom: false,
        };
        let bottom = Shown {
            top: false,
            bottom: true,
        };
        assert_eq!(at(pointer(20.0), 0.1), top);
        assert_eq!(at(pointer(680.0), 0.1), bottom);
        assert_eq!(at(pointer(350.0), 0.1), none);
        assert_eq!(at(h(), 0.1), both);
        assert_eq!(at(Vec::new(), 10.0), both, "quedan fijos");
        assert_eq!(at(h(), 0.1), none);
    }
}
