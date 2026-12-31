//! Progreso y marcadores entre computadoras por una carpeta compartida
//! (Syncthing, Dropbox…). Cada equipo escribe solo su archivo y lee los demás,
//! así el programa que copia la carpeta nunca tiene que resolver conflictos.

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::core::library::is_book_path;
use crate::core::models::{LibraryData, LibraryItem, Mark};
use crate::core::storage::save_json;

const VERSION: u32 = 1;
const PREFIX: &str = "koma-sync-";

#[derive(Serialize, Deserialize)]
struct DeviceFile {
    koma_sync: u32,
    titles: Vec<Title>,
}

#[derive(Serialize, Deserialize)]
struct Title {
    /// Carpeta y nombre: las rutas completas cambian de un equipo a otro.
    name: String,
    page: u32,
    total_pages: u32,
    #[serde(default)]
    permille: u16,
    updated_at: DateTime<Utc>,
    #[serde(default)]
    marks: Vec<Mark>,
    /// Cuándo se tocaron los marcadores; gana la lista más nueva.
    #[serde(default)]
    marks_at: Option<DateTime<Utc>>,
}

fn tail(path: &str) -> String {
    let mut parts = path.rsplit('/');
    let name = parts.next().unwrap_or_default();
    let parent = parts.next().unwrap_or_default();
    format!("{parent}/{name}").to_lowercase()
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or_default()
}

/// El ítem local que corresponde a `name`. Sin coincidencia única no se toca
/// nada. Un PDF o EPUB suelto también se reconoce solo por su nombre.
fn find(items: &[LibraryItem], name: &str) -> Option<usize> {
    let only = |matches: &dyn Fn(&LibraryItem) -> bool| {
        let mut found = items.iter().enumerate().filter(|(_, item)| matches(item));
        let first = found.next()?.0;
        found.next().is_none().then_some(first)
    };
    only(&|item| tail(&item.path) == name).or_else(|| {
        let file = file_name(name);
        is_book_path(Path::new(file))
            .then(|| only(&|item| file_name(&item.path).to_lowercase() == file))
            .flatten()
    })
}

/// Aplica lo que sea más nuevo. Devuelve `true` si cambió algo.
fn apply(library: &mut LibraryData, title: &Title) -> bool {
    let Some(index) = find(&library.items, &title.name) else {
        return false;
    };
    let item = &mut library.items[index];
    let mut changed = false;
    let started = title.page > 0 || title.permille > 0;
    if started && (!item.started() || title.updated_at > item.updated_at) {
        let total = if item.total_pages > 1 {
            item.total_pages
        } else {
            title.total_pages.max(1)
        };
        let page = title.page.min(total - 1);
        let permille = title.permille.min(1000);
        if (item.last_page, item.chapter_permille) != (page, permille) {
            item.last_page = page;
            item.chapter_permille = permille;
            item.total_pages = total;
            item.updated_at = title.updated_at;
            item.opened_at = item.opened_at.max(Some(title.updated_at));
            changed = true;
        }
    }
    if title.marks_at > library.marks_at.get(&item.id).copied() {
        let id = item.id.clone();
        if title.marks.is_empty() {
            library.marks.remove(&id);
        } else {
            library.marks.insert(id.clone(), title.marks.clone());
        }
        if let Some(at) = title.marks_at {
            library.marks_at.insert(id, at);
        }
        changed = true;
    }
    changed
}

fn export(library: &LibraryData) -> DeviceFile {
    let titles = library
        .items
        .iter()
        .filter_map(|item| {
            let marks = library.marks.get(&item.id).cloned().unwrap_or_default();
            let marks_at = library.marks_at.get(&item.id).copied();
            (item.started() || marks_at.is_some()).then(|| Title {
                name: tail(&item.path),
                page: item.last_page,
                total_pages: item.total_pages,
                permille: item.chapter_permille,
                updated_at: item.updated_at,
                marks,
                marks_at,
            })
        })
        .collect();
    DeviceFile {
        koma_sync: VERSION,
        titles,
    }
}

/// Lee a los demás equipos, escribe el propio y devuelve cuántos cambios entraron.
///
/// shortcut: corre en el hilo de la interfaz; pasarlo a un hilo si una carpeta
/// de red lenta traba la ventana.
pub fn sync(library: &mut LibraryData, dir: &Path, device: &str) -> Result<usize, String> {
    // No se crea: si falta, puede ser un disco sin montar.
    let entries = fs::read_dir(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    let own = format!("{PREFIX}{device}.json");
    let mut others: HashMap<String, DeviceFile> = HashMap::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == own || !name.starts_with(PREFIX) || !name.ends_with(".json") {
            continue;
        }
        // Uno a medio copiar o de otra versión se deja como está.
        let file = fs::read_to_string(entry.path())
            .ok()
            .and_then(|text| serde_json::from_str::<DeviceFile>(&text).ok())
            .filter(|file| file.koma_sync == VERSION);
        if let Some(file) = file {
            others.insert(name, file);
        }
    }
    let mut changed = 0;
    for title in others.values().flat_map(|file| &file.titles) {
        changed += usize::from(apply(library, title));
    }
    let path = dir.join(own);
    let fresh = export(library);
    let same = fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        == serde_json::to_value(&fresh).ok();
    if !same {
        save_json(&path, &fresh)?;
    }
    Ok(changed)
}

/// Nombre de este equipo. Vive fuera de los ajustes para que restaurar una
/// copia en otra computadora no los haga escribir el mismo archivo.
pub fn device_id(data_dir: &Path) -> String {
    let path = data_dir.join("device_id");
    if let Ok(id) = fs::read_to_string(&path) {
        let id = id.trim();
        if !id.is_empty() && id.chars().all(|c| c.is_ascii_hexdigit()) {
            return id.to_owned();
        }
    }
    let id = format!(
        "{:x}",
        Utc::now().timestamp_micros() as u64 ^ (u64::from(std::process::id()) << 48)
    );
    let _ = fs::create_dir_all(data_dir);
    let _ = fs::write(&path, &id);
    id
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::models::ItemType;

    fn library(root: &str) -> LibraryData {
        let item = |id: &str, path: String| LibraryItem {
            id: id.to_owned(),
            title: id.to_owned(),
            path,
            item_type: ItemType::Manga,
            last_chapter: None,
            last_page: 0,
            total_pages: 10,
            updated_at: Utc::now(),
            opened_at: None,
            author: None,
            chapter_permille: 0,
            stamp: None,
        };
        LibraryData {
            items: vec![
                item("serie", format!("{root}/Serie/ch1.cbz")),
                item("otra", format!("{root}/Otra/ch1.cbz")),
            ],
            ..Default::default()
        }
    }

    #[test]
    fn progress_and_marks_travel_between_devices() {
        let dir = std::env::temp_dir().join(format!("koma-sync-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let mut linux = library("/home/a/manga");
        let mut windows = library("D:/Manga");
        linux.items[0].set_progress(4, 10);
        linux.add_mark("serie", 2, 0);

        sync(&mut linux, &dir, "a").unwrap();
        assert_eq!(sync(&mut windows, &dir, "b").unwrap(), 1);
        assert_eq!(windows.items[0].last_page, 4);
        assert_eq!(windows.marks["serie"].len(), 1);
        // Mismo nombre de archivo en otra serie: no se confunde.
        assert_eq!(windows.items[1].last_page, 0);

        // Lo leído después gana, y quitar un marcador también viaja.
        windows.items[0].set_progress(7, 10);
        windows.remove_marks("serie");
        sync(&mut windows, &dir, "b").unwrap();
        sync(&mut linux, &dir, "a").unwrap();
        assert_eq!(linux.items[0].last_page, 7);
        assert!(!linux.marks.contains_key("serie"));
        assert_eq!(sync(&mut linux, &dir, "a").unwrap(), 0);

        fs::remove_dir_all(&dir).unwrap();
        assert!(sync(&mut linux, &dir, "a").is_err());
    }
}
