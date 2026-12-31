//! Marcadores con nota del título abierto.

use eframe::egui::{self, Context, Event, Key, RichText};

use super::help::sheet;
use crate::core::models::Mark;
use crate::core::settings::Language;
use crate::ui::Palette;
use crate::ui::widgets::compact_button;

/// Marca para abrir la ventana desde la barra del lector.
fn request_id() -> egui::Id {
    egui::Id::unique("koma_marks")
}

pub fn request(ctx: &Context) {
    ctx.data_mut(|data| data.insert_temp(request_id(), true));
}

pub fn requested(ctx: &Context) -> bool {
    ctx.data_mut(|data| data.remove_temp::<bool>(request_id()))
        .is_some()
}

/// Saca el teclado de la entrada para que el lector de atrás no lo use; hay
/// que devolverlo antes de dibujar la ventana, que tiene campos de texto.
pub fn hold_keys(ctx: &Context) -> Vec<Event> {
    ctx.input_mut(|input| {
        let (held, rest) = std::mem::take(&mut input.events)
            .into_iter()
            .partition(|event| {
                matches!(
                    event,
                    Event::Key { .. }
                        | Event::Text(_)
                        | Event::Paste(_)
                        | Event::Copy
                        | Event::Cut
                        | Event::Ime(_)
                )
            });
        input.events = rest;
        held
    })
}

/// Lo que se pidió en la ventana.
#[derive(Debug, Default)]
pub struct MarksOutcome {
    pub add: bool,
    /// Ir a esta página (o capítulo) y milésimas.
    pub go: Option<(u32, u16)>,
    pub changed: bool,
    pub close: bool,
}

pub fn show(
    ctx: &Context,
    marks: &mut Vec<Mark>,
    by_chapter: bool,
    lang: Language,
    palette: &Palette,
) -> MarksOutcome {
    let mut outcome = MarksOutcome {
        close: ctx.input(|input| input.key_pressed(Key::Escape)),
        ..Default::default()
    };
    let modal = sheet(ctx, "koma_marks_modal", palette).show(ctx, |ui| {
        ui.set_width(440.0);
        ui.label(
            RichText::new(lang.pick("Marcadores", "Bookmarks"))
                .size(18.0)
                .strong()
                .color(palette.text),
        );
        if marks.is_empty() {
            ui.label(
                RichText::new(lang.pick(
                    "Todavía no marcaste nada en este título.",
                    "Nothing bookmarked in this title yet.",
                ))
                .color(palette.muted),
            );
        }
        let mut remove = None;
        let height = (ctx.content_rect().height() - 220.0).max(120.0);
        egui::ScrollArea::vertical()
            .max_height(height)
            .show(ui, |ui| {
                for (index, mark) in marks.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        let place = if by_chapter {
                            format!(
                                "{} {}, {} %",
                                lang.pick("Cap.", "Ch."),
                                mark.page + 1,
                                mark.permille / 10
                            )
                        } else {
                            format!("{} {}", lang.pick("Pág.", "Page"), mark.page + 1)
                        };
                        if ui
                            .add(compact_button(&place, palette).min_size(egui::vec2(100.0, 28.0)))
                            .on_hover_text(lang.pick("Ir ahí", "Go there"))
                            .clicked()
                        {
                            outcome.go = Some((mark.page, mark.permille));
                        }
                        let note = egui::TextEdit::singleline(&mut mark.note)
                            .hint_text(lang.pick("Nota", "Note"))
                            .desired_width(240.0);
                        outcome.changed |= ui.add(note).changed();
                        if ui
                            .add(compact_button(lang.pick("Quitar", "Remove"), palette))
                            .clicked()
                        {
                            remove = Some(index);
                        }
                    });
                }
            });
        if let Some(index) = remove {
            marks.remove(index);
            outcome.changed = true;
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            outcome.add = ui
                .add(compact_button(
                    lang.pick("Marcar esta página", "Bookmark this page"),
                    palette,
                ))
                .clicked();
            if ui
                .add(compact_button(lang.pick("Cerrar", "Close"), palette))
                .clicked()
            {
                outcome.close = true;
            }
        });
    });
    outcome.close |= modal.backdrop_response.clicked();
    outcome
}
