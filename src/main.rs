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

fn main() -> eframe::Result {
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
