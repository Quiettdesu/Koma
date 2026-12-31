//! Caché en disco con límite de tamaño y expulsión LRU.
//!
//! Se usa para bytes originales de portadas/iconos remotos y páginas de
//! capítulos. Las claves se hashean con SHA-256 para obtener nombres seguros en
//! cualquier sistema operativo. La escritura es atómica (temporal + rename) y
//! la expulsión se basa en la fecha de modificación, que se actualiza en cada
//! lectura para implementar LRU real.

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Caché de bytes en disco acotada por tamaño total y por entrada.
#[derive(Debug)]
pub struct DiskCache {
    dir: PathBuf,
    max_bytes: u64,
    max_entry_bytes: u64,
    /// Bytes ocupados; `None` hasta recorrer la carpeta una vez.
    total: Mutex<Option<u64>>,
}

impl DiskCache {
    pub fn new(dir: PathBuf, max_bytes: u64, max_entry_bytes: u64) -> Self {
        Self {
            dir,
            max_bytes: max_bytes.max(1),
            max_entry_bytes: max_entry_bytes.max(1),
            total: Mutex::new(None),
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn max_entry_bytes(&self) -> u64 {
        self.max_entry_bytes
    }

    /// Devuelve los bytes guardados para `key` y actualiza su marca LRU.
    pub fn get(&self, key: &str) -> Option<Vec<u8>> {
        let path = self.entry_path(key);
        let bytes = fs::read(&path).ok()?;
        // Marcar uso reciente para LRU. Si el sistema de archivos no permite
        // cambiar mtime, la caché sigue siendo funcional (solo cambia el orden).
        if let Ok(file) = File::options().write(true).open(&path) {
            let _ = file.set_modified(SystemTime::now());
        }
        Some(bytes)
    }

    /// Guarda `bytes` de forma atómica si no supera el límite por entrada.
    ///
    /// Devuelve `true` si la entrada quedó escrita. Los errores de disco se
    /// ignoran deliberadamente: la caché nunca debe romper la UI.
    pub fn put(&self, key: &str, bytes: &[u8]) -> bool {
        if bytes.is_empty() || bytes.len() as u64 > self.max_entry_bytes {
            return false;
        }
        let mut total = self.total.lock().unwrap_or_else(PoisonError::into_inner);
        if fs::create_dir_all(&self.dir).is_err() {
            return false;
        }
        let path = self.entry_path(key);
        let temp = self.dir.join(format!(
            ".tmp-{}-{}-{}",
            std::process::id(),
            TEMP_COUNTER.fetch_add(1, Ordering::Relaxed),
            key_hash(key).get(..12).unwrap_or("cache")
        ));
        let old = fs::metadata(&path).map_or(0, |metadata| metadata.len());
        if fs::write(&temp, bytes).is_err() {
            let _ = fs::remove_file(&temp);
            return false;
        }
        if fs::rename(&temp, &path).is_err() {
            // En Windows `rename` no reemplaza un archivo existente.
            let _ = fs::remove_file(&path);
            if fs::rename(&temp, &path).is_err() {
                let _ = fs::remove_file(&temp);
                return false;
            }
        }
        let added = total.map(|total| (total + bytes.len() as u64).saturating_sub(old));
        *total = match added {
            Some(added) if added <= self.max_bytes => Some(added),
            _ => self.prune_locked(),
        };
        true
    }

    pub fn remove(&self, key: &str) {
        let mut total = self.total.lock().unwrap_or_else(PoisonError::into_inner);
        let path = self.entry_path(key);
        let len = fs::metadata(&path).map_or(0, |metadata| metadata.len());
        if fs::remove_file(path).is_ok() {
            *total = total.map(|total| total.saturating_sub(len));
        }
    }

    /// Expulsa las entradas menos usadas hasta respetar `max_bytes`.
    /// Devuelve los bytes que quedan.
    fn prune_locked(&self) -> Option<u64> {
        let entries = fs::read_dir(&self.dir).ok()?;
        let mut files: Vec<(PathBuf, u64, SystemTime)> = Vec::new();
        let mut total = 0_u64;
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            if name.starts_with('.')
                || name.len() != 64
                || !name.bytes().all(|b| b.is_ascii_hexdigit())
            {
                continue;
            }
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            if !metadata.is_file() {
                continue;
            }
            let len = metadata.len();
            let modified = metadata.modified().unwrap_or(UNIX_EPOCH);
            total = total.saturating_add(len);
            files.push((path, len, modified));
        }
        if total <= self.max_bytes {
            return Some(total);
        }
        // Primero lo más antiguo (menos usado recientemente).
        files.sort_by_key(|(_, _, modified)| *modified);
        for (path, len, _) in files {
            if total <= self.max_bytes {
                break;
            }
            if fs::remove_file(&path).is_ok() {
                total = total.saturating_sub(len);
            }
        }
        Some(total)
    }

    fn entry_path(&self, key: &str) -> PathBuf {
        self.dir.join(key_hash(key))
    }
}

fn key_hash(key: &str) -> String {
    let digest = Sha256::digest(key.as_bytes());
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

/// Limpia archivos temporales abandonados por un cierre abrupto.
pub fn cleanup_stale_temp_files(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if name.starts_with(".tmp-") {
            let path = entry.path();
            let stale = entry
                .metadata()
                .and_then(|metadata| metadata.modified())
                .ok()
                .and_then(|modified| SystemTime::now().duration_since(modified).ok())
                .is_some_and(|age| age.as_secs() > 60);
            if stale {
                let _ = fs::remove_file(path);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn temp_dir(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "koma-disk-cache-{name}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn stores_reads_and_removes_entries_by_hashed_key() {
        let dir = temp_dir("basic");
        let cache = DiskCache::new(dir.clone(), 1024, 512);
        assert!(cache.put("https://example.org/a.png", b"alpha"));
        assert_eq!(
            cache.get("https://example.org/a.png").as_deref(),
            Some(&b"alpha"[..])
        );
        assert!(cache.get("otra").is_none());
        assert_eq!(cache.total_bytes_for_tests(), 5);

        // El nombre en disco no depende de caracteres peligrosos de la URL.
        let files: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
            .collect();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].file_name().to_string_lossy().len(), 64);

        cache.remove("https://example.org/a.png");
        assert!(cache.get("https://example.org/a.png").is_none());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn evicts_least_recently_used_when_over_size_limit() {
        let dir = temp_dir("lru");
        let cache = DiskCache::new(dir.clone(), 130, 80);
        assert!(cache.put("a", &[1_u8; 60]));
        std::thread::sleep(Duration::from_millis(20));
        assert!(cache.put("b", &[1_u8; 60]));
        std::thread::sleep(Duration::from_millis(20));
        // Leer "a" la vuelve la más reciente.
        assert!(cache.get("a").is_some());
        std::thread::sleep(Duration::from_millis(20));
        assert!(cache.put("c", &[3_u8; 60]));
        assert!(
            cache.get("a").is_some(),
            "la entrada usada recientemente se conserva"
        );
        assert!(
            cache.get("b").is_none(),
            "la entrada más antigua se expulsa"
        );
        assert!(cache.get("c").is_some());
        assert!(cache.total_bytes_for_tests() <= 130);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn skips_entries_larger_than_per_entry_limit() {
        let dir = temp_dir("limit");
        let cache = DiskCache::new(dir.clone(), 1024, 16);
        assert!(!cache.put("grande", &[0_u8; 17]));
        assert!(!cache.put("vacio", &[]));
        assert!(cache.get("grande").is_none());
        assert!(cache.put("chico", b"ok"));
        assert_eq!(cache.get("chico").as_deref(), Some(&b"ok"[..]));
        fs::remove_dir_all(&dir).unwrap();
    }

    impl DiskCache {
        fn total_bytes_for_tests(&self) -> u64 {
            let Ok(entries) = fs::read_dir(&self.dir) else {
                return 0;
            };
            entries
                .flatten()
                .filter_map(|entry| entry.metadata().ok())
                .filter(|meta| meta.is_file())
                .map(|meta| meta.len())
                .sum()
        }
    }
}
