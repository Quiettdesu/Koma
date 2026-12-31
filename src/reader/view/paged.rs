//! Modo paginado (manga): un pliego por pantalla, de una o dos páginas.

use eframe::egui::{self, Context, Rect, Ui};

use super::{FALLBACK_ASPECT, PREFETCH_AFTER, ReaderItem, ReaderOutcome, ReaderState};
use crate::core::settings::{Language, PageFit, PagedPrefs};
use crate::ui::Palette;
use crate::ui::widgets::compact_button;
use eframe::egui::containers::menu::MenuButton;

/// Puntos de un panel táctil que equivalen a una muesca de la rueda.
const WHEEL_NOTCH_POINTS: f32 = 50.0;

pub(super) struct PagedState {
    pub(super) prefs: PagedPrefs,
    /// Desplazamiento dentro del pliego; solo lo hay ajustando a lo ancho.
    pub(super) offset: f32,
    max_offset: f32,
    wheel: f32,
    /// El salto de capítulo pendiente es hacia atrás: caer en su última página.
    pub(super) jump_to_last: bool,
}

impl PagedState {
    fn new(prefs: PagedPrefs) -> Self {
        Self {
            prefs,
            offset: 0.0,
            max_offset: 0.0,
            wheel: 0.0,
            jump_to_last: false,
        }
    }
}

/// Teclas ya consumidas por el lector.
#[derive(Default)]
pub(super) struct PagedKeys {
    pub(super) forward: bool,
    pub(super) back: bool,
    pub(super) left: bool,
    pub(super) right: bool,
    pub(super) home: bool,
    pub(super) end: bool,
}

/// `(primera, cantidad)` del pliego que contiene `page`. `aspects` es alto/ancho
/// de cada página. En doble página las apaisadas van solas, y la portada
/// también salvo que se corran las parejas (`shift`).
fn spread_at(page: usize, aspects: &[f32], double: bool, shift: bool) -> (usize, usize) {
    let mut first = 0;
    loop {
        let pair = double
            && (shift || first > 0)
            && first + 1 < aspects.len()
            && aspects[first] >= 1.0
            && aspects[first + 1] >= 1.0;
        let count = if pair { 2 } else { 1 };
        if page < first + count || first + count >= aspects.len() {
            return (first, count);
        }
        first += count;
    }
}

/// Alto común y ancho de cada página del pliego. «Alto» nunca desborda a lo ancho.
fn spread_size(viewport: egui::Vec2, aspects: &[f32], fit: PageFit) -> (f32, Vec<f32>) {
    let widths_per_height: f32 = aspects.iter().map(|aspect| 1.0 / aspect).sum();
    let by_width = viewport.x / widths_per_height;
    let height = match fit {
        PageFit::Width => by_width,
        PageFit::Height => by_width.min(viewport.y),
    };
    (height, aspects.iter().map(|a| height / a).collect())
}

impl ReaderState {
    /// Cambia entre lectura continua (`None`) y paginada.
    pub fn set_paged(&mut self, prefs: Option<PagedPrefs>) {
        match (prefs, self.paged.as_mut()) {
            (Some(prefs), Some(state)) => state.prefs = prefs,
            (Some(prefs), None) => {
                self.paged = Some(PagedState::new(prefs));
                self.key_scroll = 0.0;
                self.zoom_anchor = None;
                self.pending_scroll = None;
                self.restoring = None;
            }
            (None, Some(_)) => {
                self.paged = None;
                self.key_scroll = 0.0;
                self.pending_initial_scroll = Some((self.current_chapter_pos, self.current_page));
                self.initialized = false;
            }
            (None, None) => {}
        }
    }

    /// ¿Son tiras largas (webtoon)? Se mira la página del medio en proporción.
    pub fn is_strip(&self) -> bool {
        // Al abrir solo están medidas las páginas del capítulo abierto, que en
        // una serie no es necesariamente el primero.
        let mut aspects: Vec<f32> = self.aspects.values().copied().collect();
        aspects.sort_by(f32::total_cmp);
        aspects
            .get(aspects.len() / 2)
            .is_some_and(|aspect| *aspect > 2.0)
    }

    fn chapter_aspects(&self, chapter_pos: usize) -> Vec<f32> {
        self.slots()
            .iter()
            .find(|slot| slot.chapter_pos == chapter_pos)
            .map(|slot| {
                slot.page_keys
                    .iter()
                    .map(|key| self.aspects.get(key).copied().unwrap_or(FALLBACK_ASPECT))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Pasa al pliego siguiente o anterior, cruzando capítulos.
    fn turn(&mut self, ctx: &Context, forward: bool) {
        let Some(state) = &self.paged else {
            return;
        };
        let (double, shift) = (state.prefs.double, state.prefs.shift);
        if self.pending_jump_chapter.is_some() {
            return;
        }
        let chapter = self.current_chapter_pos;
        let aspects = self.chapter_aspects(chapter);
        let (first, count) = spread_at(self.current_page, &aspects, double, shift);
        let target = if forward {
            (first + count < aspects.len()).then_some(first + count)
        } else {
            first.checked_sub(1)
        };
        if let Some(page) = target {
            self.current_page = page;
            self.key_scroll = 0.0;
            if let Some(state) = self.paged.as_mut() {
                // Al retroceder se entra por el final de la página anterior.
                state.offset = if forward { 0.0 } else { f32::MAX };
            }
            ctx.request_repaint();
        } else if forward {
            if chapter + 1 < self.chapter_count() {
                self.request_jump(chapter + 1, ctx);
            }
        } else if chapter > 0 {
            self.request_jump(chapter - 1, ctx);
            if let Some(state) = self.paged.as_mut() {
                state.jump_to_last = true;
            }
        }
    }

    /// Avanza dentro de la página y, al llegar al borde, pasa de pliego.
    fn advance(&mut self, ctx: &Context, forward: bool, delta: f32) {
        let Some(state) = &self.paged else {
            return;
        };
        let position = state.offset + self.key_scroll;
        if forward && position < state.max_offset - 1.0 {
            self.key_scroll += delta;
        } else if !forward && position > 1.0 {
            self.key_scroll -= delta;
        } else {
            self.turn(ctx, forward);
        }
        ctx.request_repaint();
    }

    pub(super) fn paged_keys(&mut self, ctx: &Context, keys: PagedKeys) {
        let Some(rtl) = self.paged.as_ref().map(|state| state.prefs.rtl) else {
            return;
        };
        let step = self.last_viewport_height.max(100.0) * self.scroll_step;
        if keys.home || keys.end {
            let pages = self.chapter_aspects(self.current_chapter_pos).len();
            self.current_page = if keys.end { pages.saturating_sub(1) } else { 0 };
            self.key_scroll = 0.0;
            if let Some(state) = self.paged.as_mut() {
                state.offset = 0.0;
            }
        } else if keys.left || keys.right {
            self.turn(ctx, keys.left == rtl);
        } else if keys.forward || keys.back {
            self.advance(ctx, keys.forward, step);
        }
    }

    /// La rueda desplaza la página y, ya en el borde, pasa de pliego.
    pub(super) fn paged_wheel(&mut self, ctx: &Context) {
        let area = self.last_viewport_rect;
        // La rueda sobre los controles o un menú no pasa de página.
        let off_page = ctx
            .input(|input| input.pointer.hover_pos())
            .is_some_and(|p| {
                !area.contains(p)
                    || ctx
                        .layer_id_at(p)
                        .is_some_and(|layer| layer.order >= egui::Order::Foreground)
            });
        if off_page {
            return;
        }
        let events: Vec<(egui::MouseWheelUnit, f32)> = ctx.input(|input| {
            input
                .events
                .iter()
                .filter_map(|event| match event {
                    egui::Event::MouseWheel {
                        unit,
                        delta,
                        modifiers,
                        ..
                    } if !modifiers.ctrl && !modifiers.command && delta.y != 0.0 => {
                        Some((*unit, delta.y))
                    }
                    _ => None,
                })
                .collect()
        });
        for (unit, delta) in events {
            let Some(state) = &self.paged else {
                return;
            };
            let forward = delta < 0.0;
            let position = state.offset + self.key_scroll;
            let can_scroll = if forward {
                position < state.max_offset - 1.0
            } else {
                position > 1.0
            };
            let (notches, points) = match unit {
                egui::MouseWheelUnit::Point => (delta / WHEEL_NOTCH_POINTS, delta),
                _ => (
                    delta,
                    delta * self.last_viewport_height.max(100.0) * self.wheel_step,
                ),
            };
            let mut turn = false;
            if let Some(state) = self.paged.as_mut() {
                if can_scroll {
                    self.key_scroll -= points;
                    state.wheel = 0.0;
                } else {
                    if state.wheel * -notches < 0.0 {
                        state.wheel = 0.0;
                    }
                    state.wheel -= notches;
                    turn = state.wheel.abs() >= 0.999;
                    if turn {
                        state.wheel = 0.0;
                    }
                }
            }
            if turn {
                self.turn(ctx, forward);
            }
            ctx.request_repaint();
        }
    }

    pub(super) fn show_paged(
        &mut self,
        ui: &mut Ui,
        ctx: &Context,
        lang: Language,
        outcome: &mut ReaderOutcome,
    ) {
        self.poll_remote_results(ctx);
        self.poll_local(ctx, lang, outcome);
        self.poll_chapter_fetches(lang, outcome);

        if let Some(target) = self.pending_jump_chapter {
            let pages = self.chapter_aspects(target).len();
            if pages > 0 {
                self.pending_jump_chapter = None;
                self.current_chapter_pos = target;
                self.current_page = 0;
                if let Some(state) = self.paged.as_mut() {
                    state.offset = 0.0;
                    if std::mem::take(&mut state.jump_to_last) {
                        self.current_page = pages - 1;
                        state.offset = f32::MAX;
                    }
                }
            }
        }

        let Some(prefs) = self.paged.as_ref().map(|state| state.prefs) else {
            return;
        };
        let chapter = self.current_chapter_pos;
        let aspects = self.chapter_aspects(chapter);
        if aspects.is_empty() {
            return;
        }
        let page = self.current_page.min(aspects.len() - 1);
        let (first, count) = spread_at(page, &aspects, prefs.double, prefs.shift);
        let Some(first_item) = self.page_item(chapter, first) else {
            return;
        };

        let mut viewport = ui.available_size();
        if prefs.fit == PageFit::Width {
            viewport.x -= ui.spacing().scroll.allocated_width();
        }
        let viewport = viewport.max(egui::vec2(64.0, 64.0));
        // El pliego se arma con las páginas enteras y se mide ya recortado.
        let shown: Vec<f32> = self.items[first_item..first_item + count]
            .iter()
            .map(|item| match item {
                ReaderItem::Page { key, .. } => self.page_aspect(*key),
                _ => FALLBACK_ASPECT,
            })
            .collect();
        let (height, mut widths) = spread_size(viewport, &shown, prefs.fit);
        let max_offset = (height - viewport.y).max(0.0);
        let mut key_step = self.take_key_scroll(ctx);
        let offset = self.paged.as_ref().map_or(0.0, |state| state.offset);
        let mut turn = false;
        let last_item = first_item + count - 1;
        if self.auto.on
            && self.pending_jump_chapter.is_none()
            && self.pages_ready(first_item..=last_item)
        {
            let seconds = self.view.auto_seconds;
            if offset < max_offset - 1.0 {
                key_step += self.auto.glide(ctx, viewport.y, seconds);
            } else if first + count >= aspects.len()
                && (chapter + 1 >= self.chapter_count() || self.chapter_failed(chapter + 1))
            {
                self.auto.on = false;
            } else {
                turn = self.auto.rest(ctx, (chapter, first), seconds);
            }
        }
        let offset = (offset.min(max_offset) + key_step).clamp(0.0, max_offset);

        let mut order: Vec<usize> = (0..count).collect();
        if prefs.rtl {
            order.reverse();
            widths.reverse();
        }

        let output = egui::ScrollArea::vertical()
            .id_salt("koma_reader_paged")
            .auto_shrink([false, false])
            .content_margin(egui::Margin::ZERO)
            .scroll_source(egui::scroll_area::ScrollSource::SCROLL_BAR)
            .animated(false)
            .vertical_scroll_offset(offset)
            .show(ui, |ui| {
                let size = egui::vec2(ui.available_width(), height.max(viewport.y));
                let (area, response) = ui.allocate_exact_size(size, egui::Sense::click());
                let painter = ui.painter_at(area);
                let mut left = area.center().x - widths.iter().sum::<f32>() * 0.5;
                for (&slot, &width) in order.iter().zip(&widths) {
                    let top = area.center().y - height * 0.5;
                    let rect =
                        Rect::from_min_size(egui::pos2(left, top), egui::vec2(width, height));
                    left += width;
                    self.draw_page_marked(ui, &painter, first_item + slot, rect, lang);
                }
                response
                    .clicked()
                    .then_some(())
                    // Con el resaltador, un clic no pasa de página.
                    .filter(|_| !self.highlighter.on())
                    .is_some()
                    .then(|| response.interact_pointer_pos())
                    .flatten()
                    .map(|position| position.x < area.center().x)
            });

        self.last_viewport_rect = output.inner_rect;
        self.last_viewport_height = output.inner_rect.height();
        if let Some(state) = self.paged.as_mut() {
            state.offset = output.state.clamped_offset().y.clamp(0.0, max_offset);
            state.max_offset = max_offset;
        }

        self.ensure_pages_loaded(ctx, first_item, last_item);
        if first + count + PREFETCH_AFTER >= aspects.len() && chapter + 1 < self.chapter_count() {
            self.prefetch_chapter(chapter + 1, ctx);
        }
        // Paginado no guarda altura dentro de la página.
        self.permille = 0;
        // La última visible cuenta como leída, pero la posición es la primera:
        // así no se saltea ninguna si la segunda resulta apaisada al cargar.
        self.report_page(last_item, outcome);
        self.current_page = first;

        if let Some(clicked_left) = output.inner {
            self.turn(ctx, clicked_left == prefs.rtl);
        } else if turn {
            self.turn(ctx, true);
        }
    }

    /// Controles de la barra para el modo actual. Devuelve el modo pedido.
    pub(super) fn mode_controls(
        &self,
        ui: &mut Ui,
        lang: Language,
        palette: &Palette,
    ) -> Option<Option<PagedPrefs>> {
        let mut request = None;
        let paged = self.paged.as_ref().map(|state| state.prefs);
        let button = |ui: &mut Ui, label: &str, hover: &str| {
            ui.add(compact_button(label, palette))
                .on_hover_text(hover)
                .clicked()
        };
        let mode = if paged.is_some() {
            lang.pick("Paginado", "Paged")
        } else {
            lang.pick("Continuo", "Continuous")
        };
        if button(
            ui,
            mode,
            lang.pick("Cambiar modo de lectura", "Switch reading mode"),
        ) {
            request = Some(match paged {
                Some(_) => None,
                None => Some(PagedPrefs::default()),
            });
        }
        let Some(prefs) = paged else {
            return request;
        };
        let direction = if prefs.rtl {
            lang.pick("Der. a izq.", "Right to left")
        } else {
            lang.pick("Izq. a der.", "Left to right")
        };
        if button(
            ui,
            direction,
            lang.pick("Cambiar dirección", "Change direction"),
        ) {
            request = Some(Some(PagedPrefs {
                rtl: !prefs.rtl,
                ..prefs
            }));
        }
        // (etiqueta, doble, portada en pareja)
        let layouts = [
            (lang.pick("Una página", "Single page"), false, false),
            (lang.pick("Dos páginas", "Two pages"), true, true),
            (
                lang.pick("Dos páginas, portada sola", "Two pages, cover alone"),
                true,
                false,
            ),
        ];
        let current = layouts
            .iter()
            .find(|(_, double, shift)| {
                *double == prefs.double && (!prefs.double || *shift == prefs.shift)
            })
            .map_or("", |layout| layout.0);
        let hint = format!(
            "{} ({}: {})",
            lang.pick("Páginas por pantalla", "Pages per screen"),
            lang.pick("correr las parejas", "shift the page pairs"),
            self.keys
                .get(crate::reader::keys::Action::Shift)
                .symbol_or_name()
        );
        MenuButton::from_button(compact_button(current, palette))
            .ui(ui, |ui| {
                for (label, double, shift) in layouts {
                    if ui.selectable_label(label == current, label).clicked() {
                        request = Some(Some(PagedPrefs {
                            double,
                            shift,
                            ..prefs
                        }));
                    }
                }
            })
            .0
            .on_hover_text(hint);
        let (fit, other) = match prefs.fit {
            PageFit::Height => (lang.pick("Ajustar: alto", "Fit: height"), PageFit::Width),
            PageFit::Width => (lang.pick("Ajustar: ancho", "Fit: width"), PageFit::Height),
        };
        if button(ui, fit, lang.pick("Cambiar ajuste", "Change fit")) {
            request = Some(Some(PagedPrefs {
                fit: other,
                ..prefs
            }));
        }
        request
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn double_page_keeps_cover_and_wide_pages_alone() {
        let aspects = [1.4, 1.4, 1.4, 0.7, 1.4, 1.4, 1.4];
        let spreads: Vec<_> = (0..7)
            .map(|p| spread_at(p, &aspects, true, false))
            .collect();
        assert_eq!(
            spreads,
            [(0, 1), (1, 2), (1, 2), (3, 1), (4, 2), (4, 2), (6, 1)]
        );
        assert_eq!(spread_at(2, &aspects, false, false), (2, 1));
        // Corridas una página: la portada entra en pareja.
        assert_eq!(spread_at(1, &aspects, true, true), (0, 2));
        assert_eq!(spread_at(4, &aspects, true, true), (4, 2));
    }

    #[test]
    fn fit_height_never_overflows_sideways() {
        let screen = egui::vec2(1000.0, 800.0);
        let (height, widths) = spread_size(screen, &[1.6], PageFit::Height);
        assert_eq!((height, widths), (800.0, vec![500.0]));
        let (height, widths) = spread_size(screen, &[1.6], PageFit::Width);
        assert_eq!((height, widths), (1600.0, vec![1000.0]));
        // Dos páginas que a todo lo alto no entran: se achican.
        let (height, widths) = spread_size(screen, &[1.0, 1.0], PageFit::Height);
        assert_eq!((height, widths), (500.0, vec![500.0, 500.0]));
    }
}
