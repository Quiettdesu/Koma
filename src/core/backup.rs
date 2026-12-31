//! Copia de seguridad de la biblioteca y los ajustes en un solo archivo.

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::core::models::LibraryData;
use crate::core::settings::AppSettings;
use crate::core::storage::save_json;

const VERSION: u32 = 1;

/// Sin valores por defecto: un JSON cualquiera no pasa por copia de Koma.
#[derive(Debug, Serialize, Deserialize)]
pub struct Backup {
    koma_backup: u32,
    pub library: LibraryData,
    pub settings: AppSettings,
}

pub fn write_backup(
    path: &Path,
    library: &LibraryData,
    settings: &AppSettings,
) -> Result<(), String> {
    let backup = Backup {
        koma_backup: VERSION,
        library: library.clone(),
        settings: settings.clone(),
    };
    save_json(path, &backup)
}

/// No usa `load_json`: este archivo es del usuario y no se toca si no se entiende.
pub fn read_backup(path: &Path) -> Result<Backup, String> {
    let text = fs::read_to_string(path).map_err(|error| error.to_string())?;
    let backup: Backup = serde_json::from_str(&text).map_err(|error| error.to_string())?;
    if backup.koma_backup != VERSION {
        return Err(format!("versión de copia {}", backup.koma_backup));
    }
    Ok(backup)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_rejects_other_files_untouched() {
        let dir = std::env::temp_dir().join(format!("koma-backup-{}", std::process::id()));
        let path = dir.join("copia.json");
        let mut library = LibraryData::default();
        library.set_category("Leyendo", &["local:1".to_owned()], true);
        write_backup(&path, &library, &AppSettings::default()).unwrap();
        assert_eq!(read_backup(&path).unwrap().library, library);

        fs::write(&path, "{\"items\": []}").unwrap();
        assert!(read_backup(&path).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "{\"items\": []}");
        fs::remove_dir_all(dir).unwrap();
    }
}
