//! Escaneo de la biblioteca local y fusión con el progreso guardado.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use chrono::Utc;
use zip::ZipArchive;

use crate::core::comicinfo::{self, ComicInfo};
use crate::core::models::{ItemType, LibraryData, LibraryItem};
use crate::core::pdf::PdfDoc;
use crate::core::rar;
use crate::core::storage::{canonical_storage_path, path_from_storage, path_to_storage};
use crate::reader::epub::EpubDoc;
use crate::reader::source::file_stamp;

const IMAGE_EXTENSIONS: &[&str] = &["jpg", "jpeg", "png", "webp"];
const CBZ_EXTENSION: &str = "cbz";
const CBR_EXTENSION: &str = "cbr";
const PDF_EXTENSION: &str = "pdf";
const EPUB_EXTENSION: &str = "epub";
/// Abre el código que distingue los PDF bajados de un catálogo: `Título [1a2b3c4d]`.
pub const BOOK_ID_OPEN: &str = " [";

/// Un ítem detectado durante el escaneo, todavía sin progreso de lectura.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScannedItem {
    pub id: String,
    pub title: String,
    pub path: String,
    pub item_type: ItemType,
    pub total_pages: u32,
    pub author: Option<String>,
    /// Tamaño y fecha del archivo; `None` en las carpetas de imágenes.
    pub stamp: Option<String>,
}

/// Archivos ya escaneados, por ruta guardada.
pub type Known = HashMap<String, ScannedItem>;

/// Lo que ya se sabe de cada archivo, para no abrirlo si no cambió.
pub fn known_files(library: &LibraryData) -> Known {
    let entry = |item: &LibraryItem| {
        let stamp = item.stamp.clone()?;
        let scanned = ScannedItem {
            id: item.id.clone(),
            title: item.title.clone(),
            path: item.path.clone(),
            item_type: item.item_type,
            total_pages: item.total_pages,
            author: item.author.clone(),
            stamp: Some(stamp),
        };
        Some((item.path.clone(), scanned))
    };
    library.items.iter().filter_map(entry).collect()
}

/// Resultado de escanear una carpeta.
#[derive(Debug, Clone, Default)]
pub struct ScanOutcome {
    pub items: Vec<ScannedItem>,
    /// Avisos no fatales (por ejemplo, un `.cbz` corrupto que se omitió).
    pub warnings: Vec<String>,
}

/// Resumen de integrar un escaneo en la biblioteca existente.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MergeSummary {
    pub added: usize,
    pub updated: usize,
    pub total: usize,
}

/// Identificador estable derivado de la ruta normalizada (FNV-1a de 64 bits).
pub fn item_id(normalized_path: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in normalized_path.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// Extensiones de imagen soportadas por el lector.
pub fn is_supported_image_path(path: &Path) -> bool {
    path.extension()
        .and_then(OsStr::to_str)
        .is_some_and(|extension| {
            IMAGE_EXTENSIONS
                .iter()
                .any(|supported| extension.eq_ignore_ascii_case(supported))
        })
}

/// Cómic en un solo archivo: `.cbz` o `.cbr`.
pub fn is_cbz_path(path: &Path) -> bool {
    path.extension()
        .and_then(OsStr::to_str)
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case(CBZ_EXTENSION)
                || extension.eq_ignore_ascii_case(CBR_EXTENSION)
        })
}

pub fn is_pdf_path(path: &Path) -> bool {
    path.extension()
        .and_then(OsStr::to_str)
        .is_some_and(|extension| extension.eq_ignore_ascii_case(PDF_EXTENSION))
}

pub fn is_epub_path(path: &Path) -> bool {
    path.extension()
        .and_then(OsStr::to_str)
        .is_some_and(|extension| extension.eq_ignore_ascii_case(EPUB_EXTENSION))
}

/// Un libro suelto: no se encadena con los archivos de su carpeta.
pub fn is_book_path(path: &Path) -> bool {
    is_pdf_path(path) || is_epub_path(path)
}

/// Indica si una entrada interna de ZIP es una página mostrable.
///
/// Acepta separadores `/` y `\` (ZIPs creados en Windows) y descarta
/// directorios, archivos ocultos y metadatos de macOS.
pub fn zip_entry_is_page(name: &str) -> bool {
    let normalized = name.replace('\\', "/");
    let parts: Vec<&str> = normalized
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    let Some(file_name) = parts.last() else {
        return false;
    };

    if name.ends_with('/') || name.ends_with('\\') {
        return false;
    }
    if parts
        .iter()
        .any(|part| part.starts_with('.') || part.eq_ignore_ascii_case("__MACOSX"))
    {
        return false;
    }

    let path = Path::new(file_name);
    is_supported_image_path(path)
}

/// Infiere el tipo de contenido a partir de palabras clave del título.
///
/// `manga` → Manga; `book`, `libro`, `novela` o `novel` → Book; el resto se
/// considera Manhwa, el modo de lectura por defecto.
pub fn infer_type(title: &str) -> ItemType {
    let lower = title.to_lowercase();
    let contains_any = |needles: &[&str]| needles.iter().any(|needle| lower.contains(needle));

    if contains_any(&["manga"]) {
        ItemType::Manga
    } else if contains_any(&["book", "libro", "novela", "novel"]) {
        ItemType::Book
    } else {
        ItemType::Manhwa
    }
}

/// Escanea `root` de forma recursiva.
///
/// - Toda carpeta que contenga imágenes compatibles directamente es un ítem.
/// - Todo archivo `.cbz`, `.pdf` o `.epub` encontrado es un ítem (una unidad de lectura).
/// - No se siguen directorios simbólicos ni se entra en carpetas ocultas.
pub fn scan_root(root: &Path, known: &Known) -> ScanOutcome {
    let mut outcome = ScanOutcome::default();

    if !root.is_dir() {
        outcome.warnings.push(format!(
            "La carpeta seleccionada no existe o no es un directorio: {}",
            root.display()
        ));
        return outcome;
    }

    scan_dir(root, known, &mut outcome);
    outcome
}

fn scan_dir(dir: &Path, known: &Known, outcome: &mut ScanOutcome) {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) => {
            outcome
                .warnings
                .push(format!("No se pudo leer {}: {error}", dir.display()));
            return;
        }
    };

    let mut images: Vec<PathBuf> = Vec::new();
    let mut archives: Vec<PathBuf> = Vec::new();
    let mut subdirs: Vec<PathBuf> = Vec::new();

    for entry in entries.flatten() {
        let name = entry.file_name();
        if is_ignored_name(&name) {
            continue;
        }
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let path = entry.path();

        if file_type.is_dir() {
            subdirs.push(path);
        } else if file_type.is_file() {
            if is_supported_image_path(&path) {
                images.push(path);
            } else if is_cbz_path(&path) || is_book_path(&path) {
                archives.push(path);
            }
        }
    }

    if !images.is_empty() {
        images.sort_by(|left, right| {
            natord::compare_ignore_case(&file_name_lossy(left), &file_name_lossy(right))
        });

        let title = dir
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "Biblioteca".to_owned());
        let storage_path = canonical_storage_path(dir);

        let info = fs::File::open(dir.join(comicinfo::FILE_NAME))
            .ok()
            .and_then(read_comic_info);
        let mut item = ScannedItem {
            id: item_id(&storage_path),
            item_type: infer_type(&title),
            title,
            path: storage_path,
            total_pages: images.len() as u32,
            author: None,
            stamp: None,
        };
        apply_comic_info(&mut item, info);
        outcome.items.push(item);
    }

    archives.sort_by(|left, right| {
        natord::compare_ignore_case(&file_name_lossy(left), &file_name_lossy(right))
    });
    for archive_path in archives {
        if let Some(item) = known.get(&canonical_storage_path(&archive_path))
            && item.stamp == Some(file_stamp(&archive_path))
        {
            outcome.items.push(item.clone());
            continue;
        }
        match scan_archive(&archive_path) {
            Ok(item) => outcome.items.push(item),
            Err(error) => {
                outcome
                    .warnings
                    .push(format!("Se omitió {}: {error}", archive_path.display()));
            }
        }
    }

    subdirs.sort_by(|left, right| {
        natord::compare_ignore_case(&file_name_lossy(left), &file_name_lossy(right))
    });
    for subdir in subdirs {
        scan_dir(&subdir, known, outcome);
    }
}

fn without_book_id(name: &str) -> &str {
    name.strip_suffix(']')
        .and_then(|name| name.rsplit_once(BOOK_ID_OPEN))
        .filter(|(_, id)| id.len() == 8 && id.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .map_or(name, |(title, _)| title)
}

/// Lee lo necesario de un `.cbz`, `.pdf` o `.epub` para listarlo.
pub fn scan_archive(path: &Path) -> Result<ScannedItem, String> {
    let mut title = path
        .file_stem()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Sin título".to_owned());
    // Antes de leerlo: si cambia mientras tanto, el próximo escaneo lo ve.
    let stamp = Some(file_stamp(path));
    let mut author = None;
    let mut info = None;
    let total_pages = if is_epub_path(path) {
        let doc = EpubDoc::open(path)?;
        title = doc.title.unwrap_or(title);
        author = doc.author;
        doc.chapters.len() as u32
    } else if is_pdf_path(path) {
        title = without_book_id(&title).to_owned();
        PdfDoc::new(path.to_owned()).page_count()? as u32
    } else if rar::is_rar(path) {
        let entries = rar::list_entries(path)?;
        info = entries
            .iter()
            .filter(|name| comicinfo::is_entry(name))
            .min_by_key(|name| name.len())
            .and_then(|name| rar::read_page(path, name, comicinfo::MAX_BYTES).ok())
            .map(|bytes| ComicInfo::parse(&bytes));
        rar::pages_in(entries)?.len() as u32
    } else {
        let (pages, comic) = count_cbz_pages(path)?;
        info = comic;
        pages
    };
    let storage_path = canonical_storage_path(path);
    let mut item = ScannedItem {
        id: item_id(&storage_path),
        item_type: if is_book_path(path) {
            ItemType::Book
        } else {
            infer_type(&title)
        },
        title,
        path: storage_path,
        total_pages,
        author,
        stamp,
    };
    apply_comic_info(&mut item, info);
    Ok(item)
}

/// Lo que diga `ComicInfo.xml` manda sobre lo inferido del nombre.
fn apply_comic_info(item: &mut ScannedItem, info: Option<ComicInfo>) {
    let Some(info) = info else {
        return;
    };
    if let Some(title) = info.title() {
        item.title = title;
    }
    if let Some(item_type) = info.item_type() {
        item.item_type = item_type;
    }
    item.author = info.author().or(item.author.take());
}

fn read_comic_info(source: impl Read) -> Option<ComicInfo> {
    let mut bytes = Vec::new();
    source
        .take(comicinfo::MAX_BYTES)
        .read_to_end(&mut bytes)
        .ok()?;
    Some(ComicInfo::parse(&bytes))
}

/// Capítulos de la misma serie que `item`: los ítems que comparten carpeta
/// padre, en orden natural. Incluye al propio ítem. Cada PDF o EPUB es un libro
/// suelto: no se encadena con sus vecinos.
pub fn series_siblings(items: &[LibraryItem], item: &LibraryItem) -> Vec<LibraryItem> {
    fn name(path: &str) -> &str {
        path.rsplit_once('/').map_or(path, |(_, name)| name)
    }
    let is_book = |other: &LibraryItem| is_book_path(Path::new(&other.path));
    if is_book(item) {
        return vec![item.clone()];
    }
    let mut series: Vec<LibraryItem> = items
        .iter()
        .filter(|other| other.series_key() == item.series_key() && !is_book(other))
        .cloned()
        .collect();
    series.sort_by(|left, right| natord::compare_ignore_case(name(&left.path), name(&right.path)));
    series
}

/// Integra un escaneo en la biblioteca existente preservando el progreso.
///
/// Los ítems se identifican por `id` (hash de la ruta canónica), así que
/// reescanear actualiza los existentes en lugar de duplicarlos.
pub fn merge_scan(library: &mut LibraryData, outcome: &ScanOutcome) -> MergeSummary {
    let mut summary = MergeSummary::default();

    for scanned in &outcome.items {
        let total_pages = scanned.total_pages.max(1);
        if let Some(existing) = library.items.iter_mut().find(|item| item.id == scanned.id) {
            existing.stamp.clone_from(&scanned.stamp);
            let clamped_page = existing.last_page.min(total_pages - 1);
            let changed = existing.title != scanned.title
                || existing.path != scanned.path
                || existing.item_type != scanned.item_type
                || existing.total_pages != total_pages
                || existing.author != scanned.author
                || existing.last_page != clamped_page;

            if changed {
                existing.title = scanned.title.clone();
                existing.path = scanned.path.clone();
                existing.item_type = scanned.item_type;
                existing.total_pages = total_pages;
                existing.author = scanned.author.clone();
                existing.last_page = clamped_page;
                existing.updated_at = Utc::now();
                summary.updated += 1;
            }
        } else {
            library.items.push(LibraryItem {
                id: scanned.id.clone(),
                title: scanned.title.clone(),
                path: scanned.path.clone(),
                item_type: scanned.item_type,
                last_chapter: None,
                last_page: 0,
                total_pages,
                updated_at: Utc::now(),
                opened_at: None,
                author: scanned.author.clone(),
                chapter_permille: 0,
                stamp: scanned.stamp.clone(),
            });
            summary.added += 1;
        }
    }

    library.items.sort_by(|left, right| {
        natord::compare_ignore_case(&left.title, &right.title)
            .then_with(|| left.path.cmp(&right.path))
    });
    summary.total = library.items.len();
    summary
}

/// Recuerda `root` y quita los ítems de esa carpeta que ya no están en disco.
/// Devuelve cuántos quitó.
pub fn sync_root(library: &mut LibraryData, root: &Path, outcome: &ScanOutcome) -> usize {
    // Un escaneo vacío suele ser un disco sin montar: no se borra nada.
    if outcome.items.is_empty() {
        return 0;
    }
    let root = canonical_storage_path(root);
    if !library.library_roots.contains(&root) {
        library.library_roots.push(root.clone());
    }
    let inside = format!("{}/", root.trim_end_matches('/'));
    let before = library.items.len();
    library.items.retain(|item| {
        !item.path.starts_with(&inside)
            || !matches!(path_from_storage(&item.path).try_exists(), Ok(false))
    });
    before - library.items.len()
}

/// Migra rutas cargadas de `library.json` al formato normalizado y recalcula
/// los identificadores que hayan quedado asociados a separadores antiguos.
///
/// Es importante en Windows: una ruta guardada como `C:\Libros\A` y otra como
/// `C:/Libros/A` representan el mismo ítem y deben fusionarse.
pub fn normalize_loaded_library(library: &mut LibraryData) {
    let mut seen_ids = HashSet::new();
    let mut index = 0;

    while index < library.items.len() {
        let item = &mut library.items[index];

        // Acepta `/` y `\` al leer y vuelve al formato canónico `/`.
        let canonical = path_to_storage(&path_from_storage(&item.path));
        item.path = canonical;
        item.id = item_id(&item.path);
        item.total_pages = item.total_pages.max(1);
        item.last_page = item.last_page.min(item.total_pages - 1);

        if seen_ids.insert(item.id.clone()) {
            index += 1;
        } else {
            // Duplicado tras normalizar separadores: conserva el primero.
            library.items.remove(index);
        }
    }

    library.items.sort_by(|left, right| {
        natord::compare_ignore_case(&left.title, &right.title)
            .then_with(|| left.path.cmp(&right.path))
    });

    // Deduplica el progreso remoto por (servidor, capítulo) conservando la
    // entrada actualizada más recientemente y normalizando sus límites.
    let mut progress: Vec<crate::core::models::RemoteProgress> = Vec::new();
    for mut entry in library.remote_progress.drain(..) {
        entry.total_pages = entry.total_pages.max(1);
        entry.last_page = entry.last_page.min(entry.total_pages - 1);
        if let Some(existing) = progress
            .iter_mut()
            .find(|stored| stored.server == entry.server && stored.chapter_id == entry.chapter_id)
        {
            if entry.updated_at >= existing.updated_at {
                *existing = entry;
            }
        } else {
            progress.push(entry);
        }
    }
    library.remote_progress = progress;
}

/// Páginas de un CBZ y su `ComicInfo.xml`, si trae.
fn count_cbz_pages(path: &Path) -> Result<(u32, Option<ComicInfo>), String> {
    let file = File::open(path).map_err(|error| format!("no se pudo abrir: {error}"))?;
    let mut archive =
        ZipArchive::new(file).map_err(|error| format!("CBZ/ZIP inválido: {error}"))?;

    let mut pages = 0u32;
    let mut info: Option<(usize, usize)> = None;
    for index in 0..archive.len() {
        let entry = archive
            .by_index_raw(index)
            .map_err(|error| format!("entrada ZIP inválida: {error}"))?;
        if entry.is_dir() {
            continue;
        }
        let name = entry
            .name()
            .map(|name| name.into_owned())
            .unwrap_or_default();
        if zip_entry_is_page(&name) {
            pages += 1;
        } else if comicinfo::is_entry(&name) && info.is_none_or(|(length, _)| name.len() < length) {
            info = Some((name.len(), index));
        }
    }

    if pages == 0 {
        Err("no contiene imágenes compatibles (jpg, jpeg, png, webp)".to_owned())
    } else {
        let info = info.and_then(|(_, index)| read_comic_info(archive.by_index(index).ok()?));
        Ok((pages, info))
    }
}

fn file_name_lossy(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn is_ignored_name(name: &OsStr) -> bool {
    let name = name.to_string_lossy();
    name.starts_with('.') || name.eq_ignore_ascii_case("__MACOSX")
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::DateTime;
    use std::io::Write;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(test_name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "koma-test-{test_name}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_dummy(path: &Path) {
        fs::write(path, b"dummy").unwrap();
    }

    fn write_cbz(path: &Path, entries: &[(&str, &[u8])]) {
        let file = File::create(path).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for (name, bytes) in entries {
            writer.start_file(*name, options).unwrap();
            writer.write_all(bytes).unwrap();
        }
        writer.finish().unwrap();
    }

    #[test]
    fn natural_order_and_supported_extensions() {
        let dir = temp_dir("natural");
        let root = dir.join("Biblioteca");
        let manga = root.join("Manga Ejemplo");
        fs::create_dir_all(&manga).unwrap();
        for name in ["10.JPG", "2.jpeg", "1.png", "portada.webp", "notas.txt"] {
            write_dummy(&manga.join(name));
        }
        write_cbz(
            &root.join("Serie 2.cbz"),
            &[
                ("10.png", b"x"),
                ("2.png", b"x"),
                ("1.png", b"x"),
                ("__MACOSX/1.png", b"x"),
                ("leeme.txt", b"x"),
            ],
        );
        write_cbz(&root.join("Serie 10.cbz"), &[("001.jpg", b"x")]);
        fs::write(root.join("Serie 1.cbz"), b"no es un zip").unwrap();

        let outcome = scan_root(&root, &Known::new());
        assert_eq!(outcome.items.len(), 3, "items: {:?}", outcome.items);
        assert_eq!(outcome.warnings.len(), 1);

        let manga_item = outcome
            .items
            .iter()
            .find(|item| item.title == "Manga Ejemplo")
            .unwrap();
        assert_eq!(manga_item.total_pages, 4);
        assert_eq!(manga_item.item_type, ItemType::Manga);

        let serie_2 = outcome
            .items
            .iter()
            .find(|item| item.title == "Serie 2")
            .unwrap();
        assert_eq!(serie_2.total_pages, 3);

        let serie_10 = outcome
            .items
            .iter()
            .find(|item| item.title == "Serie 10")
            .unwrap();
        assert_eq!(serie_10.total_pages, 1);

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn comic_info_names_archives_and_folders() {
        let dir = temp_dir("comicinfo");
        let xml =
            b"<ComicInfo><Series>Faro</Series><Number>2</Number><Manga>Yes</Manga></ComicInfo>";
        let mut zip = zip::ZipWriter::new(fs::File::create(dir.join("x.cbz")).unwrap());
        for (name, bytes) in [("ComicInfo.xml", &xml[..]), ("001.png", b"p")] {
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            std::io::Write::write_all(&mut zip, bytes).unwrap();
        }
        zip.finish().unwrap();
        fs::create_dir(dir.join("cap")).unwrap();
        fs::write(dir.join("cap/001.png"), b"p").unwrap();
        fs::write(dir.join("cap/ComicInfo.xml"), xml).unwrap();

        let outcome = scan_root(&dir, &Known::new());
        assert_eq!(outcome.items.len(), 2);
        for item in &outcome.items {
            assert_eq!(item.title, "Faro 2");
            assert_eq!(item.item_type, ItemType::Manga);
            assert_eq!(item.total_pages, 1);
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn infer_type_uses_keywords() {
        assert_eq!(infer_type("Mi Manga Favorito"), ItemType::Manga);
        assert_eq!(infer_type("Libro de Aventuras"), ItemType::Book);
        assert_eq!(infer_type("Novela ligera"), ItemType::Book);
        assert_eq!(infer_type("Solo Leveling"), ItemType::Manhwa);
    }

    #[test]
    fn rescan_drops_deleted_items_and_removal_can_take_a_whole_folder() {
        let dir = temp_dir("sync");
        for chapter in ["Serie/1", "Serie/2", "Serie/3", "Otra/1"] {
            fs::create_dir_all(dir.join(chapter)).unwrap();
            write_dummy(&dir.join(chapter).join("1.jpg"));
        }
        let mut library = LibraryData::default();
        let outcome = scan_root(&dir, &Known::new());
        merge_scan(&mut library, &outcome);
        assert_eq!(sync_root(&mut library, &dir, &outcome), 0);
        assert_eq!(library.library_roots.len(), 1);

        fs::remove_dir_all(dir.join("Serie/3")).unwrap();
        let outcome = scan_root(&dir, &Known::new());
        merge_scan(&mut library, &outcome);
        assert_eq!(sync_root(&mut library, &dir, &outcome), 1);
        assert_eq!(library.items.len(), 3);
        // Un escaneo vacío (disco sin montar) no borra nada.
        assert_eq!(sync_root(&mut library, &dir, &ScanOutcome::default()), 0);

        let id = library
            .items
            .iter()
            .find(|item| item.path.ends_with("Serie/1"))
            .unwrap()
            .id
            .clone();
        assert_eq!(library.remove_local(&id, true), 2);
        assert_eq!(library.items.len(), 1);
        let id = library.items[0].id.clone();
        assert_eq!(library.remove_local(&id, false), 1);
        assert!(library.items.is_empty());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn merge_preserves_progress_and_clamps_it() {
        let dir = temp_dir("merge");
        let series = dir.join("Solo Leveling");
        fs::create_dir_all(&series).unwrap();
        for page in 1..=3 {
            write_dummy(&series.join(format!("{page}.jpg")));
        }

        let outcome = scan_root(&dir, &Known::new());
        let mut library = LibraryData::default();
        let first = merge_scan(&mut library, &outcome);
        assert_eq!(first.added, 1);
        assert_eq!(library.items.len(), 1);

        let item = &mut library.items[0];
        assert!(item.set_progress(2, 3));
        let timestamp = item.updated_at;

        let second = merge_scan(&mut library, &outcome);
        assert_eq!(second.added, 0);
        assert_eq!(second.updated, 0);
        assert_eq!(library.items[0].last_page, 2);
        assert_eq!(library.items[0].updated_at, timestamp);

        // Si el capítulo se reduce a una página, el progreso se ajusta.
        fs::remove_file(series.join("2.jpg")).unwrap();
        fs::remove_file(series.join("3.jpg")).unwrap();
        let shrunk = scan_root(&dir, &Known::new());
        let summary = merge_scan(&mut library, &shrunk);
        assert_eq!(summary.updated, 1);
        assert_eq!(library.items[0].total_pages, 1);
        assert_eq!(library.items[0].last_page, 0);

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn normalization_merges_duplicate_windows_paths() {
        let mut library = LibraryData {
            library_roots: Vec::new(),
            marks: Default::default(),
            marks_at: Default::default(),
            highlights: Default::default(),
            text_highlights: Default::default(),
            categories: Default::default(),
            remote_progress: Vec::new(),
            remote_bookmarks: Vec::new(),
            remote_read: Vec::new(),
            items: vec![
                LibraryItem {
                    id: "viejo-1".into(),
                    title: "A".into(),
                    path: "C:/Libros/A".into(),
                    item_type: ItemType::Manhwa,
                    last_chapter: None,
                    last_page: 4,
                    total_pages: 10,
                    updated_at: Utc::now(),
                    opened_at: None,
                    author: None,
                    chapter_permille: 0,
                    stamp: None,
                },
                LibraryItem {
                    id: "viejo-2".into(),
                    title: "A".into(),
                    path: "C:/Libros/A".into(),
                    item_type: ItemType::Manhwa,
                    last_chapter: None,
                    last_page: 0,
                    total_pages: 10,
                    updated_at: Utc::now(),
                    opened_at: None,
                    author: None,
                    chapter_permille: 0,
                    stamp: None,
                },
            ],
        };

        normalize_loaded_library(&mut library);
        assert_eq!(library.items.len(), 1);
        assert_eq!(library.items[0].last_page, 4);
        assert_eq!(library.items[0].id, item_id("C:/Libros/A"));
    }

    #[test]
    fn normalization_deduplicates_remote_progress_by_server_and_chapter() {
        use crate::core::models::RemoteProgress;

        let mut library = LibraryData {
            library_roots: Vec::new(),
            marks: Default::default(),
            marks_at: Default::default(),
            highlights: Default::default(),
            text_highlights: Default::default(),
            categories: Default::default(),
            items: Vec::new(),
            remote_bookmarks: Vec::new(),
            remote_read: Vec::new(),
            remote_progress: vec![
                RemoteProgress {
                    server: "http://127.0.0.1:4567".into(),
                    chapter_id: 9,
                    manga_id: 3,
                    title: "Serie — Capítulo 1".into(),
                    last_page: 99,
                    total_pages: 0,
                    updated_at: DateTime::from_timestamp(10, 0).unwrap(),
                    permille: 0,
                },
                RemoteProgress {
                    server: "http://127.0.0.1:4567".into(),
                    chapter_id: 9,
                    manga_id: 3,
                    title: "Serie — Capítulo 1".into(),
                    last_page: 2,
                    total_pages: 8,
                    updated_at: DateTime::from_timestamp(20, 0).unwrap(),
                    permille: 0,
                },
            ],
        };
        normalize_loaded_library(&mut library);
        assert_eq!(library.remote_progress.len(), 1);
        assert_eq!(library.remote_progress[0].last_page, 2);
        assert_eq!(library.remote_progress[0].total_pages, 8);

        let mut single = LibraryData {
            library_roots: Vec::new(),
            marks: Default::default(),
            marks_at: Default::default(),
            highlights: Default::default(),
            text_highlights: Default::default(),
            categories: Default::default(),
            items: Vec::new(),
            remote_bookmarks: Vec::new(),
            remote_read: Vec::new(),
            remote_progress: vec![RemoteProgress {
                server: "http://127.0.0.1:4567".into(),
                chapter_id: 1,
                manga_id: 1,
                title: "S — C".into(),
                last_page: 50,
                total_pages: 0,
                updated_at: DateTime::from_timestamp(1, 0).unwrap(),
                permille: 0,
            }],
        };
        normalize_loaded_library(&mut single);
        assert_eq!(single.remote_progress[0].total_pages, 1);
        assert_eq!(single.remote_progress[0].last_page, 0);
    }

    #[test]
    fn pdfs_are_books_and_do_not_chain_with_their_neighbours() {
        let root = temp_dir("pdf");
        let pdf = crate::core::pdf::tests::sample_pdf(3);
        fs::write(root.join("A.pdf"), &pdf).unwrap();
        fs::write(root.join("B manga.PDF"), &pdf).unwrap();
        fs::write(root.join("roto.pdf"), b"no").unwrap();

        let outcome = scan_root(&root, &Known::new());
        assert_eq!(outcome.items.len(), 2);
        assert!(
            outcome
                .items
                .iter()
                .all(|item| item.item_type == ItemType::Book)
        );
        assert!(outcome.items.iter().all(|item| item.total_pages == 3));
        assert_eq!(outcome.warnings.len(), 1);

        let mut library = LibraryData::default();
        merge_scan(&mut library, &outcome);
        assert_eq!(series_siblings(&library.items, &library.items[0]).len(), 1);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn epubs_are_listed_with_metadata_and_stay_single_books() {
        let dir = temp_dir("epub");
        crate::reader::epub::write_sample_epub(&dir.join("a.epub"));
        crate::reader::epub::write_sample_epub(&dir.join("b.EPUB"));
        fs::write(dir.join("roto.epub"), b"no es un zip").unwrap();

        let outcome = scan_root(&dir, &Known::new());
        assert_eq!(outcome.items.len(), 2);
        assert_eq!(outcome.warnings.len(), 1);
        let mut library = LibraryData::default();
        merge_scan(&mut library, &outcome);
        let item = &mut library.items[0];
        assert_eq!(item.title, "El faro & la niebla");
        assert_eq!(item.author.as_deref(), Some("Ana Ruiz, Leo Paz"));
        assert_eq!((item.item_type, item.total_pages), (ItemType::Book, 2));
        assert!(item.set_book_progress(1, 2, 250));
        assert!(!item.set_book_progress(1, 2, 250));

        // Reescanear conserva el progreso dentro del capítulo.
        merge_scan(&mut library, &outcome);
        assert_eq!(library.items[0].chapter_permille, 250);
        assert_eq!(library.items[0].fraction(), 0.625);

        // Dos libros de una carpeta son dos filas del Historial, sin cadena.
        for item in &mut library.items {
            item.touch_history();
        }
        assert_eq!(library.local_history().len(), 2);
        assert_eq!(series_siblings(&library.items, &library.items[0]).len(), 1);
        fs::remove_dir_all(&dir).unwrap();
    }
}
