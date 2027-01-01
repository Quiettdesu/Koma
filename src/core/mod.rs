//! Núcleo de Koma: modelos, biblioteca local y persistencia.

pub mod backup;
pub mod cache;
pub mod comicinfo;
pub mod history;
pub mod library;
pub mod models;
pub mod pdf;
pub mod rar;
pub mod settings;
pub mod shelf;
pub mod storage;
pub mod sync;
pub mod workers;
pub mod xml;

/// En Windows, que un programa de consola no abra su propia ventana: Koma no
/// tiene una que prestarle.
pub fn hide_console(command: &mut std::process::Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    let _ = command;
}
