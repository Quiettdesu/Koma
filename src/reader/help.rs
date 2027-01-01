//! Ayuda de atajos (`?`), donde también se cambian.

use eframe::egui::{self, Context, Event, Key, RichText};

use super::keys::{Action, Keys};
use crate::core::settings::Language;
use crate::ui::Palette;
use crate::ui::widgets::compact_button;

#[derive(Debug, Default)]
pub struct Help {
    pub open: bool,
    /// Acción que espera la tecla nueva.
    capturing: Option<Action>,
    /// La última tecla elegida tiene un uso fijo.
    rejected: bool,
}

/// Marca para abrir la ayuda desde un menú del lector.
fn request_id() -> egui::Id {
    egui::Id::unique("koma_shortcuts_help")
}

pub fn request(ctx: &Context) {
    ctx.data_mut(|data| data.insert_temp(request_id(), true));
}

impl Help {
    /// Antes de dibujar el lector: abre con `?` (si `reading`) y, abierta, se
    /// queda con todas las teclas. Devuelve las pulsadas para `show`.
    pub fn take_keys(&mut self, ctx: &Context, reading: bool) -> Vec<Key> {
        if ctx
            .data_mut(|data| data.remove_temp::<bool>(request_id()))
            .is_some()
        {
            self.open = true;
        }
        let typing = ctx.egui_wants_keyboard_input();
        ctx.input_mut(|input| {
            // Según el teclado, `?` llega como tecla o solo como texto.
            let asked = input.events.iter().any(|event| {
                matches!(event, Event::Text(text) if text == "?")
                    || matches!(
                        event,
                        Event::Key {
                            key: Key::Questionmark,
                            pressed: true,
                            ..
                        }
                    )
            });
            let was_open = self.open;
            if !was_open && !(reading && asked && !typing) {
                return Vec::new();
            }
            let mut keys = Vec::new();
            input.events.retain(|event| match event {
                Event::Key { key, pressed, .. } => {
                    if *pressed {
                        keys.push(*key);
                    }
                    false
                }
                Event::Text(_) => false,
                _ => true,
            });
            if !was_open {
                self.open = true;
                keys.clear();
            } else if asked && self.capturing.is_none() {
                self.close();
                keys.clear();
            }
            keys
        })
    }

    fn close(&mut self) {
        *self = Self::default();
    }

    pub fn show(
        &mut self,
        ctx: &Context,
        pressed: &[Key],
        keys: &mut Keys,
        lang: Language,
        palette: &Palette,
    ) {
        if !self.open {
            return;
        }
        for &key in pressed {
            match self.capturing {
                Some(action) if key != Key::Escape => {
                    self.rejected = !keys.assign(action, key);
                    if !self.rejected {
                        self.capturing = None;
                    }
                }
                Some(_) => (self.capturing, self.rejected) = (None, false),
                None if key == Key::Escape => return self.close(),
                None => {}
            }
        }
        let mut close = false;
        let modal = sheet(ctx, "koma_shortcuts_modal", palette).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.label(
                RichText::new(lang.pick("Atajos del lector", "Reader shortcuts"))
                    .size(18.0)
                    .strong()
                    .color(palette.text),
            );
            let note = if self.rejected {
                lang.pick(
                    "Esa tecla ya tiene un uso fijo. Probá con otra.",
                    "That key has a fixed use. Try another one.",
                )
            } else if self.capturing.is_some() {
                lang.pick(
                    "Apretá la tecla nueva (Esc cancela).",
                    "Press the new key (Esc cancels).",
                )
            } else {
                lang.pick(
                    "Tocá una tecla para cambiarla.",
                    "Click a key to change it.",
                )
            };
            ui.label(RichText::new(note).size(12.0).color(palette.muted));
            let height = (ctx.content_rect().height() - 220.0).max(120.0);
            egui::ScrollArea::vertical()
                .max_height(height)
                .show(ui, |ui| {
                    egui::Grid::new("koma_shortcuts_grid")
                        .num_columns(2)
                        .spacing([16.0, 4.0])
                        .min_col_width(110.0)
                        .show(ui, |ui| {
                            for &action in Action::ALL {
                                let label = if self.capturing == Some(action) {
                                    "…"
                                } else {
                                    keys.get(action).symbol_or_name()
                                };
                                if ui.add(compact_button(label, palette)).clicked() {
                                    self.capturing = Some(action);
                                    self.rejected = false;
                                }
                                ui.label(RichText::new(action.label(lang)).color(palette.text));
                                ui.end_row();
                            }
                            for (name, action) in fixed(lang) {
                                ui.label(RichText::new(name).size(12.0).color(palette.muted));
                                ui.label(RichText::new(action).size(12.0).color(palette.muted));
                                ui.end_row();
                            }
                        });
                });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui
                    .add(compact_button(lang.pick("Cerrar", "Close"), palette))
                    .clicked()
                {
                    close = true;
                }
                if *keys != Keys::default()
                    && ui
                        .add(compact_button(
                            lang.pick("Restaurar originales", "Restore defaults"),
                            palette,
                        ))
                        .clicked()
                {
                    *keys = Keys::default();
                    (self.capturing, self.rejected) = (None, false);
                }
            });
        });
        if close || modal.backdrop_response.clicked() {
            self.close();
        }
    }
}

/// Ventana encima del lector. Opaca: detrás hay una página y el texto se mezclaría.
pub fn sheet(ctx: &Context, id: &str, palette: &Palette) -> egui::Modal {
    let frame = egui::Frame::popup(&ctx.global_style())
        .fill(palette.panel_bg.to_opaque())
        .inner_margin(20);
    egui::Modal::new(egui::Id::unique(id)).frame(frame)
}

/// Las que no se cambian.
fn fixed(lang: Language) -> [(&'static str, &'static str); 6] {
    [
        (
            lang.pick("Flechas, Espacio", "Arrows, Space"),
            lang.pick("Moverse", "Move around"),
        ),
        (
            lang.pick("Inicio, Fin", "Home, End"),
            lang.pick("Principio, final del capítulo", "Chapter start, end"),
        ),
        (
            "+  −  0",
            lang.pick("Zoom o tamaño de letra", "Zoom or text size"),
        ),
        (
            "F11",
            lang.pick("Pantalla completa, en toda la app", "Full screen, anywhere"),
        ),
        ("Esc", lang.pick("Salir", "Exit")),
        ("?", lang.pick("Esta ayuda", "This help")),
    ]
}
