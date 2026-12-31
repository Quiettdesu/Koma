//! Vista de lectura de libros EPUB: texto en una columna, por capítulos.
//!
//! El ZIP se lee y se interpreta en hilos; la interfaz solo compone texto.

use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::{Arc, mpsc};

use eframe::egui::{
    self, Color32, Context, FontId, Rect, RichText, Stroke, TextFormat, TextureHandle, Ui, pos2,
    text::LayoutJob, vec2,
};
use image::RgbaImage;

use crate::core::models::LibraryItem;
use crate::core::settings::{BOOK_FONT_SIZES, BOOK_LINE_SPACINGS, BookStyle, Language, ReaderView};
use crate::core::storage::path_from_storage;
use crate::core::workers::BgPool;
use crate::reader::epub::{Block, Chapter, EpubDoc, TextKind};
use crate::reader::highlight::{Clear, Highlighter, TextBlock, TextHighlights, Tool};
use crate::reader::keys::{Action, Keys};
use crate::reader::options::{AutoScroll, Controls, ViewExtras, overlay, view_menu};
use crate::reader::view::{truncate_chars, wheel_multiplier};
use crate::ui::text::{bold_font, book_font};
use crate::ui::theme::{Palette, paper};
use crate::ui::widgets::{compact_button, secondary_button, stepper};
use crate::ui::window::window_buttons;

const SIDE_MARGIN: f32 = 24.0;
/// Espacio arriba del capítulo, y abajo con el botón del siguiente.
const TOP_MARGIN: f32 = 40.0;
const BOTTOM_MARGIN: f32 = 120.0;
const MAX_IMAGE_SIDE: u32 = 2048;
const ZOOM_STEP_LN: f32 = 0.1;

#[derive(Debug, Default)]
pub struct BookOutcome {
    pub back: bool,
    /// Cambió lo resaltado: hay que guardarlo.
    pub highlights_changed: bool,
    /// El libro no se pudo abrir: la app avisa y cierra la vista.
    pub failed: Option<String>,
    /// Capítulo, total de capítulos y milésimas leídas del capítulo.
    pub progress: Option<(u32, u32, u16)>,
}

/// Dónde ubicarse al terminar de cargar un capítulo.
#[derive(Debug, Clone, PartialEq)]
enum Target {
    Fraction(f32),
    Anchor(String),
}

enum Message {
    Doc(Result<Arc<EpubDoc>, String>),
    Chapter(u64, Result<Chapter, String>),
    Image(String, Result<RgbaImage, String>),
}

enum Picture {
    Loading,
    Ready(TextureHandle),
    Failed,
}

/// Posición vertical de cada bloque para un ancho y estilo dados.
#[derive(Default)]
struct Layout {
    key: Option<(u32, BookStyle, u32, u32)>,
    tops: Vec<f32>,
    heights: Vec<f32>,
    total: f32,
}

impl Layout {
    fn block_at(&self, y: f32) -> usize {
        self.tops.partition_point(|top| *top <= y).saturating_sub(1)
    }

    fn range(&self, from: f32, to: f32) -> Range<usize> {
        let first = self.block_at(from);
        first..self.tops.partition_point(|top| *top < to).max(first)
    }

    /// Posición como bloque y parte de él, que sobrevive a un cambio de letra.
    fn position(&self, y: f32) -> (usize, f32) {
        let block = self.block_at(y);
        let top = self.tops.get(block).copied().unwrap_or_default();
        let height = self.heights.get(block).copied().unwrap_or_default();
        (block, (y - top) / height.max(1.0))
    }

    fn offset(&self, (block, part): (usize, f32)) -> f32 {
        let top = self.tops.get(block).copied().unwrap_or_default();
        let height = self.heights.get(block).copied().unwrap_or_default();
        top + part * height.max(1.0)
    }
}

pub struct BookReader {
    item: LibraryItem,
    /// La app ya registró esta apertura en el Historial.
    pub in_history: bool,
    doc: Option<Arc<EpubDoc>>,
    chapter: usize,
    content: Option<Result<Chapter, String>>,
    layout: Layout,
    pictures: HashMap<String, Picture>,
    target: Option<Target>,
    offset: f32,
    max_offset: f32,
    viewport_height: f32,
    key_scroll: f32,
    wheel_in_lines: bool,
    zoom_accum: f32,
    auto: AutoScroll,
    controls: Controls,
    highlighter: Highlighter,
    /// Texto resaltado; la app lo presta en cada frame, como `view`.
    pub highlights: TextHighlights,
    /// Segundos por pantalla del avance automático; la app los guarda.
    /// Opciones de vista comunes con el lector de páginas.
    pub view: ReaderView,
    pub keys: Keys,
    /// Frames que lleva abierto el índice: al abrirse muestra el capítulo actual.
    toc_frames: u8,
    /// Descarta capítulos pedidos antes que el actual.
    generation: u64,
    pool: BgPool,
    tx: mpsc::Sender<Message>,
    rx: mpsc::Receiver<Message>,
}

impl BookReader {
    pub fn open(ctx: &Context, item: LibraryItem) -> Self {
        let (tx, rx) = mpsc::channel();
        let pool = BgPool::new(2, "reader-book");
        let path: PathBuf = path_from_storage(&item.path);
        let (sender, repaint) = (tx.clone(), ctx.clone());
        pool.spawn(move || {
            let _ = sender.send(Message::Doc(EpubDoc::open(&path).map(Arc::new)));
            repaint.request_repaint();
        });
        Self {
            chapter: item.last_page as usize,
            target: Some(Target::Fraction(f32::from(item.chapter_permille) / 1000.0)),
            item,
            in_history: false,
            doc: None,
            content: None,
            layout: Layout::default(),
            pictures: HashMap::new(),
            offset: 0.0,
            max_offset: 0.0,
            viewport_height: 0.0,
            key_scroll: 0.0,
            wheel_in_lines: false,
            zoom_accum: 0.0,
            auto: AutoScroll::default(),
            controls: Controls::default(),
            highlighter: Highlighter::default(),
            highlights: TextHighlights::new(),
            view: ReaderView::default(),
            keys: Keys::default(),
            toc_frames: 0,
            generation: 0,
            pool,
            tx,
            rx,
        }
    }

    pub fn item_id(&self) -> &str {
        &self.item.id
    }

    fn poll(&mut self, ctx: &Context, outcome: &mut BookOutcome) {
        while let Ok(message) = self.rx.try_recv() {
            match message {
                Message::Doc(Ok(doc)) => {
                    let chapter = self.chapter.min(doc.chapters.len().saturating_sub(1));
                    let target = self.target.take();
                    self.doc = Some(doc);
                    self.go_to(ctx, chapter, target.unwrap_or(Target::Fraction(0.0)));
                }
                Message::Doc(Err(error)) => outcome.failed = Some(error),
                Message::Chapter(generation, result) if generation == self.generation => {
                    self.content = Some(result);
                    self.layout = Layout::default();
                }
                Message::Chapter(..) => {}
                Message::Image(entry, result) => {
                    // Si ya quedó lejos, no ocupa memoria de video.
                    if let Some(slot) = self.pictures.get_mut(&entry) {
                        *slot = match result {
                            Ok(rgba) => {
                                let size = [rgba.width() as usize, rgba.height() as usize];
                                let image =
                                    egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
                                Picture::Ready(ctx.load_texture(
                                    &entry,
                                    image,
                                    egui::TextureOptions::LINEAR,
                                ))
                            }
                            Err(_) => Picture::Failed,
                        };
                    }
                }
            }
        }
    }

    /// Va a un capítulo; si ya es el actual, solo se mueve dentro de él.
    fn go_to(&mut self, ctx: &Context, chapter: usize, target: Target) {
        let Some(doc) = self.doc.clone() else {
            return;
        };
        if chapter >= doc.chapters.len() {
            return;
        }
        self.key_scroll = 0.0;
        self.target = Some(target);
        ctx.request_repaint();
        if chapter == self.chapter && matches!(self.content, Some(Ok(_))) {
            return;
        }
        self.chapter = chapter;
        self.content = None;
        self.pictures.clear();
        self.generation += 1;
        let generation = self.generation;
        let (sender, repaint) = (self.tx.clone(), ctx.clone());
        self.pool.spawn(move || {
            let _ = sender.send(Message::Chapter(generation, doc.chapter(chapter)));
            repaint.request_repaint();
        });
    }

    fn step_chapter(&mut self, ctx: &Context, forward: bool, target: f32) {
        let next = if forward {
            self.chapter.checked_add(1)
        } else {
            self.chapter.checked_sub(1)
        };
        if let Some(next) = next {
            self.go_to(ctx, next, Target::Fraction(target));
        }
    }

    fn chapter_count(&self) -> usize {
        self.doc.as_ref().map_or(0, |doc| doc.chapters.len())
    }

    /// Entrada del índice que se está leyendo.
    fn toc_index(&self) -> Option<usize> {
        let anchors = match &self.content {
            Some(Ok(chapter)) => Some(&chapter.anchors),
            _ => None,
        };
        // Con un margen, porque un salto deja el título apenas debajo del borde.
        let block = self.layout.block_at(self.offset + TOP_MARGIN);
        self.doc.as_ref()?.toc.iter().rposition(|entry| {
            let start = entry
                .anchor
                .as_ref()
                .and_then(|anchor| anchors?.get(anchor).copied())
                .unwrap_or_default();
            entry.chapter < self.chapter || (entry.chapter == self.chapter && start <= block)
        })
    }

    pub fn go_to_mark(&mut self, ctx: &Context, chapter: u32, permille: u16) {
        let chapter = (chapter as usize).min(self.chapter_count().saturating_sub(1));
        self.go_to(ctx, chapter, Target::Fraction(f32::from(permille) / 1000.0));
    }

    pub fn progress(&self) -> Option<(u32, u32, u16)> {
        if self.target.is_some() || !matches!(self.content, Some(Ok(_))) {
            return None;
        }
        let total = self.chapter_count();
        let permille = if self.max_offset > 0.5 {
            (self.offset / self.max_offset * 1000.0).round() as u16
        } else if self.chapter + 1 == total {
            1000
        } else {
            0
        };
        Some((self.chapter as u32, total as u32, permille.min(1000)))
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        style: &mut BookStyle,
        steps: (f32, f32),
        back_label: &str,
        lang: Language,
        palette: &Palette,
    ) -> BookOutcome {
        let ctx = ui.ctx().clone();
        let mut outcome = BookOutcome::default();
        self.poll(&ctx, &mut outcome);
        self.handle_keys(&ctx, style, steps.0, &mut outcome);
        // El texto ocupa toda la ventana; los controles flotan encima.
        // El fondo elegido solo cambia la hoja; las barras siguen el tema.
        let sheet = paper(self.view.background).map_or(*palette, |paper| Palette {
            panel_bg: paper.bg,
            text: paper.text,
            muted: paper.muted,
            ..*palette
        });
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(sheet.panel_bg))
            .show(ui, |ui| {
                // Sin sombras en los bordes: se ve la página y nada más.
                ui.spacing_mut().scroll.fade.strength = 0.0;
                self.show_chapter(ui, *style, steps.1, lang, &sheet)
            });
        self.highlight_tools(&ctx, lang, palette);
        outcome.highlights_changed = std::mem::take(&mut self.highlighter.changed);
        if self.controls.update(&ctx, &self.keys, false) {
            self.show_bar(&ctx, style, back_label, lang, palette, &mut outcome);
        } else {
            // Sin barra no hay índice abierto que se quede con las teclas.
            self.toc_frames = 0;
        }
        outcome.progress = self.progress();
        outcome
    }

    /// Guarda la selección que se soltó y muestra la barra del resaltador.
    fn highlight_tools(&mut self, ctx: &Context, lang: Language, palette: &Palette) {
        let (doc, chapter) = (&self.item.id, self.chapter as u32);
        let content = &self.content;
        let lengths = || match content {
            Some(Ok(content)) => content.blocks.iter().map(text_len).collect(),
            _ => Vec::new(),
        };
        self.highlighter
            .finish_text(ctx, doc, chapter, lengths, &mut self.highlights);
        let solid = self.view.solid_bars;
        let clear = self.highlighter.toolbar(ctx, solid, true, lang, palette);
        if clear == Some(Clear::All) {
            self.highlighter
                .clear_text(&mut self.highlights, doc, chapter);
        }
    }

    fn handle_keys(
        &mut self,
        ctx: &Context,
        style: &mut BookStyle,
        scroll_step: f32,
        outcome: &mut BookOutcome,
    ) {
        use egui::{Key, Modifiers};
        // Con el índice abierto, las teclas son del menú (Escape lo cierra).
        if self.toc_frames > 0 {
            return;
        }
        let keys = self.keys;
        let pressed = |modifiers, wanted: &[Key]| {
            ctx.input_mut(|input| {
                wanted
                    .iter()
                    .fold(false, |any, &key| input.consume_key(modifiers, key) | any)
            })
        };
        // También con Ctrl, para que egui no escale toda la interfaz.
        let either =
            |keys: &[Key]| pressed(Modifiers::COMMAND, keys) | pressed(Modifiers::NONE, keys);
        if either(&[Key::Plus, Key::Equals]) {
            style.font_size += 1.0;
        }
        if either(&[Key::Minus]) {
            style.font_size -= 1.0;
        }
        if either(&[Key::Num0]) {
            style.font_size = BookStyle::default().font_size;
        }
        let up = pressed(Modifiers::SHIFT, &[Key::Space])
            | pressed(
                Modifiers::NONE,
                &[keys.get(Action::Up), Key::ArrowUp, Key::PageUp],
            );
        let down = pressed(
            Modifiers::NONE,
            &[
                keys.get(Action::Down),
                Key::ArrowDown,
                Key::PageDown,
                Key::Space,
            ],
        );
        let home = pressed(Modifiers::NONE, &[Key::Home]);
        let end = pressed(Modifiers::NONE, &[Key::End]);
        let left = pressed(Modifiers::NONE, &[Key::ArrowLeft]);
        let right = pressed(Modifiers::NONE, &[Key::ArrowRight]);
        let next = pressed(Modifiers::NONE, &[keys.get(Action::NextChapter)]);
        let previous = pressed(Modifiers::NONE, &[keys.get(Action::PreviousChapter)]);
        let fullscreen = ctx.input(|input| input.viewport().fullscreen.unwrap_or(false));
        if pressed(Modifiers::NONE, &[keys.get(Action::Fullscreen)]) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!fullscreen));
        }
        self.auto
            .handle_keys(ctx, &keys, &mut self.view.auto_seconds);
        // Con el menú abierto, Escape solo lo cierra.
        if !egui::Popup::is_any_open(ctx) && pressed(Modifiers::NONE, &[Key::Escape]) {
            if self.highlighter.on() {
                self.highlighter.tool = Tool::Off;
            } else if fullscreen {
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
            } else {
                outcome.back = true;
            }
        }

        self.zoom_accum += ctx.input(|input| input.zoom_delta()).ln();
        let zoom_steps = (self.zoom_accum / ZOOM_STEP_LN).trunc();
        self.zoom_accum -= zoom_steps * ZOOM_STEP_LN;
        style.font_size += zoom_steps;
        style.normalize();

        if self.content.is_none() {
            return;
        }
        if home || end {
            self.target = Some(Target::Fraction(if end { 1.0 } else { 0.0 }));
        } else if left || right || next || previous {
            self.step_chapter(ctx, right || next, 0.0);
        } else if down && self.offset >= self.max_offset - 1.0 {
            self.step_chapter(ctx, true, 0.0);
        } else if up && self.offset <= 1.0 {
            self.step_chapter(ctx, false, 1.0);
        } else if up || down {
            let delta = self.viewport_height.max(100.0) * scroll_step;
            self.key_scroll += if down { delta } else { -delta };
        }
    }

    fn show_bar(
        &mut self,
        ctx: &Context,
        style: &mut BookStyle,
        back_label: &str,
        lang: Language,
        palette: &Palette,
        outcome: &mut BookOutcome,
    ) {
        let total = self.chapter_count();
        let toc_index = self.toc_index();
        let section = |index: usize| format!("{} {}", lang.pick("Sección", "Section"), index + 1);
        let mut jump = None;
        overlay(
            ctx,
            "koma_book_top_bar",
            false,
            self.view.solid_bars,
            palette,
            |ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                ui.horizontal(|ui| {
                    if ui.add(secondary_button(back_label, palette)).clicked() {
                        outcome.back = true;
                    }
                    ui.add_space(6.0);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        window_buttons(ui, palette, lang);
                        ui.add_space(8.0);
                        if total > 0 {
                            ui.label(
                                RichText::new(format!("{} / {total}", self.chapter + 1))
                                    .monospace()
                                    .size(12.5)
                                    .color(palette.text),
                            )
                            .on_hover_text(lang.pick("Capítulo del libro", "Chapter of the book"));
                        }
                        ui.add_space(6.0);
                        let pen = compact_button(lang.pick("Resaltar", "Highlight"), palette);
                        let on = self.highlighter.on();
                        if ui.add(pen.selected(on)).clicked() {
                            self.highlighter.tool = if on { Tool::Off } else { Tool::Pen };
                        }
                        view_menu(
                            ui,
                            lang,
                            palette,
                            &mut self.auto,
                            &mut self.view.auto_seconds,
                            &mut self.view.background,
                            ViewExtras::Book(style),
                            true,
                        );
                        // El título se queda con lo que sobra.
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(truncate_chars(&self.item.title, 42))
                                        .font(bold_font(13.0))
                                        .color(palette.text),
                                )
                                .truncate(),
                            )
                            .on_hover_text(&self.item.title);
                            if let (Some(doc), Some(index)) = (&self.doc, toc_index) {
                                ui.add_space(4.0);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(truncate_chars(&doc.toc[index].title, 40))
                                            .size(12.0)
                                            .color(palette.muted),
                                    )
                                    .truncate(),
                                )
                                .on_hover_text(&doc.toc[index].title);
                            }
                        });
                    });
                });
                ui.horizontal(|ui| {
                    let size = vec2(86.0, 28.0);
                    let previous = compact_button(lang.pick("Anterior", "Previous"), palette);
                    if ui
                        .add_enabled(self.chapter > 0 && total > 0, previous.min_size(size))
                        .clicked()
                    {
                        jump = Some((self.chapter - 1, Target::Fraction(0.0)));
                    }
                    let next = compact_button(lang.pick("Siguiente", "Next"), palette);
                    if ui
                        .add_enabled(self.chapter + 1 < total, next.min_size(size))
                        .clicked()
                    {
                        jump = Some((self.chapter + 1, Target::Fraction(0.0)));
                    }
                    let doc = self.doc.clone();
                    let reveal = self.toc_frames < 3;
                    let menu = ui.menu_button(lang.pick("Índice", "Contents"), |ui| {
                        let Some(doc) = &doc else {
                            return;
                        };
                        egui::ScrollArea::vertical()
                            .max_height(420.0)
                            .show(ui, |ui| {
                                ui.set_min_width(300.0);
                                let mut entry = |depth: usize, title: &str, selected: bool| {
                                    ui.horizontal(|ui| {
                                        ui.add_space(depth as f32 * 14.0);
                                        let title = truncate_chars(title, 60);
                                        let row = ui.selectable_label(selected, title);
                                        if selected && reveal {
                                            row.scroll_to_me(Some(egui::Align::Center));
                                        }
                                        let clicked = row.clicked();
                                        if clicked {
                                            ui.close();
                                        }
                                        clicked
                                    })
                                    .inner
                                };
                                for (index, item) in doc.toc.iter().enumerate() {
                                    if entry(item.depth, &item.title, toc_index == Some(index)) {
                                        let target = item
                                            .anchor
                                            .clone()
                                            .map_or(Target::Fraction(0.0), Target::Anchor);
                                        jump = Some((item.chapter, target));
                                    }
                                }
                                // Hay libros sin índice.
                                if doc.toc.is_empty() {
                                    for index in 0..total {
                                        if entry(0, &section(index), index == self.chapter) {
                                            jump = Some((index, Target::Fraction(0.0)));
                                        }
                                    }
                                }
                            });
                    });
                    self.toc_frames = if menu.inner.is_some() {
                        self.toc_frames.saturating_add(1)
                    } else {
                        0
                    };

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        stepper(
                            ui,
                            &mut style.line_spacing,
                            BOOK_LINE_SPACINGS,
                            0.1,
                            |value| format!("{value:.1}"),
                            [
                                lang.pick("Interlineado", "Line spacing"),
                                lang.pick("Menos interlineado", "Less line spacing"),
                                lang.pick("Más interlineado", "More line spacing"),
                            ],
                            palette,
                        );
                        ui.add_space(12.0);
                        stepper(
                            ui,
                            &mut style.font_size,
                            BOOK_FONT_SIZES,
                            1.0,
                            |value| format!("{value:.0}"),
                            [
                                lang.pick("Letra", "Text size"),
                                lang.pick("Letra más chica", "Smaller text"),
                                lang.pick("Letra más grande", "Larger text"),
                            ],
                            palette,
                        );
                    });
                });
            },
        );
        style.normalize();
        if let Some((chapter, target)) = jump {
            self.go_to(ctx, chapter, target);
        }
    }

    fn show_chapter(
        &mut self,
        ui: &mut Ui,
        style: BookStyle,
        wheel_step: f32,
        lang: Language,
        palette: &Palette,
    ) {
        let ctx = ui.ctx().clone();
        let content = match &self.content {
            Some(Ok(content)) => content,
            Some(Err(error)) => {
                ui.centered_and_justified(|ui| {
                    ui.label(RichText::new(error).color(palette.error));
                });
                return;
            }
            None => {
                ui.centered_and_justified(|ui| ui.spinner());
                return;
            }
        };
        let available = ui.available_size();
        self.viewport_height = available.y;
        let column = (style.font_size * style.width).min(available.x - 2.0 * SIDE_MARGIN);
        let column = column.max(80.0).round();
        let max_image = (available.y * 0.9).max(100.0).round();
        let key = Some((
            column as u32,
            style,
            max_image as u32,
            ctx.pixels_per_point().to_bits(),
        ));
        let mut jump = None;
        if self.layout.key != key {
            // shortcut: compone el capítulo entero al cambiar la letra o el
            // ancho; si un capítulo de varios MB traba, componerlo por partes.
            let position = self.layout.key.map(|_| self.layout.position(self.offset));
            self.layout = lay_out(ui, &content.blocks, style, column, max_image, palette);
            self.layout.key = key;
            jump = position.map(|position| self.layout.offset(position));
        }
        let height = TOP_MARGIN + self.layout.total + BOTTOM_MARGIN;
        self.max_offset = (height - available.y).max(0.0);
        match self.target.take() {
            Some(Target::Fraction(part)) => jump = Some(part * self.max_offset),
            Some(Target::Anchor(anchor)) => {
                let block = content.anchors.get(&anchor).copied().unwrap_or_default();
                let top = self.layout.tops.get(block).copied().unwrap_or_default();
                jump = Some(if block == 0 { 0.0 } else { top - 16.0 });
            }
            None => {}
        }

        if ctx.input(|input| {
            let wheel = |event: &egui::Event| matches!(event, egui::Event::MouseWheel { .. });
            input.events.iter().any(wheel)
        }) {
            self.key_scroll = 0.0;
        }
        if self.key_scroll != 0.0 {
            let dt = ctx.input(|input| input.stable_dt).min(0.1);
            let step = if self.key_scroll.abs() < 1.0 {
                self.key_scroll
            } else {
                self.key_scroll * egui::emath::exponential_smooth_factor(0.90, 0.1, dt)
            };
            self.key_scroll -= step;
            jump = Some(jump.unwrap_or(self.offset) + step);
            ctx.request_repaint();
        }

        let last = self.chapter + 1 >= self.doc.as_ref().map_or(0, |doc| doc.chapters.len());
        let mut turn = false;
        if self.auto.on {
            let offset = jump.unwrap_or(self.offset);
            if offset < self.max_offset - 1.0 {
                jump = Some(offset + self.auto.glide(&ctx, available.y, self.view.auto_seconds));
            } else if last {
                self.auto.on = false;
            } else {
                turn = self
                    .auto
                    .rest(&ctx, (self.chapter, 0), self.view.auto_seconds);
            }
        }

        let multiplier = wheel_multiplier(&ctx, &mut self.wheel_in_lines, available.y, wheel_step);
        let mut scroll = egui::ScrollArea::vertical()
            // Otro capítulo no hereda la posición ni la inercia del anterior.
            .id_salt(("koma_book_scroll", self.generation))
            .auto_shrink([false, false])
            .content_margin(egui::Margin::ZERO)
            .animated(false)
            .wheel_scroll_multiplier(egui::Vec2::splat(multiplier));
        if let Some(offset) = jump {
            scroll = scroll.vertical_scroll_offset(offset.clamp(0.0, self.max_offset));
        }

        if self.highlighter.on() {
            // Arrastrar marca; se sigue avanzando con rueda, teclas y barra.
            scroll = scroll.scroll_source(egui::scroll_area::ScrollSource {
                drag: egui::scroll_area::DragScroll::Never,
                ..egui::scroll_area::ScrollSource::ALL
            });
        }
        let (highlighter, highlights) = (&mut self.highlighter, &mut self.highlights);
        let (book, chapter) = (&self.item.id, self.chapter as u32);
        let (layout, pictures) = (&self.layout, &mut self.pictures);
        let (doc, pool, tx) = (&self.doc, &self.pool, &self.tx);
        let output = scroll.show_viewport(ui, |ui, viewport| {
            let (_, area) = ui.allocate_space(vec2(available.x, height));
            let left = area.left() + ((available.x - column) / 2.0).round();
            let origin = pos2(left, area.top());

            // Precarga una pantalla alrededor y suelta lo que quedó a tres.
            let near = layout.range(viewport.min.y - available.y, viewport.max.y + available.y);
            let keep = layout.range(
                viewport.min.y - 3.0 * available.y,
                viewport.max.y + 3.0 * available.y,
            );
            let entry_of = |block: &Block| match block {
                Block::Image { entry, size, .. } if size.0 > 0 => Some(entry.clone()),
                _ => None,
            };
            let kept: Vec<_> = content.blocks[keep].iter().filter_map(entry_of).collect();
            pictures.retain(|entry, _| kept.contains(entry));
            for entry in content.blocks[near].iter().filter_map(entry_of) {
                let (Some(doc), false) = (doc, pictures.contains_key(&entry)) else {
                    continue;
                };
                pictures.insert(entry.clone(), Picture::Loading);
                let (doc, sender, repaint) = (Arc::clone(doc), tx.clone(), ui.ctx().clone());
                pool.spawn(move || {
                    let image = doc.image(&entry).map(shrink);
                    let _ = sender.send(Message::Image(entry, image));
                    repaint.request_repaint();
                });
            }

            for index in layout.range(viewport.min.y, viewport.max.y) {
                let rect = Rect::from_min_size(
                    origin + vec2(0.0, layout.tops[index]),
                    vec2(column, layout.heights[index]),
                );
                let block = &content.blocks[index];
                match block {
                    Block::Text { indent, marker, .. } => {
                        let inset = inset(*indent, style);
                        let galley = ui.painter().layout_job(text_job(
                            block,
                            style,
                            column - inset,
                            palette,
                        ));
                        let text_rect = Rect::from_min_size(
                            rect.min + vec2(inset, 0.0),
                            vec2(column - inset, rect.height()),
                        );
                        if let Some(marker) = marker {
                            let mut job = LayoutJob::default();
                            job.append(marker, 0.0, body_format(style, palette.muted));
                            let marker = ui.painter().layout_job(job);
                            let x = text_rect.left() - marker.size().x - style.font_size * 0.4;
                            ui.painter()
                                .galley(pos2(x, rect.top()), marker, palette.muted);
                        }
                        let place = TextBlock {
                            doc: book,
                            chapter,
                            block: index as u32,
                            len: text_len(block),
                            galley: &galley,
                        };
                        highlighter.text_pointer(ui, text_rect, &place, highlights);
                        highlighter.paint_text(ui.painter(), text_rect.min, &place, highlights);
                        let selectable = !highlighter.on();
                        // `Ui::put` centraría los párrafos cortos.
                        let builder = egui::UiBuilder::new()
                            .max_rect(text_rect)
                            .layout(egui::Layout::top_down(egui::Align::Min));
                        ui.scope_builder(builder, |ui| {
                            ui.add(egui::Label::new(galley).selectable(selectable));
                        });
                    }
                    Block::Image { entry, alt, size } if size.0 > 0 => {
                        let size = image_size(*size, column, max_image);
                        let image = Rect::from_center_size(rect.center(), size);
                        if let Some(Picture::Ready(texture)) = pictures.get(entry) {
                            egui::Image::new((texture.id(), size))
                                .alt_text(alt)
                                .paint_at(ui, image);
                        } else {
                            ui.painter().rect_filled(image, 4.0, palette.card_bg);
                        }
                        let response = ui.interact(
                            image,
                            ui.scope_id().with(("image", index)),
                            egui::Sense::hover(),
                        );
                        if !alt.is_empty() {
                            response.on_hover_text(alt);
                        }
                    }
                    Block::Image { alt, .. } => {
                        ui.put(
                            rect,
                            egui::Label::new(RichText::new(alt).color(palette.muted)).truncate(),
                        );
                    }
                    Block::Rule => {
                        let y = rect.center().y;
                        let half = column * 0.15;
                        ui.painter().hline(
                            rect.center().x - half..=rect.center().x + half,
                            y,
                            Stroke::new(1.0, palette.border_strong),
                        );
                    }
                }
            }

            let button = Rect::from_center_size(
                pos2(area.center().x, area.bottom() - BOTTOM_MARGIN / 2.0),
                vec2(180.0, 32.0),
            );
            !last
                && ui.is_rect_visible(button)
                && ui
                    .put(
                        button,
                        secondary_button(lang.pick("Capítulo siguiente", "Next chapter"), palette),
                    )
                    .clicked()
        });
        self.offset = output.state.clamped_offset().y;
        if output.inner || turn {
            self.step_chapter(&ctx, true, 0.0);
        }
    }
}

/// Letras de un bloque de texto.
fn text_len(block: &Block) -> u32 {
    match block {
        Block::Text { spans, .. } => spans
            .iter()
            .map(|span| span.text.chars().count())
            .sum::<usize>() as u32,
        _ => 0,
    }
}

fn shrink(image: RgbaImage) -> RgbaImage {
    let side = image.width().max(image.height());
    if side <= MAX_IMAGE_SIDE {
        return image;
    }
    let scaled =
        |value: u32| (u64::from(value) * u64::from(MAX_IMAGE_SIDE) / u64::from(side)).max(1) as u32;
    image::imageops::thumbnail(&image, scaled(image.width()), scaled(image.height()))
}

fn image_size((width, height): (u32, u32), column: f32, max_height: f32) -> egui::Vec2 {
    let size = vec2(width as f32, height as f32);
    size * (column / size.x).min(max_height / size.y).min(1.0)
}

fn inset(indent: u8, style: BookStyle) -> f32 {
    f32::from(indent.min(5)) * style.font_size * 1.5
}

fn body_format(style: BookStyle, color: Color32) -> TextFormat {
    TextFormat {
        font_id: book_font(style.font, style.font_size, false),
        line_height: Some(style.font_size * style.line_spacing),
        color,
        ..Default::default()
    }
}

fn text_job(block: &Block, style: BookStyle, width: f32, palette: &Palette) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = width;
    let Block::Text { kind, spans, .. } = block else {
        return job;
    };
    let scale = match kind {
        TextKind::Heading(1) => 1.7,
        TextKind::Heading(2) => 1.4,
        TextKind::Heading(3) => 1.2,
        TextKind::Preformatted => 0.88,
        _ => 1.0,
    };
    let size = (style.font_size * scale).round();
    for span in spans {
        let mut format = body_format(style, palette.text);
        format.italics = span.italic;
        format.line_height = Some(size * style.line_spacing);
        format.font_id = match kind {
            TextKind::Preformatted => FontId::monospace(size),
            TextKind::Heading(_) => book_font(style.font, size, true),
            _ => book_font(style.font, size, span.bold),
        };
        if matches!(kind, TextKind::Heading(_)) {
            // Un título de varios renglones necesita menos aire que el texto.
            format.line_height = Some(size * style.line_spacing.min(1.35));
        }
        job.append(&span.text, 0.0, format);
    }
    job
}

fn lay_out(
    ui: &Ui,
    blocks: &[Block],
    style: BookStyle,
    column: f32,
    max_image: f32,
    palette: &Palette,
) -> Layout {
    let mut layout = Layout::default();
    let mut y = TOP_MARGIN;
    for (index, block) in blocks.iter().enumerate() {
        let em = style.font_size;
        let (before, height, after) = match block {
            Block::Text {
                kind,
                indent,
                marker,
                ..
            } => {
                let job = text_job(block, style, column - inset(*indent, style), palette);
                let height = ui.painter().layout_job(job).size().y;
                match kind {
                    TextKind::Heading(_) => (em * 1.2, height, em * 0.8),
                    _ if marker.is_some() => (0.0, height, em * 0.35),
                    _ => (0.0, height, em * 0.8),
                }
            }
            Block::Image { size, .. } if size.0 > 0 => {
                (em * 0.4, image_size(*size, column, max_image).y, em * 1.2)
            }
            Block::Image { alt, .. } if alt.is_empty() => (0.0, 0.0, 0.0),
            Block::Image { .. } => (0.0, em * 1.6, em * 0.8),
            Block::Rule => (em * 0.8, 1.0, em * 1.6),
        };
        y += if index == 0 { 0.0 } else { before };
        layout.tops.push(y);
        layout.heights.push(height);
        y += height + after;
    }
    layout.total = y - TOP_MARGIN;
    layout
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reader::epub::write_sample_epub;
    use std::time::{Duration, Instant};

    #[test]
    fn layout_keeps_the_position_when_the_text_grows() {
        let small = Layout {
            tops: vec![40.0, 100.0, 200.0],
            heights: vec![50.0, 90.0, 60.0],
            ..Default::default()
        };
        let large = Layout {
            tops: vec![40.0, 160.0, 360.0],
            heights: vec![100.0, 180.0, 120.0],
            ..Default::default()
        };
        assert_eq!(large.offset(small.position(145.0)), 250.0);
        // El margen de arriba no pertenece a ningún bloque.
        assert_eq!(small.block_at(0.0), 0);
        assert_eq!(small.range(110.0, 201.0), 1..3);
        assert_eq!(Layout::default().range(0.0, 500.0), 0..0);
    }

    fn frame(ctx: &Context, reader: &mut BookReader, events: Vec<egui::Event>) -> BookOutcome {
        let mut outcome = BookOutcome::default();
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(900.0, 360.0))),
            events,
            ..Default::default()
        };
        let mut style = BookStyle::default();
        let mut output = ctx.run_ui(input, |ui| {
            outcome = reader.show(
                ui,
                &mut style,
                (0.85, 0.15),
                "Volver",
                Language::Es,
                &Palette::for_mode(false),
            );
        });
        output.textures_delta.clear();
        outcome
    }

    /// Dibuja hasta que el capítulo esté en pantalla y devuelve el progreso.
    fn settle(ctx: &Context, reader: &mut BookReader) -> (u32, u32, u16) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let outcome = frame(ctx, reader, Vec::new());
            assert_eq!(outcome.failed, None);
            if let Some(progress) = outcome.progress {
                return progress;
            }
            assert!(Instant::now() < deadline, "el capítulo no cargó");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn key(key: egui::Key) -> Vec<egui::Event> {
        vec![egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]
    }

    #[test]
    fn reads_across_chapters_and_restores_the_position() {
        let path = std::env::temp_dir().join(format!("koma-book-{}.epub", std::process::id()));
        write_sample_epub(&path);
        let mut library = crate::core::models::LibraryData::default();
        let mut outcome = crate::core::library::ScanOutcome::default();
        outcome
            .items
            .push(crate::core::library::scan_archive(&path).unwrap());
        crate::core::library::merge_scan(&mut library, &outcome);
        let mut item = library.items[0].clone();

        let ctx = Context::default();
        crate::ui::text::configure_fonts(&ctx);
        let mut reader = BookReader::open(&ctx, item.clone());
        assert_eq!(settle(&ctx, &mut reader), (0, 2, 0));
        frame(&ctx, &mut reader, key(egui::Key::End));
        assert_eq!(settle(&ctx, &mut reader), (0, 2, 1000));
        // Avanzar desde el final pasa de capítulo.
        frame(&ctx, &mut reader, key(egui::Key::Space));
        assert_eq!(settle(&ctx, &mut reader).0, 1);
        assert!(frame(&ctx, &mut reader, key(egui::Key::Escape)).back);

        assert!(item.set_book_progress(0, 2, 500));
        let mut reader = BookReader::open(&ctx, item);
        let (chapter, _, permille) = settle(&ctx, &mut reader);
        assert_eq!(chapter, 0);
        assert!((490..=510).contains(&permille), "{permille}");

        // El avance automático baja, pasa de capítulo y se detiene al final.
        frame(&ctx, &mut reader, key(egui::Key::P));
        frame(&ctx, &mut reader, key(egui::Key::Home));
        settle(&ctx, &mut reader);
        reader.view.auto_seconds = 2.0;
        frame(&ctx, &mut reader, key(egui::Key::A));
        let deadline = Instant::now() + Duration::from_secs(20);
        while reader.auto.on {
            assert!(Instant::now() < deadline, "no se detuvo");
            frame(&ctx, &mut reader, Vec::new());
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(reader.chapter, 1);
        assert!(reader.offset >= reader.max_offset - 1.0);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn dragging_over_text_highlights_it_and_survives_a_bigger_font() {
        let path = std::env::temp_dir().join(format!("koma-mark-{}.epub", std::process::id()));
        write_sample_epub(&path);
        let mut library = crate::core::models::LibraryData::default();
        let mut scan = crate::core::library::ScanOutcome::default();
        scan.items
            .push(crate::core::library::scan_archive(&path).unwrap());
        crate::core::library::merge_scan(&mut library, &scan);
        let item = library.items[0].clone();
        let ctx = Context::default();
        crate::ui::text::configure_fonts(&ctx);
        let mut reader = BookReader::open(&ctx, item.clone());
        settle(&ctx, &mut reader);
        reader.highlighter.tool = Tool::Pen;
        frame(&ctx, &mut reader, Vec::new());
        // De arriba del primer bloque hasta bien abajo: toma lo visible.
        // Dentro del segundo bloque, lejos de la barra de arriba y la del resaltador.
        let top = reader.layout.tops[1];
        let (from, to) = (pos2(200.0, top + 4.0), pos2(700.0, top + 40.0));
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        frame(&ctx, &mut reader, vec![egui::Event::PointerMoved(from)]);
        frame(&ctx, &mut reader, vec![button(from, true)]);
        frame(&ctx, &mut reader, vec![egui::Event::PointerMoved(to)]);
        let outcome = frame(&ctx, &mut reader, vec![button(to, false)]);
        let changed =
            outcome.highlights_changed || frame(&ctx, &mut reader, Vec::new()).highlights_changed;
        assert!(changed, "no guardó");
        let marks = reader.highlights[&item.id].clone();
        assert!(
            marks
                .iter()
                .all(|mark| mark.start < mark.end && mark.end <= mark.len)
        );
        reader.view.auto_seconds = 12.0;
        frame(&ctx, &mut reader, key(egui::Key::Plus));
        frame(&ctx, &mut reader, Vec::new());
        assert_eq!(reader.highlights[&item.id], marks);
        let outcome = frame(&ctx, &mut reader, key(egui::Key::Escape));
        assert!(!outcome.back && !reader.highlighter.on());
        std::fs::remove_file(path).unwrap();
    }
}
