//! Barras del lector (boceto B): arriba título y capítulo, abajo un panel con la
//! posición y las herramientas. Las comparten el lector de páginas y el de libros.

use eframe::egui::{
    self, Align, Color32, Context, CursorIcon, FontId, Id, Layout, Margin, Rect, Response, Role,
    Sense, Stroke, StrokeKind, Ui, UiBuilder, WidgetInfo, pos2, text::LayoutJob, vec2,
};

use super::highlight::{Highlighter, Tool};
use super::marks;
use super::options::{AutoScroll, ViewExtras, view_options};
use crate::core::settings::{Background, Language};
use crate::ui::Palette;
use crate::ui::text::title_font;
use crate::ui::theme::{RADIUS_CONTROL, lerp_color};
use crate::ui::window::{Icon, drag_area, paint_icon, window_buttons};

const TOP_HEIGHT: f32 = 52.0;
const PANEL_WIDTH: f32 = 560.0;
/// Separación del panel con el borde de abajo, y lo que se hunde al esconderse.
const PANEL_MARGIN: f32 = 16.0;
const BUTTON: f32 = 36.0;
/// Segundos que tarda una barra en aparecer o irse.
const FADE: f32 = 0.2;
/// Ancho mínimo de la marca de una página; con menos, la tira es continua.
const MIN_TICK: f32 = 6.0;

/// Botón de las barras: sin marco, con icono, texto o los dos.
pub fn bar_button(
    ui: &mut Ui,
    icon: Option<Icon>,
    text: &str,
    label: &str,
    enabled: bool,
    selected: bool,
    palette: &Palette,
) -> Response {
    let enabled = enabled && ui.is_enabled();
    let color = if enabled {
        palette.text
    } else {
        palette.muted.gamma_multiply(0.45)
    };
    let galley = (!text.is_empty()).then(|| {
        ui.painter()
            .layout_no_wrap(text.to_owned(), FontId::proportional(14.0), color)
    });
    let icon_width = if icon.is_some() { 18.0 } else { 0.0 };
    let text_width = galley.as_ref().map_or(0.0, |galley| galley.size().x);
    let gap = if icon.is_some() && galley.is_some() {
        6.0
    } else {
        0.0
    };
    let content = icon_width + gap + text_width;
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let size = vec2((content + 16.0).max(BUTTON), BUTTON);
    let (rect, response) = ui.allocate_exact_size(size, sense);
    let painter = ui.painter();
    if selected {
        painter.rect_filled(rect, RADIUS_CONTROL, palette.selected);
    } else if enabled && response.hovered() {
        painter.rect_filled(rect, RADIUS_CONTROL, palette.card_hover);
    }
    if response.has_focus() {
        painter.rect_stroke(
            rect.expand(2.0),
            RADIUS_CONTROL,
            Stroke::new(2.0, palette.accent),
            StrokeKind::Middle,
        );
    }
    let left = rect.center().x - content / 2.0;
    if let Some(icon) = icon {
        let center = pos2(left + icon_width / 2.0, rect.center().y);
        paint_icon(painter, icon, center, 6.0, color);
    }
    if let Some(galley) = galley {
        let top = rect.center().y - galley.size().y / 2.0;
        painter.galley(pos2(left + icon_width + gap, top), galley, color);
    }
    response
        .widget_info(|| WidgetInfo::selected(Role::Button, enabled, selected, label.to_owned()));
    // La ayuda solo si dice más que lo escrito en el botón.
    let response = if label == text {
        response
    } else {
        response.on_hover_text(label)
    };
    if enabled {
        response.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        response
    }
}

/// Raya vertical entre grupos de botones.
pub fn separator(ui: &mut Ui, palette: &Palette) {
    let (rect, _) = ui.allocate_exact_size(vec2(9.0, BUTTON), Sense::hover());
    let y = rect.center().y;
    ui.painter().vline(
        rect.center().x,
        y - 10.0..=y + 10.0,
        Stroke::new(1.0, palette.border_strong),
    );
}

/// Menú que sale de un botón del panel, hacia arriba. Devuelve si está abierto.
pub fn menu(button: &Response, add: impl FnOnce(&mut Ui)) -> bool {
    egui::Popup::menu(button)
        .align(egui::RectAlign::TOP)
        .gap(14.0)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(add)
        .is_some()
}

/// Cuánto se ve una barra (0..=1), o nada si ya se fue.
fn reveal(ctx: &Context, id: &str, shown: bool) -> Option<f32> {
    let t = ctx.animate_bool_with_time(Id::unique(id), shown, FADE);
    (t > 0.0).then_some(t)
}

/// Posición entre los capítulos del título abierto.
pub struct ChapterNav<'a> {
    /// Desde 0.
    pub index: usize,
    pub total: usize,
    pub name: &'a str,
    pub loading: bool,
}

pub struct TopBar<'a> {
    /// Adónde vuelve: el texto del botón.
    pub back: &'a str,
    pub title: &'a str,
    pub chapter: Option<ChapterNav<'a>>,
}

/// Lo que se pidió en la barra de arriba.
#[derive(Debug, Default)]
pub struct TopAction {
    pub back: bool,
    /// Capítulo al que ir, desde 0.
    pub chapter: Option<usize>,
}

pub fn top_bar(
    ctx: &Context,
    bar: TopBar<'_>,
    shown: bool,
    solid: bool,
    lang: Language,
    palette: &Palette,
) -> TopAction {
    let mut action = TopAction::default();
    let Some(t) = reveal(ctx, "koma_reader_top_fade", shown) else {
        return action;
    };
    let width = ctx.content_rect().width();
    egui::Area::new(Id::unique("koma_reader_top"))
        .order(egui::Order::Foreground)
        .fixed_pos(pos2(0.0, -TOP_HEIGHT * (1.0 - t)))
        .constrain(false)
        .interactable(shown)
        .fade_in(false)
        .show(ctx, |ui| {
            ui.set_opacity(t);
            let (rect, _) = ui.allocate_exact_size(vec2(width, TOP_HEIGHT), Sense::hover());
            ui.painter().rect_filled(rect, 0, palette.reader_bar(solid));
            ui.painter().hline(
                rect.x_range(),
                rect.bottom() - 0.5,
                Stroke::new(1.0, palette.border),
            );
            drag_area(ui, rect);
            let row = rect.shrink2(vec2(8.0, 0.0));
            let left = ui
                .scope_builder(
                    UiBuilder::new()
                        .max_rect(row)
                        .layout(Layout::left_to_right(Align::Center)),
                    |ui| {
                        let hint = format!("{} {}", lang.pick("Volver a", "Back to"), bar.back);
                        let back =
                            bar_button(ui, Some(Icon::Back), bar.back, &hint, true, false, palette);
                        action.back = back.clicked();
                    },
                )
                .response
                .rect
                .right();
            let right = ui
                .scope_builder(
                    UiBuilder::new()
                        .max_rect(row)
                        .layout(Layout::right_to_left(Align::Center)),
                    |ui| window_buttons(ui, palette, lang),
                )
                .response
                .rect
                .left();
            let middle = Rect::from_min_max(
                pos2(left + 12.0, row.top()),
                pos2((right - 12.0).max(left + 12.0), row.bottom()),
            );
            action.chapter = title_and_chapter(ui, middle, &bar, lang, palette);
        });
    action
}

/// Título y «Capítulo N de M» con sus flechas, centrados en `middle`.
fn title_and_chapter(
    ui: &mut Ui,
    middle: Rect,
    bar: &TopBar<'_>,
    lang: Language,
    palette: &Palette,
) -> Option<usize> {
    let chapter = bar.chapter.as_ref().filter(|chapter| chapter.total > 1);
    let count = chapter.map(|chapter| {
        let text = format!(
            "{} {} {} {}",
            lang.pick("Capítulo", "Chapter"),
            chapter.index + 1,
            lang.pick("de", "of"),
            chapter.total
        );
        ui.painter()
            .layout_no_wrap(text, FontId::proportional(14.0), palette.text)
    });
    let spinner = if chapter.is_some_and(|chapter| chapter.loading) {
        24.0
    } else {
        0.0
    };
    // Raya y sus márgenes, dos flechas, el texto y la espera.
    let extra = count.as_ref().map_or(0.0, |count| {
        12.0 + 9.0 + 12.0 + 2.0 * BUTTON + count.size().x + spinner
    });
    let mut job =
        LayoutJob::simple_singleline(bar.title.to_owned(), title_font(16.0), palette.text);
    job.wrap.max_width = (middle.width() - extra).max(0.0);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    let title = ui.painter().layout_job(job);
    let start = middle.center().x - (title.size().x + extra) / 2.0;
    let center_y = middle.center().y;
    let title_rect =
        Rect::from_min_size(pos2(start, center_y - title.size().y / 2.0), title.size());
    ui.painter().galley(title_rect.min, title, palette.text);
    ui.interact(
        title_rect,
        ui.scope_id().with("koma_reader_title"),
        Sense::hover(),
    )
    .on_hover_text(bar.title);
    let (chapter, count) = (chapter?, count?);
    let mut request = None;
    let rest = Rect::from_min_max(pos2(title_rect.right() + 12.0, middle.top()), middle.max);
    ui.scope_builder(
        UiBuilder::new()
            .max_rect(rest)
            .layout(Layout::left_to_right(Align::Center)),
        |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            separator(ui, palette);
            ui.add_space(12.0);
            let has_previous = chapter.index > 0;
            let previous = lang.pick("Capítulo anterior", "Previous chapter");
            let previous = bar_button(
                ui,
                Some(Icon::Back),
                "",
                previous,
                has_previous,
                false,
                palette,
            );
            if previous.clicked() {
                request = Some(chapter.index - 1);
            }
            let (rect, response) =
                ui.allocate_exact_size(vec2(count.size().x, BUTTON), Sense::hover());
            let top = rect.center().y - count.size().y / 2.0;
            ui.painter()
                .galley(pos2(rect.left(), top), count, palette.text);
            response.on_hover_text(chapter.name);
            let has_next = chapter.index + 1 < chapter.total;
            let next = lang.pick("Capítulo siguiente", "Next chapter");
            let next = bar_button(ui, Some(Icon::Forward), "", next, has_next, false, palette);
            if next.clicked() {
                request = Some(chapter.index + 1);
            }
            if chapter.loading {
                ui.add_space(8.0);
                ui.add(egui::Spinner::new().size(16.0))
                    .on_hover_text(lang.pick("Cargando…", "Loading…"));
            }
        },
    );
    request
}

/// Panel flotante de abajo, centrado.
pub fn bottom_panel(
    ctx: &Context,
    shown: bool,
    solid: bool,
    palette: &Palette,
    add: impl FnOnce(&mut Ui),
) {
    let Some(t) = reveal(ctx, "koma_reader_bottom_fade", shown) else {
        return;
    };
    let width = (ctx.content_rect().width() - 24.0).min(PANEL_WIDTH);
    egui::Area::new(Id::unique("koma_reader_bottom"))
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::CENTER_BOTTOM, vec2(0.0, -PANEL_MARGIN * t))
        .interactable(shown)
        .fade_in(false)
        .show(ctx, |ui| {
            ui.set_opacity(t);
            egui::Frame::new()
                .fill(palette.reader_bar(solid))
                .stroke(Stroke::new(1.0, palette.border))
                .corner_radius(16)
                .shadow(egui::Shadow {
                    offset: [0, 10],
                    blur: 30,
                    spread: 0,
                    color: Color32::from_black_alpha(115),
                })
                .inner_margin(Margin {
                    left: 16,
                    right: 16,
                    top: 6,
                    bottom: 8,
                })
                .show(ui, |ui| {
                    ui.set_width(width - 34.0);
                    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                    add(ui);
                });
        });
}

/// Fila de botones centrada en el panel. El ancho sale del frame anterior.
pub fn tool_row(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    let id = ui.scope_id().with("koma_tool_row");
    let last: f32 = ui.data(|data| data.get_temp(id)).unwrap_or_default();
    ui.horizontal(|ui| {
        ui.add_space(((ui.available_width() - last) / 2.0).max(0.0));
        let width = ui.horizontal(add).response.rect.width();
        if (width - last).abs() > 0.5 {
            ui.data_mut(|data| data.insert_temp(id, width));
            ui.ctx().request_repaint();
        }
    });
}

/// Página (desde 0) bajo `fraction` (0..=1) de la tira. En manga la primera
/// queda a la derecha.
fn page_at(fraction: f32, total: usize, rtl: bool) -> usize {
    let fraction = fraction.clamp(0.0, 1.0);
    let fraction = if rtl { 1.0 - fraction } else { fraction };
    ((fraction * total as f32) as usize).min(total.saturating_sub(1))
}

/// Una marca por página para saltar de un toque o arrastrando; si no entran, una
/// barra continua.
fn page_strip(
    ui: &mut Ui,
    width: f32,
    current: usize,
    total: usize,
    rtl: bool,
    label: &str,
    palette: &Palette,
) -> Option<usize> {
    let (rect, response) = ui.allocate_exact_size(vec2(width, 28.0), Sense::click_and_drag());
    let at = |x: f32| page_at((x - rect.left()) / rect.width(), total, rtl);
    let hovered = response.hover_pos().map(|pointer| at(pointer.x));
    let unread = lerp_color(palette.bar_bg(), palette.text, 0.22);
    let read = lerp_color(palette.bar_bg(), palette.accent, 0.55);
    let painter = ui.painter();
    // Rectángulo de `from` a `to`, medidos desde donde empieza la lectura.
    let span = |from: f32, to: f32, height: f32| {
        let (from, to) = if rtl {
            (rect.right() - to, rect.right() - from)
        } else {
            (rect.left() + from, rect.left() + to)
        };
        Rect::from_x_y_ranges(
            from..=to,
            rect.center().y - height / 2.0..=rect.center().y + height / 2.0,
        )
    };
    let slot = rect.width() / total as f32;
    if slot >= MIN_TICK {
        for page in 0..total {
            let tall = page == current || hovered == Some(page);
            let color = match page.cmp(&current) {
                std::cmp::Ordering::Less => read,
                std::cmp::Ordering::Equal => palette.accent,
                std::cmp::Ordering::Greater => unread,
            };
            let start = page as f32 * slot + 1.5;
            let bar = span(start, start + slot - 3.0, if tall { 16.0 } else { 8.0 });
            painter.rect_filled(bar, 3, color);
        }
    } else {
        let position = (current as f32 + 0.5) * slot;
        painter.rect_filled(span(0.0, rect.width(), 8.0), 3, unread);
        painter.rect_filled(span(0.0, position, 8.0), 3, read);
        let marker = position.clamp(2.0, rect.width() - 2.0);
        painter.rect_filled(span(marker - 2.0, marker + 2.0, 16.0), 2, palette.accent);
    }
    response.widget_info(|| WidgetInfo::slider(true, (current + 1) as f64, label.to_owned()));
    let target = response
        .interact_pointer_pos()
        .filter(|_| response.clicked() || response.dragged())
        .map(|pointer| at(pointer.x));
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    if let Some(page) = hovered {
        response.on_hover_text_at_pointer(format!("{label} {}", page + 1));
    }
    target.filter(|&page| page != current)
}

/// Fila de arriba del panel: la tira y «N / total», donde N se puede escribir.
/// Devuelve la página pedida (desde 0) y si se está escribiendo el número.
pub fn position_row(
    ui: &mut Ui,
    current: usize,
    total: usize,
    rtl: bool,
    label: &str,
    palette: &Palette,
) -> (Option<usize>, bool) {
    let total = total.max(1);
    let current = current.min(total - 1);
    let (mut request, mut typing) = (None, false);
    let size = vec2(ui.available_width(), 28.0);
    ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
        // Pintado a la altura de la fila: un `label` queda más arriba que el número.
        let font = egui::TextStyle::Button.resolve(ui.style());
        let of = ui
            .painter()
            .layout_no_wrap(format!("/ {total}"), font, palette.text_soft);
        let (rect, response) = ui.allocate_exact_size(vec2(of.size().x, size.y), Sense::hover());
        response.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("/ {total}")));
        let top = rect.center().y - of.size().y / 2.0;
        ui.painter()
            .galley(pos2(rect.left(), top), of, palette.text_soft);
        ui.add_space(2.0);
        let mut number = current + 1;
        let field = ui.scope(|ui| {
            let idle = &mut ui.visuals_mut().widgets.inactive;
            idle.weak_bg_fill = Color32::TRANSPARENT;
            idle.bg_stroke = Stroke::NONE;
            ui.spacing_mut().button_padding.x = 4.0;
            // Angosto para quedar pegado a «/ N», y no más alto que la fila: si
            // no, la estira y descentra lo demás.
            ui.spacing_mut().interact_size = vec2(24.0, size.y);
            ui.spacing_mut().button_padding.y = 0.0;
            ui.add(
                egui::DragValue::new(&mut number)
                    .range(1..=total)
                    .update_while_editing(false),
            )
        });
        let field = field.inner.on_hover_text(label);
        typing = field.has_focus();
        if field.changed() {
            request = Some(number.saturating_sub(1));
        }
        ui.add_space(12.0);
        let width = ui.available_width();
        if let Some(page) = page_strip(ui, width, current, total, rtl, label, palette) {
            request = Some(page);
        }
    });
    (request, typing)
}

/// Lo que comparten las herramientas de los dos lectores.
pub struct Tools<'a> {
    pub highlighter: &'a mut Highlighter,
    pub auto: &'a mut AutoScroll,
    pub seconds: &'a mut f32,
    pub background: &'a mut Background,
    pub extras: ViewExtras<'a>,
    pub bookmarks: bool,
}

/// Resaltador, filtros, marcadores y, con el avance prendido, el que lo detiene.
pub fn tool_buttons(ui: &mut Ui, tools: Tools<'_>, lang: Language, palette: &Palette) {
    let on = tools.highlighter.on();
    let pen = lang.pick("Resaltar", "Highlight");
    if bar_button(ui, Some(Icon::Highlighter), "", pen, true, on, palette).clicked() {
        tools.highlighter.tool = if on { Tool::Off } else { Tool::Pen };
    }
    let filters = lang.pick("Vista y filtros", "View and filters");
    let filters = bar_button(ui, Some(Icon::Filters), "", filters, true, false, palette);
    menu(&filters, |ui| {
        view_options(
            ui,
            lang,
            palette,
            &mut *tools.auto,
            &mut *tools.seconds,
            tools.background,
            tools.extras,
        );
    });
    let label = lang.pick("Marcadores", "Bookmarks");
    if tools.bookmarks
        && bar_button(ui, Some(Icon::Bookmark), "", label, true, false, palette).clicked()
    {
        marks::request(ui.ctx());
    }
    if tools.auto.on {
        let stop = format!("{} ({:.0} s)", lang.pick("Detener", "Stop"), tools.seconds);
        if bar_button(ui, None, &stop, &stop, true, true, palette).clicked() {
            tools.auto.on = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_strip_maps_both_ends_and_mirrors_for_manga() {
        assert_eq!(page_at(0.0, 15, false), 0);
        assert_eq!(page_at(1.0, 15, false), 14);
        assert_eq!(page_at(0.5, 600, false), 300);
        assert_eq!(page_at(0.0, 15, true), 14);
        assert_eq!(page_at(1.0, 15, true), 0);
        // Fuera de la tira (al arrastrar) no se pasa de los extremos.
        assert_eq!(page_at(-3.0, 15, false), 0);
        assert_eq!(page_at(3.0, 1, false), 0);
    }
}
