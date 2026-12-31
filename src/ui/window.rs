//! Botones de ventana propios, Atrás/Adelante y los bordes para estirar: la
//! ventana va sin decoraciones del sistema.

use eframe::egui::{
    self, Color32, Context, CursorIcon, PointerButton, Pos2, Rect, ResizeDirection, Response, Role,
    Sense, Stroke, StrokeKind, Ui, ViewportCommand, WidgetInfo, pos2, vec2,
};

use crate::core::settings::Language;
use crate::ui::theme::{MOTION, Palette, RADIUS_CONTROL, lerp_color};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Icon {
    Back,
    Forward,
    Minimize,
    Maximize,
    Restore,
    Close,
}

/// Botón cuadrado con un icono dibujado; `label` es su nombre y su ayuda.
pub fn icon_button(
    ui: &mut Ui,
    icon: Icon,
    label: &str,
    enabled: bool,
    palette: &Palette,
) -> Response {
    let enabled = enabled && ui.is_enabled();
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(vec2(32.0, 30.0), sense);
    let t = ui.ctx().animate_bool_with_time(
        response.id.with("hover"),
        enabled && response.hovered(),
        MOTION,
    );
    let close = icon == Icon::Close;
    let tint = if close { palette.error } else { palette.text };
    let pressed = response.is_pointer_button_down_on();
    let fill = if pressed {
        0.28
    } else if close {
        0.9 * t
    } else {
        0.12 * t
    };
    let painter = ui.painter();
    painter.rect_filled(rect, RADIUS_CONTROL, tint.gamma_multiply(fill));
    if response.has_focus() {
        painter.rect_stroke(
            rect,
            RADIUS_CONTROL,
            Stroke::new(1.5, palette.accent),
            StrokeKind::Inside,
        );
    }
    let color = if !enabled {
        palette.muted.gamma_multiply(0.45)
    } else if close {
        lerp_color(palette.text, Color32::WHITE, t)
    } else {
        palette.text
    };
    // Al presionar, el icono se achica un punto; el botón no se mueve.
    paint_icon(
        painter,
        icon,
        rect.center(),
        if pressed { 4.0 } else { 5.0 },
        color,
    );
    response.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, label.to_owned()));
    let response = response.on_hover_text(label);
    if enabled {
        response.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        response
    }
}

fn paint_icon(painter: &egui::Painter, icon: Icon, c: Pos2, r: f32, color: Color32) {
    let stroke = Stroke::new(1.5, color);
    let at = |x: f32, y: f32| pos2(c.x + x * r, c.y + y * r);
    let line = |a: Pos2, b: Pos2| {
        painter.line_segment([a, b], stroke);
    };
    let square = |rect: Rect| {
        painter.rect_stroke(rect, 1, stroke, StrokeKind::Middle);
    };
    match icon {
        Icon::Back => {
            line(at(0.5, -1.0), at(-0.5, 0.0));
            line(at(-0.5, 0.0), at(0.5, 1.0));
        }
        Icon::Forward => {
            line(at(-0.5, -1.0), at(0.5, 0.0));
            line(at(0.5, 0.0), at(-0.5, 1.0));
        }
        Icon::Minimize => line(at(-1.0, 0.0), at(1.0, 0.0)),
        Icon::Maximize => square(Rect::from_min_max(at(-0.9, -0.9), at(0.9, 0.9))),
        Icon::Restore => {
            square(Rect::from_min_max(at(-1.0, -0.4), at(0.4, 1.0)));
            line(at(-0.4, -1.0), at(1.0, -1.0));
            line(at(1.0, -1.0), at(1.0, 0.4));
        }
        Icon::Close => {
            line(at(-0.9, -0.9), at(0.9, 0.9));
            line(at(-0.9, 0.9), at(0.9, -0.9));
        }
    }
}

fn maximized(ctx: &Context) -> bool {
    ctx.input(|input| input.viewport().maximized.unwrap_or(false))
}

/// Cerrar, maximizar y minimizar. La fila que llama va de derecha a izquierda,
/// así quedan en la esquina.
pub fn window_buttons(ui: &mut Ui, palette: &Palette, lang: Language) {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        let ctx = ui.ctx().clone();
        if icon_button(ui, Icon::Close, lang.pick("Cerrar", "Close"), true, palette).clicked() {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
        let big = maximized(&ctx);
        let (icon, label) = if big {
            (Icon::Restore, lang.pick("Restaurar", "Restore"))
        } else {
            (Icon::Maximize, lang.pick("Maximizar", "Maximize"))
        };
        if icon_button(ui, icon, label, true, palette).clicked() {
            ctx.send_viewport_cmd(ViewportCommand::Maximized(!big));
        }
        let label = lang.pick("Minimizar", "Minimize");
        if icon_button(ui, Icon::Minimize, label, true, palette).clicked() {
            ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
        }
    });
}

/// Zona vacía de una barra que mueve la ventana (y la maximiza con doble
/// clic). Se registra antes que los botones para que ellos ganen el clic.
pub fn drag_area(ui: &Ui, rect: Rect) {
    let response = ui.interact(
        rect,
        ui.scope_id().with("koma_drag"),
        Sense::click_and_drag(),
    );
    if response.drag_started_by(PointerButton::Primary) {
        ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
    }
    if response.double_clicked() {
        let big = maximized(ui.ctx());
        ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(!big));
    }
}

const EDGE: f32 = 5.0;

/// Borde o esquina de la ventana bajo el puntero.
fn edge_at(window: Rect, pos: Pos2) -> Option<(ResizeDirection, CursorIcon)> {
    use ResizeDirection as D;
    let west = pos.x <= window.left() + EDGE;
    let east = pos.x >= window.right() - EDGE;
    let north = pos.y <= window.top() + EDGE;
    let south = pos.y >= window.bottom() - EDGE;
    Some(match (north, south, west, east) {
        (true, _, true, _) => (D::NorthWest, CursorIcon::ResizeNwSe),
        (true, _, _, true) => (D::NorthEast, CursorIcon::ResizeNeSw),
        (_, true, true, _) => (D::SouthWest, CursorIcon::ResizeNeSw),
        (_, true, _, true) => (D::SouthEast, CursorIcon::ResizeNwSe),
        (true, ..) => (D::North, CursorIcon::ResizeVertical),
        (_, true, ..) => (D::South, CursorIcon::ResizeVertical),
        (_, _, true, _) => (D::West, CursorIcon::ResizeHorizontal),
        (_, _, _, true) => (D::East, CursorIcon::ResizeHorizontal),
        _ => return None,
    })
}

/// Estirar la ventana desde sus bordes. Se llama al final del frame para que
/// su cursor le gane al de lo que haya debajo.
pub fn resize_edges(ctx: &Context) {
    let (pos, pressed, fixed) = ctx.input(|input| {
        (
            input.pointer.latest_pos(),
            input.pointer.primary_pressed(),
            input.viewport().fullscreen == Some(true) || input.viewport().maximized == Some(true),
        )
    });
    if fixed {
        return;
    }
    if let Some((direction, cursor)) = pos.and_then(|pos| edge_at(ctx.content_rect(), pos)) {
        ctx.set_cursor_icon(cursor);
        if pressed {
            ctx.send_viewport_cmd(ViewportCommand::BeginResize(direction));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_border_resizes_and_corners_win() {
        let window = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
        let direction = |x, y| edge_at(window, pos2(x, y)).map(|(direction, _)| direction);
        assert_eq!(direction(400.0, 300.0), None);
        assert_eq!(direction(2.0, 2.0), Some(ResizeDirection::NorthWest));
        assert_eq!(direction(799.0, 300.0), Some(ResizeDirection::East));
        assert_eq!(direction(400.0, 597.0), Some(ResizeDirection::South));
    }
}
