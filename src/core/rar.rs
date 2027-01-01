//! CBR: los RAR se leen con `bsdtar` (libarchive), que ya viene con casi todo
//! Linux y con Windows 10 o más (como `tar.exe`). Al leer en el
//! lector, el archivo se pasa una vez a un ZIP en la caché.

use std::ffi::OsString;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use super::library::zip_entry_is_page;

/// Muchos `.cbr` son ZIP y algún `.cbz` es RAR: decide el contenido.
pub fn is_rar(path: &Path) -> bool {
    let mut magic = [0; 4];
    File::open(path).is_ok_and(|mut file| file.read_exact(&mut magic).is_ok() && &magic == b"Rar!")
}

/// Todas las entradas del archivo.
pub fn list_entries(archive: &Path) -> Result<Vec<String>, String> {
    let names = run(archive, &["-tf"], None, 16 * 1024 * 1024)?;
    Ok(String::from_utf8_lossy(&names)
        .lines()
        .map(str::to_owned)
        .collect())
}

/// Páginas del archivo, en orden natural.
pub fn list_pages(archive: &Path) -> Result<Vec<String>, String> {
    pages_in(list_entries(archive)?)
}

/// Las imágenes de una lista de entradas, en orden natural.
pub fn pages_in(mut pages: Vec<String>) -> Result<Vec<String>, String> {
    pages.retain(|name| zip_entry_is_page(name));
    pages.sort_by(|left, right| natord::compare_ignore_case(left, right));
    if pages.is_empty() {
        return Err("no contiene imágenes compatibles (jpg, jpeg, png, webp)".to_owned());
    }
    Ok(pages)
}

/// Bytes de una página, hasta `limit`.
// shortcut: un proceso por página; en un RAR sólido cada una descomprime las
// anteriores. El lector usa `extract`; esto queda para portadas y ComicInfo.
pub fn read_page(archive: &Path, name: &str, limit: u64) -> Result<Vec<u8>, String> {
    run(archive, &["-xOf"], Some(name), limit)
}

/// Lo más que puede ocupar un CBR abierto.
pub const MAX_EXTRACTED_BYTES: u64 = 1024 * 1024 * 1024;

static CACHE_DIR: OnceLock<PathBuf> = OnceLock::new();
static EXTRACTIONS: AtomicU64 = AtomicU64::new(0);

/// Dónde van los CBR abiertos. Borra lo que dejó un cierre abrupto.
pub fn set_cache_dir(dir: PathBuf) {
    for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        let old = entry
            .metadata()
            .and_then(|metadata| metadata.modified())
            .ok()
            .and_then(|modified| modified.elapsed().ok())
            .is_some_and(|age| age.as_secs() > 24 * 60 * 60);
        if old {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    let _ = CACHE_DIR.set(dir);
}

/// Un archivo pasado a ZIP sin compresión; se borra al soltarlo.
#[derive(Debug)]
pub struct Extracted(pub PathBuf);

impl Drop for Extracted {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Pasa todo el archivo a un ZIP con un solo `bsdtar`: así no se escribe en
/// disco ninguna ruta que venga de adentro.
pub fn extract(archive: &Path, limit: u64) -> Result<Extracted, String> {
    let dir = CACHE_DIR.get().cloned().unwrap_or_else(std::env::temp_dir);
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    let out = Extracted(dir.join(format!(
        "koma-cbr-{}-{}.zip",
        std::process::id(),
        EXTRACTIONS.fetch_add(1, Ordering::Relaxed)
    )));
    let mut file = File::create(&out.0).map_err(|error| error.to_string())?;
    let mut source = OsString::from("@");
    source.push(archive);
    let flags = [
        "-cf",
        "-",
        "--format",
        "zip",
        "--options",
        "zip:compression=store",
    ];
    pipe(Path::new(&source), &flags, None, limit, &mut file)?;
    Ok(out)
}

fn run(archive: &Path, flags: &[&str], name: Option<&str>, limit: u64) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    pipe(archive, flags, name, limit, &mut bytes)?;
    Ok(bytes)
}

/// Corre `bsdtar` y copia su salida, hasta `limit` bytes.
fn pipe(
    archive: &Path,
    flags: &[&str],
    name: Option<&str>,
    limit: u64,
    sink: &mut impl Write,
) -> Result<(), String> {
    let mut command = tar();
    command.args(flags).arg(archive);
    if let Some(name) = name {
        command.arg("--").arg(literal(name));
    }
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("para leer CBR hace falta bsdtar (libarchive): {error}"))?;
    let read = child
        .stdout
        .take()
        .map(|out| std::io::copy(&mut out.take(limit + 1), sink));
    let too_big = matches!(read, Some(Ok(copied)) if copied > limit);
    if too_big || !matches!(read, Some(Ok(_))) {
        let _ = child.kill();
    }
    let status = child.wait().map_err(|error| error.to_string())?;
    if too_big {
        return Err(format!("supera el límite de {} MiB", limit / (1024 * 1024)));
    }
    if !matches!(read, Some(Ok(_))) || !status.success() {
        return Err("RAR dañado, cifrado o no soportado".to_owned());
    }
    Ok(())
}

/// `bsdtar` toma el nombre como patrón: se escapan sus comodines.
fn literal(name: &str) -> String {
    let mut pattern = String::with_capacity(name.len());
    for character in name.chars() {
        if matches!(character, '*' | '?' | '[' | '\\') {
            pattern.push('\\');
        }
        pattern.push(character);
    }
    pattern
}

#[cfg(not(windows))]
fn tar() -> Command {
    let mut command = Command::new("bsdtar");
    // Sin esto los nombres con acentos salen escapados.
    command.env("LC_ALL", "C.UTF-8");
    command
}

// shortcut: en Windows los nombres que no son ASCII pueden no coincidir; si
// pasa, listar y extraer con libarchive enlazada.
#[cfg(windows)]
pub fn tar() -> Command {
    use std::os::windows::process::CommandExt;
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let mut command = Command::new(Path::new(&root).join(r"System32\tar.exe"));
    // CREATE_NO_WINDOW: sin consola que parpadee en cada página.
    command.creation_flags(0x0800_0000);
    command
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_entries_whose_names_look_like_patterns() {
        // libarchive lee ZIP igual que RAR, y un ZIP se puede armar acá.
        let path = std::env::temp_dir().join(format!("koma-rar-{}.zip", std::process::id()));
        let mut zip = zip::ZipWriter::new(File::create(&path).unwrap());
        for (name, bytes) in [
            ("Tomo [1]/p10.png", "diez"),
            ("Tomo [1]/p2 *?.png", "dos"),
            ("Tomo [1]/p2 ab.png", "otra"),
            ("leeme.txt", "no"),
        ] {
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(bytes.as_bytes()).unwrap();
        }
        zip.finish().unwrap();

        let pages = list_pages(&path).unwrap();
        assert_eq!(
            pages,
            [
                "Tomo [1]/p2 *?.png",
                "Tomo [1]/p2 ab.png",
                "Tomo [1]/p10.png"
            ]
        );
        assert_eq!(read_page(&path, &pages[0], 100).unwrap(), b"dos");
        assert!(read_page(&path, &pages[0], 2).is_err());
        assert!(!is_rar(&path));

        let extracted = extract(&path, 1 << 20).unwrap();
        let zip_path = extracted.0.clone();
        let mut zip = zip::ZipArchive::new(File::open(&zip_path).unwrap()).unwrap();
        let mut bytes = String::new();
        zip.by_name(&pages[0])
            .unwrap()
            .read_to_string(&mut bytes)
            .unwrap();
        assert_eq!(bytes, "dos");
        assert!(extract(&path, 10).is_err());
        drop(extracted);
        assert!(!zip_path.exists());
        std::fs::remove_file(path).unwrap();
    }
}
