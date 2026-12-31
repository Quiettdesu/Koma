//! Fuentes de páginas: carpetas de imágenes, archivos `.cbz`/`.cbr` y PDF.

use std::fs::{self, File};
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use image::RgbaImage;
use zip::ZipArchive;

use crate::core::library::{is_cbz_path, is_pdf_path, is_supported_image_path, zip_entry_is_page};
use crate::core::models::LibraryItem;
use crate::core::pdf::PdfDoc;
use crate::core::rar;
use crate::core::storage::path_from_storage;
use crate::reader::page_image::fit_to_width;

/// Límite de seguridad para una página ya descomprimida (256 MiB).
pub(crate) const MAX_PAGE_BYTES: u64 = 256 * 1024 * 1024;

/// Al leer dimensiones de un CBZ solo se descomprimen los primeros 64 KiB de
/// la entrada; si la cabecera no alcanza, se reintenta con la página completa.
const DIMENSION_PREFIX_BYTES: u64 = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZipPage {
    /// Índice original dentro del archivo ZIP.
    pub index: usize,
    pub name: String,
}

/// Origen de las páginas de un ítem de la biblioteca.
#[derive(Debug, Clone)]
pub enum PageSource {
    Folder {
        pages: Vec<PathBuf>,
    },
    Cbz {
        archive_path: PathBuf,
        pages: Vec<ZipPage>,
    },
    Pdf(Arc<PdfDoc>),
    /// CBR (o un `.cbz` que en realidad es RAR).
    Rar {
        archive_path: PathBuf,
        pages: Vec<String>,
        /// El archivo entero pasado a ZIP, cuando lo abre el lector.
        extracted: Arc<OnceLock<Option<rar::Extracted>>>,
    },
    /// Páginas de un capítulo remoto de Suwayomi. Las URLs ya están resueltas
    /// contra la base del servidor.
    Remote {
        pages: Vec<String>,
    },
}

impl PageSource {
    /// Crea una fuente remota a partir de URLs absolutas de páginas.
    pub fn remote(pages: Vec<String>) -> Result<Self, String> {
        let pages: Vec<String> = pages
            .into_iter()
            .map(|url| url.trim().to_owned())
            .filter(|url| !url.is_empty())
            .collect();
        if pages.is_empty() {
            return Err("el capítulo remoto no tiene páginas".to_owned());
        }
        Ok(Self::Remote { pages })
    }

    /// Abre la fuente correspondiente a un ítem local (carpeta, `.cbz` o PDF).
    pub fn open(item: &LibraryItem) -> Result<Self, String> {
        let path = path_from_storage(&item.path);

        if path.is_dir() {
            let pages = list_folder_pages(&path)?;
            if pages.is_empty() {
                return Err("la carpeta no contiene imágenes compatibles".to_owned());
            }
            return Ok(Self::Folder { pages });
        }

        if path.is_file() {
            if is_pdf_path(&path) {
                return Ok(Self::Pdf(Arc::new(PdfDoc::new(path))));
            }
            if !is_cbz_path(&path) {
                return Err("la ruta no es una carpeta ni un archivo .cbz o .pdf".to_owned());
            }
            if rar::is_rar(&path) {
                let pages = rar::list_pages(&path)?;
                return Ok(Self::Rar {
                    archive_path: path,
                    pages,
                    extracted: Arc::default(),
                });
            }
            let pages = list_zip_pages(&path)?;
            return Ok(Self::Cbz {
                archive_path: path,
                pages,
            });
        }

        Err(format!("la ruta ya no existe: {}", item.path))
    }

    pub fn len(&self) -> usize {
        match self {
            Self::Folder { pages } => pages.len(),
            Self::Cbz { pages, .. } => pages.len(),
            Self::Pdf(doc) => doc.page_count().unwrap_or(0),
            Self::Rar { pages, .. } => pages.len(),
            Self::Remote { pages } => pages.len(),
        }
    }

    /// Clave estable para la caché en disco de portadas locales. Incluye una
    /// huella del archivo fuente (tamaño y mtime) para invalidar la miniatura
    /// si cambia la primera página o el CBZ.
    pub fn cover_cache_key(&self, item: &LibraryItem) -> String {
        match self {
            Self::Folder { pages } => {
                let first = pages
                    .first()
                    .map(|path| file_stamp(path))
                    .unwrap_or_else(|| "none".to_owned());
                format!("folder:{}:{}:{first}", item.id, pages.len())
            }
            Self::Cbz { archive_path, .. } => {
                format!("cbz:{}:{}", item.id, file_stamp(archive_path))
            }
            Self::Rar { archive_path, .. } => {
                format!("cbr:{}:{}", item.id, file_stamp(archive_path))
            }
            Self::Pdf(doc) => format!("pdf:{}:{}", item.id, file_stamp(&doc.path)),
            Self::Remote { pages } => format!(
                "remote:{}:{}",
                item.id,
                pages.first().map(String::as_str).unwrap_or("")
            ),
        }
    }

    /// Lee los bytes completos de una página (0-based).
    pub fn read_bytes(&self, page: usize) -> Result<Vec<u8>, String> {
        match self {
            Self::Folder { pages } => {
                let path = pages
                    .get(page)
                    .ok_or_else(|| format!("página {page} fuera de rango"))?;
                let metadata = fs::metadata(path)
                    .map_err(|error| format!("no se pudo leer {}: {error}", path.display()))?;
                if metadata.len() > MAX_PAGE_BYTES {
                    return Err(format!(
                        "la imagen supera el límite de {} MiB",
                        MAX_PAGE_BYTES / (1024 * 1024)
                    ));
                }
                fs::read(path)
                    .map_err(|error| format!("no se pudo leer {}: {error}", path.display()))
            }
            Self::Cbz {
                archive_path,
                pages,
            } => {
                let zip_page = pages
                    .get(page)
                    .ok_or_else(|| format!("página {page} fuera de rango"))?;
                let file = File::open(archive_path).map_err(|error| {
                    format!("no se pudo abrir {}: {error}", archive_path.display())
                })?;
                let mut archive =
                    ZipArchive::new(file).map_err(|error| format!("CBZ inválido: {error}"))?;
                let entry = archive
                    .by_index(zip_page.index)
                    .map_err(|error| format!("no se pudo leer «{}»: {error}", zip_page.name))?;

                if entry.encrypted() {
                    return Err("la entrada del CBZ está cifrada y no se puede leer".to_owned());
                }
                if entry.size() > MAX_PAGE_BYTES {
                    return Err(format!(
                        "la página supera el límite de {} MiB",
                        MAX_PAGE_BYTES / (1024 * 1024)
                    ));
                }

                read_limited(entry, MAX_PAGE_BYTES, &zip_page.name)
            }
            Self::Pdf(_) => Err("un PDF no tiene imágenes sueltas".to_owned()),
            Self::Rar {
                archive_path,
                pages,
                extracted,
            } => {
                let name = pages
                    .get(page)
                    .ok_or_else(|| format!("página {page} fuera de rango"))?;
                if let Some(Some(zip)) = extracted.get()
                    && let Ok(bytes) = read_zip_entry(&zip.0, name)
                {
                    return Ok(bytes);
                }
                rar::read_page(archive_path, name, MAX_PAGE_BYTES)
            }
            Self::Remote { pages } => {
                let url = pages
                    .get(page)
                    .ok_or_else(|| format!("página {page} fuera de rango"))?;
                let bytes = crate::repos::suwayomi::download_image_bytes(url)
                    .map_err(|error| error.to_string())?;
                if bytes.len() as u64 > MAX_PAGE_BYTES {
                    return Err(format!(
                        "la imagen supera el límite de {} MiB",
                        MAX_PAGE_BYTES / (1024 * 1024)
                    ));
                }
                Ok(bytes)
            }
        }
    }

    /// Lee las dimensiones (ancho, alto) sin decodificar los píxeles.
    pub fn dimensions(&self, page: usize) -> Result<(u32, u32), String> {
        match self {
            Self::Folder { pages } => {
                let path = pages
                    .get(page)
                    .ok_or_else(|| format!("página {page} fuera de rango"))?;
                image::image_dimensions(path)
                    .map_err(|error| format!("cabecera de imagen inválida: {error}"))
            }
            Self::Cbz {
                archive_path,
                pages,
            } => {
                let zip_page = pages
                    .get(page)
                    .ok_or_else(|| format!("página {page} fuera de rango"))?;

                zip_dimensions(&mut open_zip(archive_path)?, zip_page.index)
            }
            Self::Pdf(doc) => doc.dimensions(page),
            Self::Rar { .. } | Self::Remote { .. } => {
                // Las páginas remotas se abren de forma asíncrona en el lector;
                // esta ruta bloqueante queda para usos puntuales (tests, portada).
                let bytes = self.read_bytes(page)?;
                dimensions_from_bytes(&bytes)
                    .ok_or_else(|| "cabecera de imagen inválida o formato no soportado".to_owned())
            }
        }
    }

    /// Dimensiones de todas las páginas, abriendo el archivo una sola vez. En
    /// un CBR además lo extrae, así leer cada página no relanza `bsdtar`.
    pub fn dimensions_all(&self) -> Vec<Result<(u32, u32), String>> {
        match self {
            Self::Cbz {
                archive_path,
                pages,
            } => match open_zip(archive_path) {
                Ok(mut archive) => pages
                    .iter()
                    .map(|page| zip_dimensions(&mut archive, page.index))
                    .collect(),
                Err(error) => pages.iter().map(|_| Err(error.clone())).collect(),
            },
            Self::Rar {
                archive_path,
                pages,
                extracted,
            } => {
                let zip = extracted
                    .get_or_init(|| rar::extract(archive_path, rar::MAX_EXTRACTED_BYTES).ok());
                let mut archive = zip.as_ref().and_then(|zip| open_zip(&zip.0).ok());
                pages
                    .iter()
                    .enumerate()
                    .map(|(page, name)| {
                        match archive
                            .as_mut()
                            .and_then(|archive| Some((archive.index_for_name(name)?, archive)))
                        {
                            Some((index, archive)) => zip_dimensions(archive, index),
                            None => self.dimensions(page),
                        }
                    })
                    .collect()
            }
            _ => (0..self.len()).map(|page| self.dimensions(page)).collect(),
        }
    }

    /// Píxeles de una página para mostrarla a `width` píxeles de ancho, y el
    /// ancho pedido si no son los originales.
    pub fn rgba(&self, page: usize, width: u32) -> Result<(RgbaImage, Option<u32>), String> {
        match self {
            Self::Pdf(doc) => Ok((doc.render(page, width)?, Some(width))),
            _ => {
                let image = decode_rgba(&self.read_bytes(page)?)?;
                Ok(fit_to_width(image, width))
            }
        }
    }

    /// Portada (primera página) como RGBA.
    pub fn cover_rgba(&self) -> Result<RgbaImage, String> {
        match self {
            // El doble del ancho de una miniatura alcanza.
            Self::Pdf(doc) => doc.render(0, 640),
            _ => decode_rgba(&self.read_bytes(0)?),
        }
    }
}

pub(crate) fn file_stamp(path: &Path) -> String {
    let Ok(metadata) = fs::metadata(path) else {
        return "missing".to_owned();
    };
    let modified = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    format!("{}:{modified}", metadata.len())
}

fn list_folder_pages(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let entries =
        fs::read_dir(dir).map_err(|error| format!("no se pudo leer {}: {error}", dir.display()))?;

    let mut pages: Vec<PathBuf> = entries
        .flatten()
        .filter_map(|entry| {
            let file_type = entry.file_type().ok()?;
            if !file_type.is_file() {
                return None;
            }
            let path = entry.path();
            is_supported_image_path(&path).then_some(path)
        })
        .collect();

    pages.sort_by(|left, right| {
        let left_name = left
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let right_name = right
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        natord::compare_ignore_case(&left_name, &right_name)
    });

    Ok(pages)
}

fn list_zip_pages(path: &Path) -> Result<Vec<ZipPage>, String> {
    let file = File::open(path)
        .map_err(|error| format!("no se pudo abrir {}: {error}", path.display()))?;
    let mut archive = ZipArchive::new(file).map_err(|error| format!("CBZ inválido: {error}"))?;

    let mut pages = Vec::new();
    for index in 0..archive.len() {
        let entry = archive
            .by_index(index)
            .map_err(|error| format!("entrada ZIP inválida: {error}"))?;
        if entry.is_dir() {
            continue;
        }
        let Ok(name) = entry.name() else {
            continue;
        };
        if zip_entry_is_page(&name) {
            pages.push(ZipPage {
                index,
                name: name.into_owned(),
            });
        }
    }

    pages.sort_by(|left, right| {
        natord::compare_ignore_case(&left.name, &right.name)
            .then_with(|| left.index.cmp(&right.index))
    });

    if pages.is_empty() {
        return Err("el CBZ no contiene imágenes compatibles".to_owned());
    }

    Ok(pages)
}

pub(crate) fn read_limited<R: Read>(reader: R, limit: u64, name: &str) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    reader
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|error| format!("no se pudo descomprimir «{name}»: {error}"))?;

    if bytes.len() as u64 > limit {
        return Err(format!(
            "«{name}» supera el límite de {} MiB",
            limit / (1024 * 1024)
        ));
    }
    Ok(bytes)
}

fn open_zip(path: &Path) -> Result<ZipArchive<File>, String> {
    let file = File::open(path)
        .map_err(|error| format!("no se pudo abrir {}: {error}", path.display()))?;
    ZipArchive::new(file).map_err(|error| format!("CBZ inválido: {error}"))
}

fn read_zip_entry(path: &Path, name: &str) -> Result<Vec<u8>, String> {
    let mut archive = open_zip(path)?;
    let entry = archive
        .by_name(name)
        .map_err(|error| format!("no se pudo leer «{name}»: {error}"))?;
    read_limited(entry, MAX_PAGE_BYTES, name)
}

/// Dimensiones de una entrada: la cabecera, o la página entera si no alcanza.
fn zip_dimensions(archive: &mut ZipArchive<File>, index: usize) -> Result<(u32, u32), String> {
    let invalid = || "cabecera de imagen inválida o formato no soportado".to_owned();
    for limit in [DIMENSION_PREFIX_BYTES, MAX_PAGE_BYTES] {
        let entry = archive
            .by_index(index)
            .map_err(|error| format!("no se pudo leer la entrada: {error}"))?;
        if entry.encrypted() {
            return Err("la entrada del CBZ está cifrada y no se puede leer".to_owned());
        }
        if entry.size() > MAX_PAGE_BYTES {
            return Err(format!(
                "la página supera el límite de {} MiB",
                MAX_PAGE_BYTES / (1024 * 1024)
            ));
        }
        let mut bytes = Vec::new();
        entry
            .take(limit)
            .read_to_end(&mut bytes)
            .map_err(|error| format!("no se pudo descomprimir la página: {error}"))?;
        if let Some(dimensions) = dimensions_from_bytes(&bytes) {
            return Ok(dimensions);
        }
        if (bytes.len() as u64) < limit {
            break;
        }
    }
    Err(invalid())
}

pub(crate) fn dimensions_from_bytes(bytes: &[u8]) -> Option<(u32, u32)> {
    let reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let (width, height) = reader.into_dimensions().ok()?;
    (width > 0 && height > 0).then_some((width, height))
}

/// Decodifica bytes de imagen (jpg, png o webp) a RGBA8.
pub fn decode_rgba(bytes: &[u8]) -> Result<RgbaImage, String> {
    image::load_from_memory(bytes)
        .map(|image| image.to_rgba8())
        .map_err(|error| format!("imagen inválida o formato no soportado: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::models::ItemType;
    use crate::core::storage::path_to_storage;
    use chrono::Utc;
    use image::Rgba;
    use std::io::Write;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(test_name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "koma-source-{test_name}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn png_bytes(width: u32, height: u32) -> Vec<u8> {
        let image = RgbaImage::from_pixel(width, height, Rgba([120, 130, 140, 255]));
        let mut cursor = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image)
            .write_to(&mut cursor, image::ImageFormat::Png)
            .unwrap();
        cursor.into_inner()
    }

    fn item_for(path: &Path) -> LibraryItem {
        LibraryItem {
            id: "test".into(),
            title: "Test".into(),
            path: path_to_storage(path),
            item_type: ItemType::Manhwa,
            last_chapter: None,
            last_page: 0,
            total_pages: 1,
            updated_at: Utc::now(),
            opened_at: None,
            author: None,
            chapter_permille: 0,
            stamp: None,
        }
    }

    fn write_cbz(path: &Path, entries: &[(&str, &[u8])]) {
        let file = File::create(path).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        // Deflate es la compresión más común en CBZ reales.
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (name, bytes) in entries {
            writer.start_file(*name, options).unwrap();
            writer.write_all(bytes).unwrap();
        }
        writer.finish().unwrap();
    }

    #[test]
    fn folder_pages_are_naturally_sorted_and_decoded() {
        let dir = temp_dir("folder");
        let png = png_bytes(3, 2);
        for name in ["10.png", "2.png", "1.png"] {
            fs::write(dir.join(name), &png).unwrap();
        }
        fs::write(dir.join("notas.txt"), b"x").unwrap();

        let source = PageSource::open(&item_for(&dir)).unwrap();
        assert_eq!(source.len(), 3);
        assert_eq!(source.dimensions(0).unwrap(), (3, 2));
        assert_eq!(source.cover_rgba().unwrap().dimensions(), (3, 2));

        match &source {
            PageSource::Folder { pages } => {
                let names: Vec<String> = pages
                    .iter()
                    .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
                    .collect();
                assert_eq!(names, ["1.png", "2.png", "10.png"]);
            }
            _ => panic!("se esperaba una fuente de carpeta"),
        }

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn cbz_pages_use_natural_order_and_dimensions() {
        let dir = temp_dir("cbz");
        let path = dir.join("capitulo 1.cbz");
        let png_3x2 = png_bytes(3, 2);
        let png_4x5 = png_bytes(4, 5);
        write_cbz(
            &path,
            &[
                ("10.png", &png_3x2),
                ("2.png", &png_4x5),
                ("1.png", &png_3x2),
                ("__MACOSX/9.png", &png_3x2),
                ("leeme.txt", b"no es imagen"),
            ],
        );

        let source = PageSource::open(&item_for(&path)).unwrap();
        assert_eq!(source.len(), 3);
        match &source {
            PageSource::Cbz { pages, .. } => {
                let names: Vec<&str> = pages.iter().map(|page| page.name.as_str()).collect();
                assert_eq!(names, ["1.png", "2.png", "10.png"]);
            }
            _ => panic!("se esperaba una fuente CBZ"),
        }
        assert_eq!(source.dimensions(0).unwrap(), (3, 2));
        assert_eq!(source.dimensions(1).unwrap(), (4, 5));
        assert_eq!(source.read_bytes(2).unwrap(), png_3x2);

        fs::remove_dir_all(&dir).unwrap();
    }
}
