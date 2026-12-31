//! Avisos contextuales (toasts) con estado y cierre manual.

use std::time::{Duration, Instant};

use eframe::egui::{self, Align2, Color32, Context, Role, Sense, Stroke, WidgetInfo};

use crate::core::settings::Language;
use crate::ui::theme::{MOTION, Palette, RADIUS_CARD, RADIUS_CONTROL};
use crate::ui::widgets::{paint_glass, paint_shadow, secondary_button};

const TOAST_WIDTH: f32 = 336.0;
const TOAST_GAP: f32 = 8.0;
const TEXT_WIDTH: f32 = 264.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Success,
    Warn,
    Error,
}

impl ToastKind {
    fn color(self, palette: &Palette) -> Color32 {
        match self {
            Self::Info => palette.accent,
            Self::Success => palette.ok,
            Self::Warn => palette.warn,
            Self::Error => palette.error,
        }
    }

    fn label(self, lang: Language) -> &'static str {
        match (self, lang) {
            (Self::Info, Language::Es) => "Información",
            (Self::Info, Language::En) => "Info",
            (Self::Success, Language::Es) => "Listo",
            (Self::Success, Language::En) => "Done",
            (Self::Warn, Language::Es) => "Aviso",
            (Self::Warn, Language::En) => "Notice",
            (Self::Error, _) => "Error",
        }
    }

    fn duration(self) -> Duration {
        match self {
            Self::Info | Self::Success => Duration::from_secs(4),
            Self::Warn => Duration::from_secs(7),
            Self::Error => Duration::from_secs(9),
        }
    }
}

struct Toast {
    id: u64,
    kind: ToastKind,
    text: String,
    /// Rótulo del botón que acompaña al texto.
    action: Option<&'static str>,
    created: Instant,
    duration: Duration,
}

impl Toast {
    fn remaining(&self, now: Instant) -> Duration {
        self.duration
            .saturating_sub(now.duration_since(self.created))
    }

    /// Presencia en pantalla: sube de 0 a 1 al entrar y vuelve a 0 al salir.
    fn presence(&self, now: Instant) -> f32 {
        let age = now.duration_since(self.created).as_secs_f32();
        let t = (age.min(self.remaining(now).as_secs_f32()) / MOTION).clamp(0.0, 1.0);
        egui::emath::easing::cubic_out(t)
    }

    /// Adelanta la salida sin cortar su transición.
    fn dismiss(&mut self, now: Instant) {
        let end = now.duration_since(self.created) + Duration::from_secs_f32(MOTION);
        self.duration = self.duration.min(end);
    }
}

/// Cola de avisos flotantes (abajo al centro, lejos de las acciones de las filas).
#[derive(Default)]
pub struct Toasts {
    entries: Vec<Toast>,
    next_id: u64,
}

impl Toasts {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, kind: ToastKind, text: impl Into<String>) {
        let text = text.into();
        if text.trim().is_empty() {
            return;
        }
        if self
            .entries
            .iter()
            .any(|toast| toast.kind == kind && toast.text == text)
        {
            return;
        }
        self.next_id = self.next_id.wrapping_add(1);
        self.entries.push(Toast {
            id: self.next_id,
            kind,
            text,
            action: None,
            created: Instant::now(),
            duration: kind.duration(),
        });
        if self.entries.len() > 5 {
            let overflow = self.entries.len() - 5;
            self.entries.drain(0..overflow);
        }
    }

    pub fn info(&mut self, text: impl Into<String>) {
        self.push(ToastKind::Info, text);
    }

    pub fn success(&mut self, text: impl Into<String>) {
        self.push(ToastKind::Success, text);
    }

    pub fn warn(&mut self, text: impl Into<String>) {
        self.push(ToastKind::Warn, text);
    }

    pub fn error(&mut self, text: impl Into<String>) {
        self.push(ToastKind::Error, text);
    }

    /// Aviso con un botón; `show` devuelve `true` cuando se toca.
    pub fn offer(&mut self, text: &str, action: &'static str) {
        self.info(text);
        if let Some(toast) = self.entries.last_mut() {
            toast.action = Some(action);
            toast.duration = Duration::from_secs(20);
        }
    }

    pub fn show(&mut self, ctx: &Context, palette: &Palette, lang: Language) -> bool {
        let now = Instant::now();
        self.entries
            .retain(|toast| now.duration_since(toast.created) < toast.duration);
        if self.entries.is_empty() {
            return false;
        }
        // Solo se repinta mientras algo entra o sale; quieto, espera al próximo.
        let motion = Duration::from_secs_f32(MOTION);
        let next = self
            .entries
            .iter()
            .map(|toast| {
                if now.duration_since(toast.created) < motion {
                    Duration::ZERO
                } else {
                    toast.remaining(now).saturating_sub(motion)
                }
            })
            .min()
            .unwrap_or_default();
        ctx.request_repaint_after(next);

        let mut dismissed = Vec::new();
        let mut acted = false;
        egui::Area::new(egui::Id::unique("koma_toasts"))
            .anchor(Align2::CENTER_BOTTOM, egui::vec2(0.0, -20.0))
            .order(egui::Order::Foreground)
            .interactable(true)
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                // El más reciente queda abajo; su hueco crece y empuja al resto.
                for toast in &self.entries {
                    let (close, act) = show_toast(ui, toast, toast.presence(now), palette, lang);
                    acted |= act;
                    if close || act {
                        dismissed.push(toast.id);
                    }
                }
            });

        for toast in &mut self.entries {
            if dismissed.contains(&toast.id) {
                toast.dismiss(now);
                ctx.request_repaint();
            }
        }
        acted
    }
}

/// Pinta un aviso y devuelve si se pidió cerrarlo y si se tocó su botón.
fn show_toast(
    ui: &mut egui::Ui,
    toast: &Toast,
    presence: f32,
    palette: &Palette,
    lang: Language,
) -> (bool, bool) {
    let galley = ui.painter().layout(
        toast.text.clone(),
        egui::FontId::proportional(12.5),
        palette.text,
        TEXT_WIDTH,
    );
    let button = if toast.action.is_some() { 34.0 } else { 0.0 };
    let height = galley.size().y.max(20.0) + 20.0 + button;
    let (slot, _) = ui.allocate_exact_size(
        egui::vec2(TOAST_WIDTH, (height + TOAST_GAP) * presence),
        Sense::hover(),
    );
    let rect = egui::Rect::from_min_size(slot.min, egui::vec2(TOAST_WIDTH, height));

    let mut painter = ui.painter().clone();
    painter.multiply_opacity(presence);
    paint_shadow(&painter, rect, palette, 1.0);
    paint_glass(&painter, rect, RADIUS_CARD, palette.glass_solid, palette);
    painter.circle_filled(
        rect.min + egui::vec2(16.0, 19.0),
        3.5,
        toast.kind.color(palette),
    );
    let text_rect = egui::Align2::LEFT_CENTER.anchor_size(
        egui::pos2(rect.left() + 28.0, rect.center().y - button / 2.0),
        galley.size(),
    );
    painter.galley(text_rect.min, galley, palette.text);

    let kind = toast.kind.label(lang);
    let text = ui.interact(
        text_rect,
        ui.scope_id().with((toast.id, "text")),
        Sense::hover(),
    );
    text.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{kind}: {}", toast.text)));
    text.on_hover_text(kind);

    let close_rect = egui::Rect::from_min_size(
        egui::pos2(rect.right() - 34.0, rect.top() + 6.0),
        egui::vec2(28.0, 28.0),
    );
    let hint = lang.pick("Cerrar aviso", "Dismiss");
    let close = ui.interact(
        close_rect,
        ui.scope_id().with((toast.id, "close")),
        Sense::click(),
    );
    close.widget_info(|| WidgetInfo::labeled(Role::Button, true, hint));
    if close.hovered() {
        painter.rect_filled(close_rect, RADIUS_CONTROL, palette.card_hover);
    }
    if close.has_focus() {
        painter.rect_stroke(
            close_rect,
            RADIUS_CONTROL,
            Stroke::new(1.5, palette.accent),
            egui::StrokeKind::Inside,
        );
    }
    let cross = close_rect.shrink(10.0);
    let stroke = Stroke::new(1.5, palette.muted);
    painter.line_segment([cross.left_top(), cross.right_bottom()], stroke);
    painter.line_segment([cross.right_top(), cross.left_bottom()], stroke);
    let close = close.on_hover_text(hint).clicked();
    let act = toast.action.is_some_and(|label| {
        let button_rect = egui::Rect::from_min_size(
            egui::pos2(rect.left() + 28.0, rect.bottom() - 38.0),
            egui::vec2(96.0, 28.0),
        );
        ui.put(button_rect, secondary_button(label, palette))
            .clicked()
    });
    (close, act)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toast_enters_and_leaves_and_dismiss_keeps_the_exit() {
        let mut toasts = Toasts::new();
        toasts.info("hola");
        let toast = &mut toasts.entries[0];
        let start = toast.created;
        let at = |ms: u64| start + Duration::from_millis(ms);
        assert_eq!(toast.presence(at(0)), 0.0);
        assert_eq!(toast.presence(at(1000)), 1.0);
        assert_eq!(toast.presence(at(4000)), 0.0);

        toast.dismiss(at(1000));
        assert!(toast.presence(at(1000)) > 0.99);
        assert_eq!(toast.presence(at(1200)), 0.0);
    }
}
