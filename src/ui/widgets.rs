//! Widgets visuales compartidos: botones con jerarquía clara, controles
//! segmentados animados, portadas 2:3 redondeadas, chips y barras de progreso.

use std::sync::Arc;

use eframe::egui::emath::GuiRounding as _;
use eframe::egui::epaint::{Mesh, Vertex};
use eframe::egui::layers::ShapeIdx;
use eframe::egui::{
    self, Align, Align2, Color32, Layout, Margin, Response, RichText, Role, Sense, Shape, Stroke,
    StrokeKind, Ui, WidgetInfo,
};

use crate::core::settings::{AccentColor, Language};
use crate::repos::images::{RemoteImageCache, RemoteImageState, remote_cover_key};
use crate::repos::suwayomi::resolve_image_url;
use crate::ui::text::{bold_font, serif_font, title_font};
use crate::ui::theme::{
    CONTROL_HEIGHT, MOTION, Palette, RADIUS_CARD, RADIUS_CHIP, RADIUS_CONTROL, RADIUS_COVER,
    RADIUS_TRACK, lerp_color,
};

/// Relación alto/ancho de portada vertical (2:3).
pub const COVER_RATIO: f32 = 1.5;

pub fn cover_size(width: f32) -> egui::Vec2 {
    egui::vec2(width, width * COVER_RATIO)
}

// ---------------------------------------------------------------------------
// Vidrio y elevación
// ---------------------------------------------------------------------------

/// Sombra de dos capas bajo una tarjeta. Se pinta antes que su relleno y no
/// ocupa espacio; `lift` acompaña al hover.
pub fn paint_shadow(painter: &egui::Painter, rect: egui::Rect, palette: &Palette, lift: f32) {
    for shadow in palette.shadows(lift) {
        if shadow.color == Color32::TRANSPARENT {
            continue;
        }
        painter.add(shadow.as_shape(rect, RADIUS_CARD));
    }
}

/// Superficie de vidrio: tinte `fill`, borde fino y brillo en el canto superior.
pub fn paint_glass(
    painter: &egui::Painter,
    rect: egui::Rect,
    radius: u8,
    fill: Color32,
    palette: &Palette,
) {
    painter.rect(
        rect,
        radius,
        fill,
        Stroke::new(1.0, palette.border),
        StrokeKind::Inside,
    );
    let inset = f32::from(radius);
    painter.hline(
        rect.left() + inset..=rect.right() - inset,
        rect.top() + 1.5,
        Stroke::new(1.0, palette.glass_edge),
    );
}

// ---------------------------------------------------------------------------
// Botones
// ---------------------------------------------------------------------------

/// Botón primario relleno con acento. Uno por vista o grupo de acciones.
/// Soporta hover animado, estado deshabilitado y foco de teclado.
pub fn primary_button(ui: &mut Ui, label: &str, palette: &Palette) -> Response {
    primary_button_sized(ui, label, None, palette)
}

/// Igual que [`primary_button`] pero con ancho mínimo fijo (evita saltos).
pub fn primary_button_sized(
    ui: &mut Ui,
    label: &str,
    min_width: Option<f32>,
    palette: &Palette,
) -> Response {
    let enabled = ui.is_enabled();
    let font = bold_font(14.0);
    let galley_width = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font.clone(), palette.text)
        .size()
        .x;
    let width = (galley_width + 26.0)
        .max(min_width.unwrap_or(0.0))
        .max(72.0);
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(width, CONTROL_HEIGHT),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );

    let t = ui.ctx().animate_bool_with_time(
        response.id.with("primary_hover"),
        enabled && response.hovered(),
        MOTION,
    );
    let fill = if !enabled {
        palette.chip_bg
    } else {
        let hover_target = if palette.dark {
            lerp_color(palette.accent, Color32::WHITE, 0.14)
        } else {
            lerp_color(palette.accent, Color32::BLACK, 0.12)
        };
        lerp_color(palette.accent, hover_target, t)
    };
    let text_color = if enabled {
        palette.on_accent
    } else {
        palette.muted
    };

    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, RADIUS_CONTROL, fill);
    if response.has_focus() {
        // Sobre el relleno de acento, el anillo tiene que ser del color opuesto.
        painter.rect_stroke(
            rect.shrink(2.0),
            RADIUS_CONTROL - 2,
            Stroke::new(1.5, palette.on_accent),
            StrokeKind::Inside,
        );
    }
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        font,
        text_color,
    );
    response.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, label.to_owned()));

    if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

/// Botón secundario estándar, del alto común con borde sutil y estados hover nativos.
pub fn secondary_button(label: &str, _palette: &Palette) -> egui::Button<'static> {
    egui::Button::new(RichText::new(label.to_owned()).size(14.0))
        .corner_radius(RADIUS_CONTROL)
        .min_size(egui::vec2(0.0, CONTROL_HEIGHT))
}

/// Campo de una línea con el mismo alto y aire que los botones.
pub fn text_input<'t>(text: &'t mut String, hint: &str) -> egui::TextEdit<'t> {
    egui::TextEdit::singleline(text)
        .hint_text(hint.to_owned())
        .margin(Margin::symmetric(10, 6))
        .min_size(egui::vec2(0.0, CONTROL_HEIGHT))
        .align(Align2::LEFT_CENTER)
}

/// Botón compacto de 28 px para filas densas (nunca colapsa a altura de texto).
pub fn compact_button(label: &str, _palette: &Palette) -> egui::Button<'static> {
    egui::Button::new(RichText::new(label.to_owned()).size(13.0))
        .corner_radius(RADIUS_CONTROL)
        .min_size(egui::vec2(0.0, 28.0))
}

/// Botón compacto silencioso: sin marco en reposo, superficie suave al pasar.
pub fn quiet_button(label: &str, palette: &Palette) -> egui::Button<'static> {
    compact_button(label, palette).frame_when_inactive(false)
}

/// Valor con botones para bajarlo y subirlo. Se dibuja de derecha a izquierda.
pub fn stepper(
    ui: &mut Ui,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    step: f32,
    text: impl Fn(f32) -> String,
    [label, less, more]: [&str; 3],
    palette: &Palette,
) {
    let button = |ui: &mut Ui, symbol: &str, hint: &str, enabled: bool| {
        let button = compact_button(symbol, palette).min_size(egui::vec2(32.0, 28.0));
        ui.add_enabled(enabled, button)
            .on_hover_text(hint)
            .clicked()
    };
    if button(ui, "+", more, *value < *range.end() - 0.01) {
        *value += step;
    }
    if button(ui, "−", less, *value > *range.start() + 0.01) {
        *value -= step;
    }
    let (rect, _) = ui.allocate_exact_size(egui::vec2(28.0, 20.0), egui::Sense::hover());
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        text(*value),
        egui::FontId::monospace(12.5),
        palette.text,
    );
    ui.label(RichText::new(label).size(11.5).color(palette.muted));
}

// ---------------------------------------------------------------------------
// Control segmentado (pestañas internas, Grilla/Lista)
// ---------------------------------------------------------------------------

/// Contenedor tipo pista para `segmented_tab`. Su tamaño externo es exacto
/// (`ancho de pestañas + gaps + 8 px`, alto 36 px) sin depender del layout padre.
pub fn segmented_track(
    ui: &mut Ui,
    labels: &[&str],
    palette: &Palette,
    add_contents: impl FnOnce(&mut Ui),
) -> Response {
    let font = egui::FontId::proportional(13.5);
    let tab_widths: Vec<f32> = labels
        .iter()
        .map(|label| {
            ui.painter()
                .layout_no_wrap((*label).to_owned(), font.clone(), palette.text)
                .size()
                .x
                + 24.0
        })
        .collect();
    let content_width: f32 =
        tab_widths.iter().sum::<f32>() + 2.0 * tab_widths.len().saturating_sub(1) as f32;
    // 2 px de margen interno + 1 px de borde por lado.
    let outer_size = egui::vec2(content_width + 6.0, CONTROL_HEIGHT);
    let (outer_rect, response) = ui.allocate_exact_size(outer_size, Sense::hover());

    ui.painter_at(outer_rect)
        .rect_filled(outer_rect, RADIUS_TRACK, palette.card_bg);

    let inner_rect = outer_rect.shrink(3.0);
    let mut child_ui = ui.new_child(
        egui::UiBuilder::new()
            // Dos pistas en el mismo menú no comparten indicador.
            .id_salt(labels)
            .max_rect(inner_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    child_ui.spacing_mut().item_spacing = egui::vec2(2.0, 0.0);
    reserve_tab_indicator(&child_ui);
    add_contents(&mut child_ui);

    response
}

/// Reserva el lugar del indicador deslizante debajo de las pestañas de `ui`.
pub fn reserve_tab_indicator(ui: &Ui) {
    let slot = ui.painter().add(Shape::Noop);
    ui.data_mut(|data| data.insert_temp(ui.scope_id().with("tab_indicator"), slot));
}

/// Lleva el indicador hasta `rect`. Las posiciones son relativas al contenedor:
/// si la ventana cambia de tamaño, el indicador acompaña sin deslizarse.
fn slide_tab_indicator(ui: &Ui, rect: egui::Rect, underline: bool, palette: &Palette) {
    let id = ui.scope_id().with("tab_indicator");
    let Some(slot) = ui.data(|data| data.get_temp::<ShapeIdx>(id)) else {
        return;
    };
    let origin = ui.max_rect().left();
    let ctx = ui.ctx();
    let left = ctx.animate_value_with_time(id.with("left"), rect.left() - origin, MOTION);
    let right = ctx.animate_value_with_time(id.with("right"), rect.right() - origin, MOTION);
    let rect = egui::Rect::from_x_y_ranges(origin + left..=origin + right, rect.y_range());
    let shape = if underline {
        let line = egui::Rect::from_x_y_ranges(
            rect.x_range().shrink(4.0),
            rect.bottom() - 2.0..=rect.bottom(),
        );
        Shape::rect_filled(line, 1.0, palette.accent)
    } else {
        Shape::rect_filled(rect, RADIUS_CONTROL - 1, palette.selected)
    };
    ui.painter().set(slot, shape);
}

/// Pestaña segmentada. El ancho no cambia al seleccionarse.
pub fn segmented_tab(ui: &mut Ui, label: &str, selected: bool, palette: &Palette) -> Response {
    let size = egui::vec2(24.0, CONTROL_HEIGHT - 6.0);
    sliding_tab(
        ui,
        label,
        selected,
        egui::FontId::proportional(13.5),
        size,
        false,
        palette,
    )
}

/// Pestaña de página, subrayada.
pub fn page_tab(ui: &mut Ui, label: &str, selected: bool, palette: &Palette) -> Response {
    let size = egui::vec2(16.0, 36.0);
    sliding_tab(ui, label, selected, bold_font(15.0), size, true, palette)
}

/// Elegir una entre pocas opciones. Devuelve si cambió.
pub fn segmented<T: Copy + PartialEq, const N: usize>(
    ui: &mut Ui,
    options: [(T, &str); N],
    value: &mut T,
    palette: &Palette,
) -> bool {
    let labels = options.map(|(_, label)| label);
    let mut changed = false;
    segmented_track(ui, &labels, palette, |ui| {
        for (option, label) in options {
            if segmented_tab(ui, label, *value == option, palette).clicked() && *value != option {
                *value = option;
                changed = true;
            }
        }
    });
    changed
}

/// `extra`: margen horizontal total y alto de la pestaña. `underline`: el
/// indicador es una línea bajo la elegida en vez de un relleno.
fn sliding_tab(
    ui: &mut Ui,
    label: &str,
    selected: bool,
    font: egui::FontId,
    extra: egui::Vec2,
    underline: bool,
    palette: &Palette,
) -> Response {
    let text_width = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font.clone(), palette.text)
        .size()
        .x;
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(text_width + extra.x, extra.y), Sense::click());
    let ctx = ui.ctx().clone();
    let selected_t = ctx.animate_bool_with_time(response.id.with("sel"), selected, MOTION);
    let hover_t = ctx.animate_bool_with_time(
        response.id.with("hov"),
        response.hovered() && !selected,
        MOTION,
    );
    if selected {
        slide_tab_indicator(ui, rect, underline, palette);
    }

    let rest_fg = lerp_color(palette.text_soft, palette.text, hover_t);
    let fg = lerp_color(rest_fg, palette.text, selected_t);

    let painter = ui.painter_at(rect);
    if hover_t > 0.0 {
        painter.rect_filled(
            rect,
            RADIUS_CONTROL,
            palette.card_hover.gamma_multiply(hover_t),
        );
    }
    if response.has_focus() {
        painter.rect_stroke(
            rect,
            RADIUS_CONTROL,
            Stroke::new(1.5, palette.accent),
            StrokeKind::Inside,
        );
    }
    painter.text(rect.center(), Align2::CENTER_CENTER, label, font, fg);
    response.widget_info(|| {
        WidgetInfo::selected(Role::Button, ui.is_enabled(), selected, label.to_owned())
    });
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Selector de acento: muestras de color y el nombre del elegido. Devuelve el
/// nuevo acento cuando cambia. Se recorre con Tab y se elige con Espacio.
pub fn accent_picker(
    ui: &mut Ui,
    current: AccentColor,
    palette: &Palette,
    lang: Language,
) -> Option<AccentColor> {
    let mut picked = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for accent in AccentColor::ALL {
            let selected = accent == current;
            let label = accent.label(lang);
            let (rect, response) = ui.allocate_exact_size(egui::vec2(32.0, 32.0), Sense::click());
            let t = ui
                .ctx()
                .animate_bool_with_time(response.id.with("sel"), selected, MOTION);
            let painter = ui.painter();
            painter.circle_filled(rect.center(), 10.0, palette.with_accent(accent).accent);
            // El elegido se distingue por el anillo, no solo por el color.
            if t > 0.0 {
                let ring = Stroke::new(2.0, palette.text.gamma_multiply(t));
                painter.circle_stroke(rect.center(), 14.0, ring);
            } else if response.hovered() {
                painter.circle_stroke(rect.center(), 14.0, Stroke::new(1.0, palette.border_strong));
            }
            if response.has_focus() {
                painter.rect_stroke(
                    rect,
                    RADIUS_CONTROL,
                    Stroke::new(1.5, palette.accent),
                    StrokeKind::Inside,
                );
            }
            response.widget_info(|| {
                WidgetInfo::selected(Role::RadioButton, true, selected, label.to_owned())
            });
            if response
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(label)
                .clicked()
                && !selected
            {
                picked = Some(accent);
            }
        }
        ui.add_space(8.0);
        ui.label(RichText::new(current.label(lang)).color(palette.text));
    });
    picked
}

/// Indicador de estado discreto: punto de color + etiqueta muted (sin caja).
pub fn status_dot(ui: &mut Ui, color: Color32, label: &str, palette: &Palette) {
    let font = egui::FontId::proportional(12.0);
    let text_width = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font.clone(), palette.muted)
        .size()
        .x;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(14.0 + text_width, 22.0), Sense::hover());
    let painter = ui.painter_at(rect);
    let dot_center = egui::pos2(rect.left() + 4.0, rect.center().y);
    painter.circle_filled(dot_center, 3.5, color);
    painter.text(
        egui::pos2(rect.left() + 14.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        font,
        palette.muted,
    );
}

// ---------------------------------------------------------------------------
// Portadas
// ---------------------------------------------------------------------------

fn rounded_perimeter(rect: egui::Rect, radius: f32) -> Vec<egui::Pos2> {
    let r = radius
        .min(rect.width() * 0.5)
        .min(rect.height() * 0.5)
        .max(0.0);
    if r <= 0.01 {
        return vec![
            rect.left_top(),
            rect.right_top(),
            rect.right_bottom(),
            rect.left_bottom(),
        ];
    }
    let corners = [
        (
            egui::pos2(rect.left() + r, rect.top() + r),
            std::f32::consts::PI,
        ),
        (
            egui::pos2(rect.right() - r, rect.top() + r),
            std::f32::consts::PI * 1.5,
        ),
        (egui::pos2(rect.right() - r, rect.bottom() - r), 0.0),
        (
            egui::pos2(rect.left() + r, rect.bottom() - r),
            std::f32::consts::PI * 0.5,
        ),
    ];
    let steps = 5;
    let mut points = Vec::with_capacity(4 * (steps + 1));
    for (center, start_angle) in corners {
        for step in 0..=steps {
            let angle = start_angle + (std::f32::consts::FRAC_PI_2 * step as f32 / steps as f32);
            points.push(egui::pos2(
                center.x + r * angle.cos(),
                center.y + r * angle.sin(),
            ));
        }
    }
    points
}

/// Dibuja la textura cubriendo todo `rect` con recorte centrado (crop-to-fill)
/// y esquinas redondeadas (`RADIUS_COVER`), sin franjas ni esquinas cuadradas.
pub fn paint_cover_fill(painter: &egui::Painter, texture: &egui::TextureHandle, rect: egui::Rect) {
    let texture_size = texture.resolution_vec2();
    if texture_size.x <= 0.0 || texture_size.y <= 0.0 || rect.width() <= 0.0 || rect.height() <= 0.0
    {
        return;
    }
    // egui alinea sus rectángulos a píxeles; la malla tiene que hacer lo mismo o
    // asoma un filo de portada bajo el panel del hover.
    let rect = rect.round_to_pixels(painter.pixels_per_point());
    let scale = (rect.width() / texture_size.x).max(rect.height() / texture_size.y);
    let draw_size = texture_size * scale;
    let draw_rect = egui::Rect::from_center_size(rect.center(), draw_size);

    let points = rounded_perimeter(rect, RADIUS_COVER as f32);
    let to_uv = |p: egui::Pos2| {
        egui::pos2(
            (p.x - draw_rect.min.x) / draw_rect.width(),
            (p.y - draw_rect.min.y) / draw_rect.height(),
        )
    };
    let mut mesh = Mesh::with_texture(texture.id());
    mesh.vertices.push(Vertex {
        pos: rect.center(),
        uv: to_uv(rect.center()),
        color: Color32::WHITE,
    });
    for &point in &points {
        mesh.vertices.push(Vertex {
            pos: point,
            uv: to_uv(point),
            color: Color32::WHITE,
        });
    }
    let count = points.len() as u32;
    for i in 0..count {
        mesh.add_triangle(0, i + 1, (i + 1) % count + 1);
    }
    painter.add(Shape::Mesh(Arc::new(mesh)));
}

pub fn paint_cover_placeholder(
    painter: &egui::Painter,
    rect: egui::Rect,
    palette: &Palette,
    title: &str,
) {
    painter.rect_filled(rect, RADIUS_COVER, palette.elevated);
    if rect.width() < 24.0 || rect.height() < 24.0 {
        return;
    }
    let pad = (rect.width() * 0.09).clamp(6.0, 16.0);
    let mark = (rect.width() * 0.16).clamp(10.0, 28.0);
    paint_mark(
        painter,
        rect.min + egui::vec2(pad, pad),
        mark,
        palette.muted,
        palette.accent,
    );
    // El título, abajo; en miniaturas queda solo la marca.
    if rect.width() < 60.0 {
        return;
    }
    let size = (rect.width() * 0.095).clamp(10.0, 18.0);
    let mut job = egui::text::LayoutJob::simple(
        title.to_owned(),
        serif_font(size),
        palette.text,
        rect.width() - pad * 2.0,
    );
    job.wrap.max_rows = 3;
    let text = painter.layout_job(job);
    let pos = egui::pos2(rect.left() + pad, rect.bottom() - pad - text.size().y);
    painter.galley(pos, text, palette.text);
}

/// La K de la marca, en un cuadrado de `side`: barra y puntas en `ink` y el
/// triángulo en `accent`.
pub fn paint_mark(
    painter: &egui::Painter,
    origin: egui::Pos2,
    side: f32,
    ink: Color32,
    accent: Color32,
) {
    let fill = |points: &[(f32, f32)], color| {
        let points = points
            .iter()
            .map(|&(x, y)| origin + egui::vec2(x, y) * (side / 24.0))
            .collect();
        painter.add(Shape::convex_polygon(points, color, Stroke::NONE));
    };
    fill(&[(2.0, 2.0), (7.9, 2.0), (7.9, 22.0), (2.0, 22.0)], ink);
    fill(&[(9.65, 2.0), (20.6, 2.0), (9.65, 10.85)], ink);
    fill(&[(9.65, 13.15), (20.6, 22.0), (9.65, 22.0)], ink);
    fill(&[(11.1, 12.0), (22.0, 3.15), (22.0, 20.85)], accent);
}

/// Hueco de carga con la forma final de la portada. Es estático: un barrido
/// continuo mantendría la CPU y la GPU despiertas mientras cargan.
pub fn paint_cover_skeleton(ui: &Ui, rect: egui::Rect, palette: &Palette) {
    ui.painter_at(rect)
        .rect_filled(rect, RADIUS_COVER, palette.chip_bg);
}

/// Pintor para la portada `key`: si acaba de llegar, aparece sobre su hueco de
/// carga. Las que ya estaban en caché se muestran enteras desde el primer cuadro.
pub fn cover_painter(
    ui: &Ui,
    rect: egui::Rect,
    key: &str,
    loading: bool,
    palette: &Palette,
) -> egui::Painter {
    let id = egui::Id::unique(("koma_cover_fade", key));
    let t = ui.ctx().animate_bool_with_time(id, !loading, MOTION);
    if t < 1.0 {
        paint_cover_skeleton(ui, rect, palette);
    }
    let mut painter = ui.painter_at(rect);
    painter.multiply_opacity(t);
    painter
}

/// Asigna una portada remota vertical (recorte cover) y devuelve su respuesta.
#[allow(clippy::too_many_arguments)]
pub fn remote_cover(
    ui: &mut Ui,
    covers: &mut RemoteImageCache,
    server_url: &str,
    raw_url: Option<&str>,
    size: egui::Vec2,
    max_edge: u32,
    palette: &Palette,
    lang: Language,
    title: &str,
    sense: Sense,
) -> (egui::Rect, Response) {
    let (rect, mut response) = ui.allocate_exact_size(size, sense);

    let Some(raw_url) = raw_url.filter(|value| !value.trim().is_empty()) else {
        paint_cover_placeholder(&ui.painter_at(rect), rect, palette, title);
        paint_cover_edge(ui, rect, palette);
        return (rect, response);
    };
    let Some(url) = resolve_image_url(server_url, raw_url) else {
        paint_cover_placeholder(&ui.painter_at(rect), rect, palette, title);
        paint_cover_edge(ui, rect, palette);
        return (rect, response);
    };

    let key = remote_cover_key(&url, max_edge);
    covers.ensure_cover(&key, &url, max_edge);
    let state = covers.get(&key);
    let painter = cover_painter(ui, rect, &key, state.is_none(), palette);
    match state {
        Some(RemoteImageState::Ready(texture)) => paint_cover_fill(&painter, texture, rect),
        Some(RemoteImageState::Failed(error)) => {
            paint_cover_placeholder(&painter, rect, palette, title);
            response = response.on_hover_text(format!(
                "{}: {error}",
                lang.pick("No se pudo cargar la portada", "Could not load cover")
            ));
        }
        None => {}
    }
    paint_cover_edge(ui, rect, palette);
    (rect, response)
}

fn paint_cover_edge(ui: &Ui, rect: egui::Rect, palette: &Palette) {
    ui.painter_at(rect).rect_stroke(
        rect,
        RADIUS_COVER,
        Stroke::new(1.0, palette.border.gamma_multiply(0.75)),
        StrokeKind::Inside,
    );
}

// ---------------------------------------------------------------------------
// Tarjeta de portada
// ---------------------------------------------------------------------------

/// Alto reservado para texto, progreso y acción bajo la portada. Fijo para
/// que ninguna tarjeta cambie de tamaño al cargar la imagen o hacer hover.
pub const CARD_FIXED_EXTRA: f32 = 86.0;
/// Cuánto sube una portada al pasarle el mouse.
const CARD_LIFT: f32 = 3.0;

/// Menú «Opciones» de una tarjeta; no se cierra al marcar casillas.
pub fn options_menu(button: egui::Button<'_>) -> egui::containers::menu::MenuButton<'_> {
    egui::containers::menu::MenuButton::from_button(button).config(
        egui::containers::menu::MenuConfig::new()
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside),
    )
}

/// Título en Literata, cortado en `rows` renglones.
pub fn title_galley(
    ui: &Ui,
    title: &str,
    size: f32,
    width: f32,
    rows: usize,
    color: Color32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple(title.to_owned(), serif_font(size), color, width);
    job.wrap.max_rows = rows;
    ui.painter().layout_job(job)
}

/// Portada, progreso, título y una línea de datos, sin caja. La portada sube un
/// poco al pasar el mouse; las acciones aparecen sobre ella, y también con clic
/// derecho. Devuelve (botón principal, resto de la tarjeta).
#[allow(clippy::too_many_arguments)]
pub fn cover_card(
    ui: &mut Ui,
    id: egui::Id,
    cover: egui::Vec2,
    cell_width: f32,
    palette: &Palette,
    lang: Language,
    paint_cover: impl FnOnce(&mut Ui) -> egui::Rect,
    title: &str,
    meta: RichText,
    progress: Option<f32>,
    action: Option<&str>,
    mut menu: impl FnMut(&mut Ui),
) -> (bool, bool) {
    let size = egui::vec2(cell_width, cover.y + CARD_FIXED_EXTRA);
    let rect = egui::Rect::from_min_size(ui.cursor().min, size);
    ui.allocate_rect(rect, Sense::hover());
    // Antes que los hijos, para que los botones reciban su clic.
    let card = ui
        .interact(rect, id, Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    card.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, title));
    let focus_id = id.with("action_focus");
    let focused = card.has_focus() || ui.data(|data| data.get_temp(focus_id)).unwrap_or(false);
    let t = ui.ctx().animate_bool_with_time(
        id.with("hover_t"),
        card.contains_pointer() || focused,
        MOTION,
    );
    let mut clicked = false;
    let lifted = rect.translate(egui::vec2(0.0, CARD_LIFT * (1.0 - t)));
    let mut content = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(id)
            .max_rect(lifted)
            .layout(Layout::top_down(Align::LEFT)),
    );
    let ui = &mut content;
    ui.spacing_mut().item_spacing.y = 0.0;
    ui.style_mut().interaction.selectable_labels = false;
    let cover_rect = paint_cover(ui);
    if focused {
        ui.painter().rect_stroke(
            cover_rect.expand(2.0),
            RADIUS_COVER,
            Stroke::new(2.0, palette.accent),
            StrokeKind::Outside,
        );
    }
    ui.add_space(8.0);
    // El hueco del progreso queda aunque no haya: así los títulos se alinean.
    match progress {
        Some(fraction) => progress_bar(ui, fraction, cover.x, palette),
        None => {
            ui.add_space(3.0);
        }
    }
    ui.add_space(7.0);
    let galley = title_galley(ui, title, 15.5, cover.x, 2, palette.text);
    let height = galley.size().y;
    let (name, _) = ui.allocate_exact_size(egui::vec2(cover.x, height), Sense::hover());
    ui.painter().galley(name.min, galley, palette.text);
    ui.add_space(2.0);
    let full = meta.text().to_owned();
    ui.add(egui::Label::new(meta.size(12.5)).truncate())
        .on_hover_text(full);

    if let Some(action) = action {
        let strip = egui::Rect::from_min_max(
            egui::pos2(cover_rect.left(), cover_rect.bottom() - 36.0),
            cover_rect.max,
        );
        let mut actions = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("actions")
                .max_rect(strip.shrink(4.0))
                .layout(Layout::left_to_right(Align::Center)),
        );
        actions.set_opacity(t);
        actions
            .painter()
            .rect_filled(strip, RADIUS_COVER, palette.glass_solid);
        actions.spacing_mut().item_spacing.x = 4.0;
        actions.spacing_mut().interact_size.y = 28.0;
        actions.spacing_mut().button_padding.x = 4.0;
        let half = egui::vec2((strip.width() - 12.0) / 2.0, 28.0);
        let read = actions.add_sized(half, compact_button(action, palette));
        clicked |= read.clicked();
        let label = lang.pick("Opciones", "Options");
        let options = options_menu(compact_button(label, palette).min_size(half))
            .ui(&mut actions, &mut menu)
            .0;
        let focus = read.has_focus() || options.has_focus();
        ui.data_mut(|data| data.insert_temp(focus_id, focus));
    }
    // Como «Opciones»: con el cierre por defecto de egui, tocar el campo de
    // categoría nueva o una casilla cierra el menú.
    egui::Popup::context_menu(&card)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(menu);
    (clicked, card.clicked())
}

// ---------------------------------------------------------------------------
// Chips y progreso
// ---------------------------------------------------------------------------

/// Etiqueta compacta para géneros, idiomas o estados.
/// Sección de Ajustes: sin caja, separada de la siguiente por una línea fina.
pub fn section(ui: &mut Ui, palette: &Palette, add: impl FnOnce(&mut Ui)) {
    ui.scope(|ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 10.0;
        add(ui);
    });
    ui.add_space(18.0);
    let (line, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(line, 0, palette.border);
    ui.add_space(18.0);
}

/// Hasta dos iniciales, para la ficha de lo que no tiene icono.
pub fn initials(name: &str) -> String {
    name.split_whitespace()
        .filter_map(|word| word.chars().find(|c| c.is_alphanumeric()))
        .take(2)
        .flat_map(char::to_uppercase)
        .collect()
}

/// Título de una página.
pub fn page_title(ui: &mut Ui, text: &str, palette: &Palette) {
    ui.label(
        RichText::new(text)
            .font(title_font(32.0))
            .color(palette.text),
    );
}

/// Título de una sección, en la letra de los títulos.
pub fn section_title(ui: &mut Ui, text: &str, palette: &Palette) {
    ui.label(
        RichText::new(text)
            .font(title_font(19.0))
            .color(palette.text),
    );
}

/// Etiqueta compacta para géneros, idiomas o estados.
pub fn chip(ui: &mut Ui, text: &str, palette: &Palette) -> Response {
    chip_colored(ui, text, palette.chip_bg, palette.muted, palette)
}

pub fn chip_colored(
    ui: &mut Ui,
    text: &str,
    fill: Color32,
    color: Color32,
    _palette: &Palette,
) -> Response {
    // Se mide a mano: un `Frame` dentro de una fila se estira a su alto y el
    // chip termina pareciendo un botón.
    let galley = egui::WidgetText::from(RichText::new(text).color(color)).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        ui.available_width() - 16.0,
        egui::FontId::proportional(12.0),
    );
    let (rect, response) =
        ui.allocate_exact_size(galley.size() + egui::vec2(16.0, 6.0), Sense::hover());
    ui.painter().rect_filled(rect, RADIUS_CHIP, fill);
    ui.painter()
        .galley(rect.min + egui::vec2(8.0, 3.0), galley, color);
    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
    response
}

/// Barra de progreso fina y silenciosa (3 px).
pub fn progress_bar(ui: &mut Ui, fraction: f32, width: f32, palette: &Palette) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 3.0), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 2.0, palette.chip_bg);
    let fraction = fraction.clamp(0.0, 1.0);
    if fraction > 0.0 {
        let filled = egui::Rect::from_min_size(
            rect.min,
            egui::vec2((rect.width() * fraction).max(2.0), rect.height()),
        );
        painter.rect_filled(filled, 2.0, palette.accent);
    }
}

pub fn empty_state(
    ui: &mut Ui,
    palette: &Palette,
    title: &str,
    body: &str,
    action_label: Option<&str>,
) -> bool {
    let mut clicked = false;
    ui.add_space(12.0);
    egui::Frame::new()
        .fill(palette.card_bg)
        .stroke(Stroke::new(1.0, palette.border))
        .corner_radius(RADIUS_CARD)
        .inner_margin(Margin::same(28))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.vertical_centered(|ui| {
                ui.add_space(6.0);
                ui.label(
                    RichText::new(title)
                        .font(bold_font(17.0))
                        .color(palette.text),
                );
                ui.add_space(8.0);
                ui.add(egui::Label::new(RichText::new(body).color(palette.muted)).wrap());
                if let Some(label) = action_label {
                    ui.add_space(16.0);
                    if primary_button_sized(ui, label, Some(176.0), palette).clicked() {
                        clicked = true;
                    }
                }
                ui.add_space(6.0);
            });
        });
    clicked
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Context, Event, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2};

    #[test]
    fn typing_in_the_right_click_menu_of_a_card_keeps_it_open() {
        let ctx = Context::default();
        crate::ui::text::configure_fonts(&ctx);
        let palette = Palette::for_mode(true);
        let mut draft = String::new();
        let mut field = None;
        let frame = |events: Vec<Event>, draft: &mut String, field: &mut Option<Rect>| {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(900.0, 700.0))),
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                cover_card(
                    ui,
                    egui::Id::unique("card"),
                    Vec2::new(160.0, 240.0),
                    160.0,
                    &palette,
                    Language::Es,
                    |ui| {
                        ui.allocate_exact_size(Vec2::new(160.0, 240.0), Sense::hover())
                            .0
                    },
                    "Título",
                    RichText::new("datos"),
                    None,
                    None,
                    |ui| *field = Some(ui.text_edit_singleline(draft).rect),
                );
            });
            output.textures_delta.clear();
        };
        let click = |pos: Pos2, button: PointerButton| {
            let event = move |pressed| Event::PointerButton {
                pos,
                button,
                pressed,
                modifiers: Modifiers::NONE,
            };
            [
                vec![Event::PointerMoved(pos), event(true)],
                vec![event(false)],
            ]
        };
        frame(Vec::new(), &mut draft, &mut field);
        for events in click(Pos2::new(60.0, 100.0), PointerButton::Secondary) {
            frame(events, &mut draft, &mut field);
        }
        frame(Vec::new(), &mut draft, &mut field);
        let target = field.expect("el menú no se abrió").center();
        for events in click(target, PointerButton::Primary) {
            frame(events, &mut draft, &mut field);
        }
        frame(Vec::new(), &mut draft, &mut field);
        frame(vec![Event::Text("Leyendo".into())], &mut draft, &mut field);
        assert_eq!(draft, "Leyendo");
    }
}
