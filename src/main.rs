//! Koma v0.2 — lector nativo y liviano de manhwas, mangas y libros con
//! integración opcional con Suwayomi.

mod app;
mod core;
mod explore;
mod onboarding;
mod reader;
mod repos;
mod ui;

use eframe::egui;

/// Arranque del programa, para `KOMA_MEDIR=1`.
static STARTED: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

/// En el primer cuadro, imprime cuánto tardó en llegar si se pidió medir.
pub(crate) fn report_first_frame() {
    static DONE: std::sync::Once = std::sync::Once::new();
    DONE.call_once(|| {
        if let Some(started) = STARTED.get()
            && std::env::var_os("KOMA_MEDIR").is_some_and(|value| value == "1")
        {
            eprintln!("primer cuadro: {} ms", started.elapsed().as_millis());
        }
    });
}

fn main() -> eframe::Result {
    STARTED.get_or_init(std::time::Instant::now);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Koma")
            // Los botones de ventana los dibuja Koma (`ui::window`).
            .with_decorations(false)
            .with_inner_size([1180.0, 800.0])
            .with_min_inner_size([760.0, 540.0]),
        ..Default::default()
    };

    eframe::run_native(
        "Koma",
        options,
        Box::new(|cc| Ok(Box::new(app::KomaApp::new(cc)))),
    )
}
