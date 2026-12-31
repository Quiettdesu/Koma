//! Localización de datos y persistencia JSON.
//!
//! Las rutas se guardan con separadores `/` en `library.json`. En Windows se
//! aceptan tanto `/` como `\` al leerlas y se normalizan al escribir, de modo
//! que mover la configuración entre instalaciones no rompe las rutas.

use std::env;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};

use serde::Serialize;
use serde::de::DeserializeOwned;

/// Devuelve el directorio de datos de la aplicación.
///
/// - Linux/BSD: `$XDG_DATA_HOME/koma` o `~/.local/share/koma`.
/// - Windows: `%APPDATA%\Koma` o `%USERPROFILE%\AppData\Roaming\Koma`.
/// - Respaldo: `./.koma`.
pub fn data_dir() -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(appdata) = env::var_os("APPDATA").filter(|value| !value.is_empty()) {
            return PathBuf::from(appdata).join("Koma");
        }
        if let Some(profile) = env::var_os("USERPROFILE").filter(|value| !value.is_empty()) {
            return PathBuf::from(profile)
                .join("AppData")
                .join("Roaming")
                .join("Koma");
        }
    }

    #[cfg(not(windows))]
    {
        if let Some(xdg) = env::var_os("XDG_DATA_HOME") {
            let xdg = PathBuf::from(xdg);
            if xdg.is_absolute() {
                return xdg.join("koma");
            }
        }
        if let Some(home) = env::var_os("HOME").filter(|value| !value.is_empty()) {
            return PathBuf::from(home)
                .join(".local")
                .join("share")
                .join("koma");
        }
    }

    env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join(".koma")
}

/// Rutas de los archivos persistidos por Koma.
#[derive(Debug, Clone)]
pub struct AppPaths {
    pub data_dir: PathBuf,
    pub library_file: PathBuf,
    pub repos_file: PathBuf,
    pub settings_file: PathBuf,
}

impl AppPaths {
    pub fn new(data_dir: PathBuf) -> Self {
        Self {
            library_file: data_dir.join("library.json"),
            repos_file: data_dir.join("repos.json"),
            settings_file: data_dir.join("settings.json"),
            data_dir,
        }
    }

    /// Directorio donde Koma guarda el Suwayomi administrado (JAR, datos y log).
    pub fn suwayomi_dir(&self) -> PathBuf {
        self.data_dir.join("suwayomi")
    }

    /// Libros descargados de catálogos OPDS.
    pub fn books_dir(&self) -> PathBuf {
        self.data_dir.join("books")
    }

    /// Caché en disco de miniaturas/portadas e iconos remotos.
    pub fn image_cache_dir(&self) -> PathBuf {
        self.data_dir.join("cache").join("images")
    }

    /// Caché en disco de páginas de capítulos remotos.
    pub fn page_cache_dir(&self) -> PathBuf {
        self.data_dir.join("cache").join("pages")
    }

    /// CBR abiertos en el lector.
    pub fn archive_cache_dir(&self) -> PathBuf {
        self.data_dir.join("cache").join("archives")
    }

    /// Caché en disco de miniaturas 2:3 de portadas locales.
    pub fn cover_cache_dir(&self) -> PathBuf {
        self.data_dir.join("cache").join("covers")
    }

    /// Descubre el directorio de datos nativo del sistema.
    pub fn discover() -> Self {
        Self::new(data_dir())
    }
}

/// Convierte una ruta del sistema al formato portable guardado en JSON.
///
/// En Windows:
/// - quita el prefijo verbatim `\\?\` (incluido `\\?\UNC\`);
/// - convierte `\` en `/`.
///
/// En Unix conserva la ruta tal cual, porque `\` puede ser parte legítima de
/// un nombre de archivo.
pub fn path_to_storage(path: &Path) -> String {
    normalize_stored_path(&path.to_string_lossy(), cfg!(windows))
}

/// Convierte una ruta guardada en JSON a `PathBuf`.
///
/// En Windows acepta `/` y `\` y los unifica a `\`. En Unix `PathBuf` ya
/// interpreta `/` como separador.
pub fn path_from_storage(stored: &str) -> PathBuf {
    PathBuf::from(restore_stored_path(stored, cfg!(windows)))
}

/// Normaliza una ruta de disco para usarla como identidad estable de un ítem.
///
/// Intenta canonicalizar; si falla (por ejemplo, un enlace roto), usa la ruta
/// original. El resultado siempre está en formato de almacenamiento (`/`).
pub fn canonical_storage_path(path: &Path) -> String {
    let canonical = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    path_to_storage(&canonical)
}

fn normalize_stored_path(raw: &str, windows: bool) -> String {
    if !windows {
        return raw.to_owned();
    }

    let without_prefix = if let Some(rest) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        rest.to_owned()
    } else {
        raw.to_owned()
    };

    without_prefix.replace('\\', "/")
}

fn restore_stored_path(stored: &str, windows: bool) -> String {
    if windows {
        stored.replace('/', "\\")
    } else {
        stored.to_owned()
    }
}

/// Lee un JSON. Devuelve `Ok(None)` si el archivo no existe.
///
/// Si no se puede leer, lo aparta: el próximo guardado escribe los valores por
/// defecto en esa ruta y borraría los datos originales.
pub fn load_json<T: DeserializeOwned>(path: &Path) -> Result<Option<T>, String> {
    let error = match fs::read_to_string(path) {
        Ok(contents) => match serde_json::from_str(&contents) {
            Ok(value) => return Ok(Some(value)),
            Err(error) => format!("JSON inválido en {}: {error}", path.display()),
        },
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => format!("No se pudo leer {}: {error}", path.display()),
    };
    let stamp = chrono::Utc::now().format("%Y%m%d-%H%M%S%3f");
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(format!(".danado-{stamp}"));
    let aside = path.with_file_name(name);
    Err(match fs::rename(path, &aside) {
        Ok(()) => format!("{error}. El original quedó en {}", aside.display()),
        Err(rename) => format!("{error}. Tampoco se pudo apartar: {rename}"),
    })
}

/// Guarda un JSON en otro hilo, en el orden pedido. Al soltarlo termina de
/// escribir lo pendiente.
pub struct Saver<T> {
    jobs: Option<Sender<T>>,
    errors: Receiver<String>,
    thread: Option<JoinHandle<()>>,
}

impl<T: Serialize + Send + 'static> Saver<T> {
    /// `wake` avisa que hay un error para leer.
    pub fn new(path: PathBuf, wake: impl Fn() + Send + 'static) -> Self {
        let (jobs, queue) = mpsc::channel::<T>();
        let (failed, errors) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("koma-save".into())
            .spawn(move || {
                while let Ok(mut value) = queue.recv() {
                    // Si hay varios esperando, solo importa el último.
                    while let Ok(newer) = queue.try_recv() {
                        value = newer;
                    }
                    if let Err(error) = save_json(&path, &value) {
                        let _ = failed.send(error);
                        wake();
                    }
                }
            })
            .ok();
        Self {
            jobs: Some(jobs),
            errors,
            thread,
        }
    }

    pub fn save(&self, value: T) {
        if let Some(jobs) = &self.jobs {
            let _ = jobs.send(value);
        }
    }

    pub fn error(&self) -> Option<String> {
        self.errors.try_recv().ok()
    }
}

impl<T> Saver<T> {
    /// Espera a que se escriba lo pendiente; después no guarda más.
    pub fn finish(&mut self) {
        self.jobs = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl<T> Drop for Saver<T> {
    fn drop(&mut self) {
        self.finish();
    }
}

/// Guarda un JSON legible con escritura atómica (archivo temporal + rename).
pub fn save_json<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("No se pudo crear {}: {error}", parent.display()))?;
    }

    let mut json = serde_json::to_string_pretty(value)
        .map_err(|error| format!("No se pudo serializar {}: {error}", path.display()))?;
    json.push('\n');

    let temp_path = temp_path_for(path);
    // Sin `sync_all`, un corte de luz tras el rename puede dejar el archivo vacío.
    fs::File::create(&temp_path)
        .and_then(|mut file| {
            file.write_all(json.as_bytes())?;
            file.sync_all()
        })
        .map_err(|error| format!("No se pudo escribir {}: {error}", temp_path.display()))?;

    if let Err(error) = fs::rename(&temp_path, path) {
        let _ = fs::remove_file(&temp_path);
        return Err(format!("No se pudo guardar {}: {error}", path.display()));
    }

    Ok(())
}

fn temp_path_for(path: &Path) -> PathBuf {
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "koma.json".to_owned());
    path.with_file_name(format!(".{file_name}.tmp"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_saver_writes_the_last_value_before_finishing() {
        let dir = std::env::temp_dir().join(format!("koma-saver-{}", std::process::id()));
        let path = dir.join("valor.json");
        let mut saver = Saver::new(path.clone(), || {});
        for value in 0..5 {
            saver.save(value);
        }
        saver.finish();
        assert_eq!(load_json::<i32>(&path).unwrap(), Some(4));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_damaged_file_is_kept_aside_before_it_can_be_overwritten() {
        let dir = env::temp_dir().join(format!("koma-corrupt-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("library.json");
        fs::write(&path, "{\"items\": [").unwrap();

        assert!(load_json::<Vec<u8>>(&path).is_err());
        save_json(&path, &Vec::<u8>::new()).unwrap();

        let kept = fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .any(|entry| fs::read_to_string(entry.path()).unwrap() == "{\"items\": [");
        assert!(kept, "el contenido original tiene que seguir en disco");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn windows_paths_are_stored_with_forward_slashes() {
        assert_eq!(
            normalize_stored_path(r"\\?\C:\Users\Ana\Libros\Serie 1.cbz", true),
            "C:/Users/Ana/Libros/Serie 1.cbz"
        );
        assert_eq!(
            normalize_stored_path(r"C:\Users\Ana/Libros\Serie 1.cbz", true),
            "C:/Users/Ana/Libros/Serie 1.cbz"
        );
        assert_eq!(
            normalize_stored_path(r"\\?\UNC\servidor\comics\Serie.cbz", true),
            "//servidor/comics/Serie.cbz"
        );
    }

    #[test]
    fn windows_paths_restore_from_either_separator() {
        assert_eq!(
            restore_stored_path("C:/Users/Ana/Libros/Serie 1.cbz", true),
            r"C:\Users\Ana\Libros\Serie 1.cbz"
        );
        assert_eq!(
            restore_stored_path(r"C:\Users\Ana\Libros\Serie 1.cbz", true),
            r"C:\Users\Ana\Libros\Serie 1.cbz"
        );
        assert_eq!(
            restore_stored_path("C:/Users/Ana/Libros/Serie 1.cbz", false),
            "C:/Users/Ana/Libros/Serie 1.cbz"
        );
    }

    #[test]
    fn unix_paths_are_not_rewritten() {
        assert_eq!(
            normalize_stored_path("/home/ana/Libros/Serie 1.cbz", false),
            "/home/ana/Libros/Serie 1.cbz"
        );
        assert_eq!(
            normalize_stored_path(r"/home/ana/raro\name.cbz", false),
            r"/home/ana/raro\name.cbz"
        );
    }
}
