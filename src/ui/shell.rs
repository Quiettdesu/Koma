//! Menú lateral: marca, Atrás/Adelante y las cuatro secciones.

use eframe::egui::{
    self, Align2, Margin, Response, Role, Sense, Stroke, StrokeKind, Ui, WidgetInfo, pos2, vec2,
};

use crate::core::settings::Language;
use crate::ui::text::{bold_font, title_font};
use crate::ui::theme::{MOTION, Palette, RADIUS_CONTROL, lerp_color};
use crate::ui::widgets::paint_mark;
use crate::ui::window::{Icon, drag_area, icon_button, paint_icon};

const WIDTH: f32 = 216.0;
/// En ventanas angostas quedan solo los íconos.
const NARROW_WIDTH: f32 = 68.0;
const NARROW_BELOW: f32 = 900.0;

pub struct Entry {
    pub icon: Icon,
    pub label: &'static str,
    pub selected: bool,
    /// Cantidad pendiente; 0 no muestra nada.
    pub badge: usize,
}

#[derive(Default)]
pub struct RailOutcome {
    /// Índice de la sección tocada, contando los dos grupos seguidos.
    pub open: Option<usize>,
    /// `Some(true)` adelante, `Some(false)` atrás.
    pub step: Option<bool>,
}

pub fn rail(
    ui: &mut Ui,
    groups: [(&str, &[Entry]); 2],
    can_back: bool,
    can_forward: bool,
    palette: &Palette,
    lang: Language,
) -> RailOutcome {
    let mut outcome = RailOutcome::default();
    let narrow = ui.ctx().content_rect().width() < NARROW_BELOW;
    let width = if narrow { NARROW_WIDTH } else { WIDTH };
    egui::Panel::left("koma_rail")
        .exact_size(width)
        .resizable(false)
        .show_separator_line(false)
        .frame(
            egui::Frame::new()
                .fill(palette.rail)
                .inner_margin(Margin::symmetric(12, 18)),
        )
        .show(ui, |ui| {
            drag_area(ui, ui.max_rect().with_max_y(ui.max_rect().top() + 44.0));
            ui.spacing_mut().item_spacing = vec2(2.0, 4.0);
            // Ancho: flechas a la derecha de la marca. Angosto: debajo de ella.
            let mut arrow = |ui: &mut Ui, forward: bool| {
                let (icon, label, enabled) = if forward {
                    let label = lang.pick("Adelante (Alt + →)", "Forward (Alt + →)");
                    (Icon::Forward, label, can_forward)
                } else {
                    let label = lang.pick("Atrás (Alt + ←)", "Back (Alt + ←)");
                    (Icon::Back, label, can_back)
                };
                if icon_button(ui, icon, label, enabled, palette).clicked() {
                    outcome.step = Some(forward);
                }
            };
            ui.horizontal(|ui| {
                brand(ui, narrow, palette);
                if !narrow {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        arrow(ui, true);
                        arrow(ui, false);
                    });
                }
            });
            if narrow {
                arrow(ui, false);
                arrow(ui, true);
            }
            ui.add_space(14.0);

            let mut index = 0;
            for (number, (title, entries)) in groups.into_iter().enumerate() {
                if number > 0 {
                    ui.add_space(8.0);
                    let (line, _) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
                    ui.painter()
                        .rect_filled(line.shrink2(vec2(8.0, 0.0)), 0, palette.border);
                    ui.add_space(8.0);
                }
                if !narrow {
                    ui.horizontal(|ui| {
                        ui.add_space(10.0);
                        ui.label(egui::RichText::new(title).size(13.0).color(palette.muted));
                    });
                }
                for entry in entries {
                    if item(ui, entry, narrow, palette).clicked() {
                        outcome.open = Some(index);
                    }
                    index += 1;
                }
            }

            if !narrow {
                ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                    ui.horizontal(|ui| {
                        ui.add_space(10.0);
                        let version = concat!("Koma ", env!("CARGO_PKG_VERSION"));
                        ui.label(egui::RichText::new(version).size(12.0).color(palette.muted));
                    });
                });
            }
        });
    outcome
}

/// La K de la marca: barra y puntas claras, triángulo de acento.
fn brand(ui: &mut Ui, narrow: bool, palette: &Palette) {
    let (mark, _) = ui.allocate_exact_size(vec2(26.0, 30.0), Sense::hover());
    let origin = mark.center() - vec2(12.0, 12.0);
    paint_mark(ui.painter(), origin, 24.0, palette.text, palette.accent);
    if !narrow {
        ui.add_space(6.0);
        ui.label(
            egui::RichText::new("Koma")
                .font(title_font(21.0))
                .color(palette.text),
        );
    }
}

fn item(ui: &mut Ui, entry: &Entry, narrow: bool, palette: &Palette) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::click());
    let hover = ui.ctx().animate_bool_with_time(
        response.id.with("hover"),
        response.hovered() && !entry.selected,
        MOTION,
    );
    let painter = ui.painter();
    if entry.selected {
        painter.rect_filled(rect, RADIUS_CONTROL, palette.card_hover);
    } else if hover > 0.0 {
        painter.rect_filled(rect, RADIUS_CONTROL, palette.card_bg.gamma_multiply(hover));
    }
    if response.has_focus() {
        painter.rect_stroke(
            rect,
            RADIUS_CONTROL,
            Stroke::new(2.0, palette.accent),
            StrokeKind::Inside,
        );
    }
    let color = if entry.selected {
        palette.text
    } else {
        lerp_color(palette.text_soft, palette.text, hover)
    };
    let icon_x = if narrow {
        rect.center().x
    } else {
        rect.left() + 21.0
    };
    let icon_color = if entry.selected {
        palette.accent
    } else {
        color
    };
    paint_icon(
        painter,
        entry.icon,
        pos2(icon_x, rect.center().y),
        6.0,
        icon_color,
    );
    if !narrow {
        painter.text(
            pos2(rect.left() + 42.0, rect.center().y),
            Align2::LEFT_CENTER,
            entry.label,
            bold_font(15.0),
            color,
        );
    }
    if entry.badge > 0 {
        let center = if narrow {
            pos2(rect.right() - 9.0, rect.top() + 9.0)
        } else {
            pos2(rect.right() - 18.0, rect.center().y)
        };
        let badge = egui::Rect::from_center_size(center, vec2(20.0, 18.0));
        painter.rect_filled(badge, 9.0, palette.accent);
        painter.text(
            center,
            Align2::CENTER_CENTER,
            entry.badge.min(99).to_string(),
            bold_font(12.0),
            palette.on_accent,
        );
    }
    let name = if entry.badge > 0 {
        format!("{} ({})", entry.label, entry.badge)
    } else {
        entry.label.to_owned()
    };
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, entry.selected, name.clone()));
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if narrow {
        response.on_hover_text(name)
    } else {
        response
    }
}
