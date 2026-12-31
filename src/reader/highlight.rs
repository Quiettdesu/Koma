//! Resaltador sobre páginas de cómics y PDF, al estilo de una libreta de notas:
//! trazos a mano (o rectos, si salen casi horizontales), borrador y limpieza.
//!
//! Los puntos se guardan en diezmilésimas de la página entera, así no dependen
//! del zoom, del recorte de bordes ni del modo de lectura.

use std::collections::BTreeMap;

use eframe::egui::{self, Color32, Context, Galley, Pos2, Rect, Shape, Stroke, Ui, pos2, vec2};

use crate::core::models::{Highlight, TextHighlight};
use crate::core::settings::Language;
use crate::ui::theme::{Palette, RADIUS_CARD};
use crate::ui::widgets::compact_button;

pub const COLORS: [(u8, u8, u8); 4] = [
    (255, 222, 33),  // amarillo
    (92, 224, 110),  // verde
    (74, 190, 255),  // celeste
    (255, 110, 180), // rosa
];
/// Grosores en diezmilésimas del ancho de página.
pub const WIDTHS: [u16; 3] = [90, 180, 320];

const SCALE: f32 = 10_000.0;
const MAX_POINTS: usize = 2_000;
/// Radio del borrador en pantalla.
const ERASER: f32 = 10.0;

/// Trazos guardados por documento (título local o capítulo remoto).
pub type Highlights = BTreeMap<String, Vec<Highlight>>;

/// Trazos de texto por libro.
pub type TextHighlights = BTreeMap<String, Vec<TextHighlight>>;

/// Qué pide borrar la barra.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Clear {
    Page,
    All,
}

/// Un punto del texto de un capítulo: bloque y letra.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct TextPoint {
    pub block: u32,
    pub char: u32,
}

/// Un bloque de texto ya compuesto, con lo que hace falta para marcarlo.
pub struct TextBlock<'a> {
    pub doc: &'a str,
    pub chapter: u32,
    pub block: u32,
    /// Letras del bloque.
    pub len: u32,
    pub galley: &'a Galley,
}

/// Selección en curso, desde donde se apretó hasta el puntero.
#[derive(Debug, Clone, Copy)]
struct Selection {
    chapter: u32,
    from: TextPoint,
    to: TextPoint,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Tool {
    #[default]
    Off,
    Pen,
    Eraser,
}

#[derive(Debug)]
pub struct Highlighter {
    pub tool: Tool,
    pub color: u8,
    pub width: u16,
    /// Opacidad en porcentaje.
    pub opacity: u8,
    stroke: Option<(String, Highlight)>,
    selection: Option<Selection>,
    /// «Borrar capítulo» pide un segundo clic.
    confirm_clear: bool,
    pub changed: bool,
}

impl Default for Highlighter {
    fn default() -> Self {
        Self {
            tool: Tool::Off,
            color: 0,
            width: WIDTHS[1],
            opacity: 40,
            stroke: None,
            selection: None,
            confirm_clear: false,
            changed: false,
        }
    }
}

/// Dónde está dibujada una página: `rect` muestra la parte `uv` de ella.
#[derive(Debug, Clone, Copy)]
pub struct Placement {
    pub rect: Rect,
    pub uv: Rect,
}

impl Placement {
    fn to_screen(self, (x, y): (u16, u16)) -> Pos2 {
        let part = |value: u16, from: f32, size: f32| (f32::from(value) / SCALE - from) / size;
        pos2(
            self.rect.left() + part(x, self.uv.left(), self.uv.width()) * self.rect.width(),
            self.rect.top() + part(y, self.uv.top(), self.uv.height()) * self.rect.height(),
        )
    }

    fn to_page(self, pos: Pos2) -> (u16, u16) {
        let pos = self.rect.clamp(pos);
        let x = (pos.x - self.rect.left()) / self.rect.width();
        let y = (pos.y - self.rect.top()) / self.rect.height();
        let store = |value: f32| (value.clamp(0.0, 1.0) * SCALE).round() as u16;
        (
            store(self.uv.left() + x * self.uv.width()),
            store(self.uv.top() + y * self.uv.height()),
        )
    }

    /// Ancho en pantalla de la página entera, recortada o no.
    fn page_width(self) -> f32 {
        self.rect.width() / self.uv.width()
    }

    /// Alto sobre ancho de la página entera, en milésimas.
    fn aspect(self) -> u16 {
        let height = self.rect.height() / self.uv.height();
        (height / self.page_width() * 1000.0).round() as u16
    }
}

/// Si la página sigue teniendo la forma que tenía cuando se la marcó: una
/// página reemplazada no hereda los trazos de otra.
fn same_shape(a: u16, b: u16) -> bool {
    u32::from(a.abs_diff(b)) * 100 <= u32::from(a.max(b)) * 3
}

/// Un subrayado casi horizontal queda recto.
fn straighten(stroke: &mut Highlight) {
    let Some(&(start, level)) = stroke.points.first() else {
        return;
    };
    let aspect = f32::from(stroke.aspect) / 1000.0;
    let limit = f32::from(stroke.width);
    let flat = stroke
        .points
        .iter()
        .all(|&(_, y)| f32::from(y.abs_diff(level)) * aspect <= limit);
    let &(end, _) = stroke.points.last().unwrap_or(&(start, level));
    if flat && f32::from(end.abs_diff(start)) > limit {
        let sum: u32 = stroke.points.iter().map(|&(_, y)| u32::from(y)).sum();
        let y = (sum / stroke.points.len() as u32) as u16;
        stroke.points = vec![(start, y), (end, y)];
    }
}

fn distance_to_segment(point: Pos2, a: Pos2, b: Pos2) -> f32 {
    let along = b - a;
    let t = if along.length_sq() > 0.0 {
        ((point - a).dot(along) / along.length_sq()).clamp(0.0, 1.0)
    } else {
        0.0
    };
    point.distance(a + along * t)
}

fn fill(color: u8, opacity: u8) -> Color32 {
    let (r, g, b) = COLORS[usize::from(color) % COLORS.len()];
    let alpha = (u16::from(opacity.min(100)) * 255 / 100) as u8;
    Color32::from_rgba_unmultiplied(r, g, b, alpha)
}

/// Rectángulos, relativos al texto compuesto, de las letras `start..end`.
fn text_rects(galley: &Galley, start: u32, end: u32) -> Vec<Rect> {
    let (start, end) = (start as usize, end as usize);
    let mut first = 0;
    let mut rects = Vec::new();
    for row in &galley.rows {
        let count = row.glyphs.len();
        let from = start.saturating_sub(first).min(count);
        let to = end.saturating_sub(first).min(count);
        if from < to {
            let x = |column: usize| {
                row.pos.x
                    + row
                        .glyphs
                        .get(column)
                        .map_or(row.size.x, |glyph| glyph.pos.x)
            };
            rects.push(Rect::from_min_max(
                pos2(x(from), row.pos.y),
                pos2(x(to), row.pos.y + row.size.y),
            ));
        }
        first += count + usize::from(row.ends_with_newline);
    }
    rects
}

/// Muestra de color.
fn swatch(
    ui: &mut Ui,
    (r, g, b): (u8, u8, u8),
    name: &str,
    selected: bool,
    palette: &Palette,
) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(26.0, 26.0), egui::Sense::click());
    let lit = selected || response.hovered() || response.has_focus();
    let painter = ui.painter();
    painter.circle_filled(
        rect.center(),
        if lit { 11.0 } else { 9.0 },
        Color32::from_rgb(r, g, b),
    );
    if selected || response.has_focus() {
        painter.circle_stroke(rect.center(), 12.5, Stroke::new(2.0, palette.text));
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, true, selected, name.to_owned())
    });
    response
        .on_hover_text(name)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

impl Highlighter {
    /// Barra flotante mientras la herramienta está prendida. `text` es la del
    /// EPUB, sin grosores ni «página». Devuelve lo que se pidió borrar.
    pub fn toolbar(
        &mut self,
        ctx: &Context,
        solid: bool,
        text: bool,
        lang: Language,
        palette: &Palette,
    ) -> Option<Clear> {
        if !self.on() {
            self.confirm_clear = false;
            return None;
        }
        let mut clear = None;
        egui::Area::new(egui::Id::unique("koma_highlight_tools"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_BOTTOM, vec2(0.0, -120.0))
            .fade_in(false)
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(palette.reader_bar(solid))
                    .stroke(Stroke::new(1.0, palette.border_strong))
                    .corner_radius(RADIUS_CARD)
                    .inner_margin(egui::Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let names = [
                                lang.pick("Amarillo", "Yellow"),
                                lang.pick("Verde", "Green"),
                                lang.pick("Celeste", "Blue"),
                                lang.pick("Rosa", "Pink"),
                            ];
                            for (index, name) in names.into_iter().enumerate() {
                                let selected =
                                    self.tool == Tool::Pen && usize::from(self.color) == index;
                                if swatch(ui, COLORS[index], name, selected, palette) {
                                    self.color = index as u8;
                                    self.tool = Tool::Pen;
                                }
                            }
                            ui.separator();
                            if !text {
                                let labels = [
                                    lang.pick("Fino", "Thin"),
                                    lang.pick("Medio", "Medium"),
                                    lang.pick("Grueso", "Thick"),
                                ];
                                for (width, label) in WIDTHS.into_iter().zip(labels) {
                                    let button = compact_button(label, palette);
                                    if ui.add(button.selected(self.width == width)).clicked() {
                                        self.width = width;
                                    }
                                }
                                ui.separator();
                            }
                            let slider = egui::Slider::new(&mut self.opacity, 20..=70).suffix("%");
                            ui.add(slider)
                                .on_hover_text(lang.pick("Opacidad", "Opacity"));
                        });
                        ui.horizontal(|ui| {
                            let erasing = self.tool == Tool::Eraser;
                            let eraser = compact_button(lang.pick("Borrador", "Eraser"), palette);
                            if ui.add(eraser.selected(erasing)).clicked() {
                                self.tool = if erasing { Tool::Pen } else { Tool::Eraser };
                            }
                            let label = lang.pick("Borrar página", "Clear page");
                            if !text && ui.add(compact_button(label, palette)).clicked() {
                                clear = Some(Clear::Page);
                            }
                            let label = if self.confirm_clear {
                                lang.pick("¿Borrar todo el capítulo?", "Clear whole chapter?")
                            } else {
                                lang.pick("Borrar capítulo", "Clear chapter")
                            };
                            if ui.add(compact_button(label, palette)).clicked() {
                                if self.confirm_clear {
                                    clear = Some(Clear::All);
                                }
                                self.confirm_clear = !self.confirm_clear;
                            }
                            let done = compact_button(lang.pick("Listo", "Done"), palette);
                            if ui.add(done).clicked() {
                                self.tool = Tool::Off;
                            }
                        });
                    });
            });
        clear
    }

    /// Atiende el puntero sobre un bloque de texto compuesto en `rect`. Los
    /// bloques llegan de arriba abajo: el último que empieza antes del puntero
    /// se queda con el extremo de la selección.
    pub fn text_pointer(
        &mut self,
        ui: &Ui,
        rect: Rect,
        place: &TextBlock,
        highlights: &mut TextHighlights,
    ) {
        let TextBlock {
            doc,
            chapter,
            block,
            len,
            galley,
        } = *place;
        if !self.on() {
            return;
        }
        let (pressed, down, pointer) = ui.input(|input| {
            (
                input.pointer.primary_pressed(),
                input.pointer.primary_down(),
                input.pointer.interact_pos(),
            )
        });
        let Some(pos) = pointer else {
            return;
        };
        let over = ui.rect_contains_pointer(rect.intersect(ui.clip_rect()));
        if over {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
        }
        let point = || TextPoint {
            block,
            char: (galley.cursor_from_pos(pos - rect.min).index.0 as u32).min(len),
        };
        match self.tool {
            Tool::Pen if pressed && over => {
                let from = point();
                self.selection = Some(Selection {
                    chapter,
                    from,
                    to: from,
                });
            }
            Tool::Pen if down && pos.y >= rect.top() => {
                if let Some(selection) = &mut self.selection {
                    selection.to = point();
                }
            }
            Tool::Eraser if down && over => {
                let Some(list) = highlights.get_mut(doc) else {
                    return;
                };
                let local = pos - rect.min.to_vec2();
                let before = list.len();
                list.retain(|mark| {
                    let hit = mark.chapter == chapter
                        && mark.block == block
                        && mark.len == len
                        && text_rects(galley, mark.start, mark.end)
                            .iter()
                            .any(|rect| rect.contains(local));
                    !hit
                });
                self.changed |= list.len() != before;
                if list.is_empty() {
                    highlights.remove(doc);
                }
            }
            _ => {}
        }
    }

    /// Pinta, detrás del texto, lo resaltado de un bloque.
    pub fn paint_text(
        &self,
        painter: &egui::Painter,
        origin: Pos2,
        place: &TextBlock,
        highlights: &TextHighlights,
    ) {
        let TextBlock {
            doc,
            chapter,
            block,
            len,
            galley,
        } = *place;
        let paint = |start: u32, end: u32, color: Color32| {
            for rect in text_rects(galley, start, end) {
                painter.rect_filled(rect.translate(origin.to_vec2()), 2.0, color);
            }
        };
        for mark in highlights.get(doc).into_iter().flatten() {
            if mark.chapter == chapter && mark.block == block && mark.len == len {
                paint(mark.start, mark.end, fill(mark.color, mark.opacity));
            }
        }
        if let Some(selection) = self.selection
            && selection.chapter == chapter
            && let Some((start, end)) = span(selection, block, len)
        {
            paint(start, end, fill(self.color, self.opacity));
        }
    }

    /// Guarda la selección al soltar el botón, un tramo por bloque. `lengths`
    /// tiene las letras de cada bloque del capítulo, 0 si no es texto.
    pub fn finish_text(
        &mut self,
        ctx: &Context,
        doc: &str,
        chapter: u32,
        lengths: impl Fn() -> Vec<u32>,
        highlights: &mut TextHighlights,
    ) {
        if ctx.input(|input| input.pointer.primary_down()) {
            return;
        }
        let Some(selection) = self.selection.take() else {
            return;
        };
        if selection.chapter != chapter || selection.from == selection.to {
            return;
        }
        for (block, len) in lengths().into_iter().enumerate() {
            let block = block as u32;
            if let Some((start, end)) = span(selection, block, len) {
                highlights
                    .entry(doc.to_owned())
                    .or_default()
                    .push(TextHighlight {
                        chapter,
                        block,
                        start,
                        end,
                        len,
                        color: self.color,
                        opacity: self.opacity,
                    });
                self.changed = true;
            }
        }
    }

    /// Borra lo resaltado de un capítulo.
    pub fn clear_text(&mut self, highlights: &mut TextHighlights, doc: &str, chapter: u32) {
        let Some(list) = highlights.get_mut(doc) else {
            return;
        };
        let before = list.len();
        list.retain(|mark| mark.chapter != chapter);
        self.changed |= list.len() != before;
        if list.is_empty() {
            highlights.remove(doc);
        }
    }

    pub fn on(&self) -> bool {
        self.tool != Tool::Off
    }

    /// Pinta los trazos de una página ya dibujada y atiende el puntero sobre
    /// ella.
    pub fn page(
        &mut self,
        ui: &Ui,
        place: Placement,
        doc: &str,
        page: u32,
        highlights: &mut Highlights,
    ) {
        let ctx = ui.ctx();
        let aspect = place.aspect();
        let (pressed, down, pointer) = ctx.input(|input| {
            (
                input.pointer.primary_pressed(),
                input.pointer.primary_down(),
                input.pointer.interact_pos(),
            )
        });
        let visible = place.rect.intersect(ui.clip_rect());
        let over = self.on() && ui.rect_contains_pointer(visible);
        if over {
            ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
        }

        match (self.tool, pointer) {
            (Tool::Pen, Some(pos)) if pressed && over => {
                self.stroke = Some((
                    doc.to_owned(),
                    Highlight {
                        page,
                        color: self.color,
                        opacity: self.opacity,
                        width: self.width,
                        aspect,
                        points: vec![place.to_page(pos)],
                    },
                ));
            }
            (Tool::Pen, Some(pos)) if down => {
                if let Some((stroke_doc, stroke)) = &mut self.stroke
                    && stroke_doc == doc
                    && stroke.page == page
                    && stroke.points.len() < MAX_POINTS
                {
                    let point = place.to_page(pos);
                    let last = stroke.points.last().map(|&last| place.to_screen(last));
                    if last.is_none_or(|last| last.distance(place.to_screen(point)) >= 2.0) {
                        stroke.points.push(point);
                    }
                }
            }
            (Tool::Eraser, Some(pos)) if down && over => {
                if let Some(list) = highlights.get_mut(doc) {
                    let before = list.len();
                    list.retain(|mark| {
                        let reach =
                            ERASER + f32::from(mark.width) / SCALE * place.page_width() / 2.0;
                        let points: Vec<_> =
                            mark.points.iter().map(|&p| place.to_screen(p)).collect();
                        let hit = mark.page == page
                            && same_shape(mark.aspect, aspect)
                            && points
                                .windows(2)
                                .any(|pair| distance_to_segment(pos, pair[0], pair[1]) <= reach);
                        !hit
                    });
                    self.changed |= list.len() != before;
                    if list.is_empty() {
                        highlights.remove(doc);
                    }
                }
            }
            _ => {}
        }

        let painter = ui.painter_at(visible);
        let saved = highlights.get(doc).into_iter().flatten();
        let live = self
            .stroke
            .iter()
            .filter(|(stroke_doc, _)| stroke_doc == doc)
            .map(|(_, stroke)| stroke);
        for mark in saved.chain(live) {
            if mark.page != page || !same_shape(mark.aspect, aspect) || mark.points.len() < 2 {
                continue;
            }
            let (r, g, b) = COLORS[usize::from(mark.color) % COLORS.len()];
            let alpha = (u16::from(mark.opacity.min(100)) * 255 / 100) as u8;
            let width = f32::from(mark.width) / SCALE * place.page_width();
            painter.add(Shape::line(
                mark.points.iter().map(|&p| place.to_screen(p)).collect(),
                Stroke::new(width, Color32::from_rgba_unmultiplied(r, g, b, alpha)),
            ));
        }
    }

    /// Guarda el trazo en curso al soltar el botón, aunque su página ya no se
    /// vea.
    pub fn finish(&mut self, ctx: &Context, highlights: &mut Highlights) {
        if ctx.input(|input| input.pointer.primary_down()) {
            return;
        }
        if let Some((doc, mut stroke)) = self.stroke.take() {
            straighten(&mut stroke);
            // Un clic suelto no es un trazo.
            if stroke.points.len() >= 2 {
                highlights.entry(doc).or_default().push(stroke);
                self.changed = true;
            }
        }
    }

    /// Borra los trazos de una página, o de todo el documento con `None`.
    pub fn clear(&mut self, highlights: &mut Highlights, doc: &str, page: Option<u32>) {
        let Some(list) = highlights.get_mut(doc) else {
            return;
        };
        let before = list.len();
        list.retain(|mark| page.is_some_and(|page| mark.page != page));
        self.changed |= list.len() != before;
        if list.is_empty() {
            highlights.remove(doc);
        }
    }
}

/// Qué parte de un bloque cae dentro de la selección.
fn span(selection: Selection, block: u32, len: u32) -> Option<(u32, u32)> {
    let first = selection.from.min(selection.to);
    let last = selection.from.max(selection.to);
    if block < first.block || block > last.block {
        return None;
    }
    let start = if block == first.block { first.char } else { 0 };
    let end = if block == last.block { last.char } else { len };
    (start < end).then_some((start, end.min(len)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::vec2;

    fn stroke(points: Vec<(u16, u16)>) -> Highlight {
        Highlight {
            page: 0,
            color: 0,
            opacity: 40,
            width: WIDTHS[1],
            aspect: 1500,
            points,
        }
    }

    #[test]
    fn points_survive_zoom_and_crop() {
        let full = Placement {
            rect: Rect::from_min_size(pos2(10.0, 20.0), vec2(400.0, 600.0)),
            uv: Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
        };
        let cropped = Placement {
            rect: Rect::from_min_size(Pos2::ZERO, vec2(640.0, 960.0)),
            uv: Rect::from_min_max(pos2(0.1, 0.1), pos2(0.9, 0.9)),
        };
        let stored = full.to_page(pos2(210.0, 320.0));
        assert_eq!(stored, (5000, 5000));
        assert!(cropped.to_screen(stored).distance(pos2(320.0, 480.0)) < 0.1);
        assert_eq!(full.aspect(), 1500);
        assert_eq!(cropped.aspect(), 1500);
        assert!(same_shape(1500, 1520));
        assert!(!same_shape(1500, 700));
    }

    #[test]
    fn a_nearly_flat_stroke_becomes_a_straight_underline() {
        let mut flat = stroke(vec![(1000, 3000), (2000, 3050), (4000, 2980)]);
        straighten(&mut flat);
        assert_eq!(flat.points, vec![(1000, 3010), (4000, 3010)]);
        let mut curve = stroke(vec![(1000, 3000), (2000, 3900), (4000, 3000)]);
        straighten(&mut curve);
        assert_eq!(curve.points.len(), 3);
    }

    #[test]
    fn a_selection_covers_whole_middle_blocks_in_either_direction() {
        let point = |block, char| TextPoint { block, char };
        let selection = Selection {
            chapter: 0,
            from: point(3, 4),
            to: point(1, 7),
        };
        assert_eq!(span(selection, 0, 20), None);
        assert_eq!(span(selection, 1, 20), Some((7, 20)));
        assert_eq!(span(selection, 2, 20), Some((0, 20)));
        assert_eq!(span(selection, 3, 20), Some((0, 4)));
        // Un bloque sin texto no deja marca.
        assert_eq!(span(selection, 2, 0), None);
    }

    #[test]
    fn clearing_a_page_keeps_the_others() {
        let mut highlights = Highlights::new();
        let mut second = stroke(vec![(0, 0), (9, 9)]);
        second.page = 1;
        highlights.insert("a".into(), vec![stroke(vec![(0, 0), (9, 9)]), second]);
        let mut tool = Highlighter::default();
        tool.clear(&mut highlights, "a", Some(0));
        assert_eq!(highlights["a"].len(), 1);
        assert!(tool.changed);
        tool.clear(&mut highlights, "a", None);
        assert!(highlights.is_empty());
    }
}
