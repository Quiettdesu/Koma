//! Koma v0.2 — lector nativo y liviano de manhwas, mangas y libros con
//! integración opcional con Suwayomi.

// En Windows, el programa que se descarga no abre una consola detrás.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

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

/// En glibc, que lo liberado vuelva al sistema: pocas arenas y las reservas
/// grandes (páginas, texturas) fuera del montón.
fn tune_allocator() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: solo ajusta el asignador, antes de crear hilos.
    unsafe {
        libc::mallopt(libc::M_ARENA_MAX, 2);
        libc::mallopt(libc::M_MMAP_THRESHOLD, 1 << 20);
    }
}

/// Devuelve al sistema lo que quedó libre al cerrar un libro.
pub fn release_memory() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    std::thread::spawn(|| {
        // Un momento, para que terminen de soltarse las páginas.
        std::thread::sleep(std::time::Duration::from_secs(1));
        // SAFETY: `malloc_trim` se puede llamar desde cualquier hilo.
        unsafe { libc::malloc_trim(0) };
    });
}

fn main() -> eframe::Result {
    tune_allocator();
    STARTED.get_or_init(std::time::Instant::now);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Koma")
            // El nombre de `empaquetado/linux/koma.desktop`: así el escritorio
            // le pone su icono a la ventana.
            .with_app_id("koma")
            .with_icon(
                eframe::icon_data::from_png_bytes(include_bytes!("../assets/koma.png"))
                    .expect("assets/koma.png es un PNG"),
            )
            // Los botones de ventana los dibuja Koma (`ui::window`).
            .with_decorations(false)
            .with_inner_size([1180.0, 800.0])
            .with_min_inner_size([760.0, 540.0]),
        ..Default::default()
    };

    let result = eframe::run_native(
        "Koma",
        options,
        Box::new(|cc| Ok(Box::new(app::KomaApp::new(cc)))),
    );
    if let Err(error) = &result {
        // Abierta con doble clic no hay terminal donde leer el motivo.
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title("Koma")
            .set_description(format!(
                "Koma no pudo abrir su ventana. / Koma could not open its window.\n\n{error}"
            ))
            .show();
    }
    result
}
