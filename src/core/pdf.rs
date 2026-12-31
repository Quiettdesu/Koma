//! Libros en PDF, dibujados con hayro.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, OnceLock};
use std::thread;

use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::hayro_syntax::object::{
    Array, Dict, Name, ObjRef, ObjectIdentifier, String as PdfString,
};
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};
use image::RgbaImage;

/// Ancho máximo en píxeles de una página dibujada para leer.
pub const PAGE_WIDTH: u32 = 2000;
/// Tope de alto, para páginas muy alargadas.
const MAX_HEIGHT: f32 = 8000.0;
/// El archivo entero se carga en memoria.
const MAX_FILE_BYTES: u64 = 1024 * 1024 * 1024;
/// Cada cuántas páginas se tira la caché de dibujo, para que no crezca sin fin.
const RENDERS_PER_CACHE: usize = 50;
/// Topes del índice, contra PDF mal formados.
const MAX_OUTLINE_ENTRIES: usize = 2000;
const MAX_DEPTH: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutlineEntry {
    pub depth: usize,
    pub title: std::string::String,
    /// Índice de página, desde 0.
    pub page: usize,
}

/// Un PDF que se lee del disco la primera vez que hace falta.
pub struct PdfDoc {
    pub path: PathBuf,
    pdf: OnceLock<Result<Arc<Pdf>, std::string::String>>,
    /// Hilo que dibuja, con su caché; termina al soltar el documento.
    renderer: OnceLock<Sender<RenderJob>>,
}

struct RenderJob {
    page: usize,
    target_width: u32,
    reply: Sender<Result<RgbaImage, std::string::String>>,
}

impl fmt::Debug for PdfDoc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("PdfDoc").field(&self.path).finish()
    }
}

impl PdfDoc {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            pdf: OnceLock::new(),
            renderer: OnceLock::new(),
        }
    }

    fn pdf(&self) -> Result<&Arc<Pdf>, std::string::String> {
        self.pdf
            .get_or_init(|| {
                let size = fs::metadata(&self.path)
                    .map_err(|error| format!("no se pudo abrir: {error}"))?
                    .len();
                if size > MAX_FILE_BYTES {
                    return Err("el PDF supera el límite de 1 GiB".to_owned());
                }
                let bytes =
                    fs::read(&self.path).map_err(|error| format!("no se pudo leer: {error}"))?;
                let pdf = guard(|| Pdf::new(bytes))?
                    .map_err(|_| "PDF dañado o protegido con contraseña".to_owned())?;
                if pdf.pages().is_empty() {
                    return Err("el PDF no tiene páginas".to_owned());
                }
                Ok(Arc::new(pdf))
            })
            .as_ref()
            .map_err(Clone::clone)
    }

    pub fn page_count(&self) -> Result<usize, std::string::String> {
        Ok(self.pdf()?.pages().len())
    }

    /// Tamaño con el que se dibuja la página a `PAGE_WIDTH`.
    pub fn dimensions(&self, page: usize) -> Result<(u32, u32), std::string::String> {
        let (width, height) = self.page_size(page)?;
        let scale = scale_for(width, height, PAGE_WIDTH);
        Ok((
            ((width * scale) as u32).max(1),
            ((height * scale) as u32).max(1),
        ))
    }

    fn page_size(&self, page: usize) -> Result<(f32, f32), std::string::String> {
        let pages = self.pdf()?.pages();
        let page = pages.get(page).ok_or("página fuera de rango")?;
        let (width, height) = page.render_dimensions();
        if width >= 1.0 && height >= 1.0 {
            Ok((width, height))
        } else {
            Err("página sin tamaño".to_owned())
        }
    }

    /// Dibuja la página en el hilo del documento; espera el resultado.
    pub fn render(&self, page: usize, target_width: u32) -> Result<RgbaImage, std::string::String> {
        let pdf = Arc::clone(self.pdf()?);
        let renderer = self.renderer.get_or_init(|| {
            let (tx, rx) = mpsc::channel();
            let _ = thread::Builder::new()
                .name("koma-pdf".into())
                .spawn(move || render_jobs(&pdf, &rx));
            tx
        });
        let stopped = || "no se pudo dibujar la página".to_owned();
        let (reply, result) = mpsc::channel();
        renderer
            .send(RenderJob {
                page,
                target_width,
                reply,
            })
            .map_err(|_| stopped())?;
        result.recv().map_err(|_| stopped())?
    }

    /// Índice del libro; vacío si no trae o no se entiende.
    pub fn outline(&self) -> Vec<OutlineEntry> {
        let Ok(pdf) = self.pdf() else {
            return Vec::new();
        };
        guard(|| read_outline(pdf)).unwrap_or_default()
    }
}

/// `RenderCache` no se puede mandar entre hilos: vive y muere en este.
fn render_jobs(pdf: &Pdf, jobs: &Receiver<RenderJob>) {
    loop {
        let cache = RenderCache::new();
        for _ in 0..RENDERS_PER_CACHE {
            let Ok(job) = jobs.recv() else {
                return;
            };
            let result = render_page(pdf, &cache, job.page, job.target_width);
            let failed = result.is_err();
            let _ = job.reply.send(result);
            if failed {
                break; // Tras un fallo la caché puede haber quedado a medias.
            }
        }
    }
}

fn render_page<'a>(
    pdf: &'a Pdf,
    cache: &RenderCache<'a>,
    page: usize,
    target_width: u32,
) -> Result<RgbaImage, std::string::String> {
    let page = pdf.pages().get(page).ok_or("página fuera de rango")?;
    let (width, height) = page.render_dimensions();
    if width < 1.0 || height < 1.0 {
        return Err("página sin tamaño".to_owned());
    }
    let scale = scale_for(width, height, target_width);
    guard(|| {
        let pixmap = render(
            page,
            cache,
            &InterpreterSettings::default(),
            &RenderSettings::default(),
            &PixmapSettings {
                x_scale: scale,
                y_scale: scale,
                bg_color: WHITE,
            },
        );
        // Fondo opaco: el alfa premultiplicado coincide con el normal.
        RgbaImage::from_raw(
            u32::from(pixmap.width()),
            u32::from(pixmap.height()),
            pixmap.data_as_u8_slice().to_vec(),
        )
    })?
    .ok_or_else(|| "no se pudo dibujar la página".to_owned())
}

/// Un PDF malformado no debe tirar el hilo que lo está leyendo.
fn guard<T>(work: impl FnOnce() -> T) -> Result<T, std::string::String> {
    catch_unwind(AssertUnwindSafe(work)).map_err(|_| "no se pudo interpretar el PDF".to_owned())
}

fn scale_for(width: f32, height: f32, target_width: u32) -> f32 {
    (target_width as f32 / width).min(MAX_HEIGHT / height)
}

fn read_outline(pdf: &Pdf) -> Vec<OutlineEntry> {
    let mut entries = Vec::new();
    let Some(catalog) = pdf.xref().get::<Dict<'_>>(pdf.xref().root_id()) else {
        return entries;
    };
    let pages: HashMap<ObjectIdentifier, usize> = pdf
        .pages()
        .iter()
        .enumerate()
        .filter_map(|(index, page)| Some((page.raw().obj_id()?, index)))
        .collect();
    let first = catalog
        .get::<Dict<'_>>("Outlines")
        .and_then(|outlines| outlines.get::<Dict<'_>>("First"));
    walk(
        &catalog,
        &pages,
        first,
        0,
        &mut HashSet::new(),
        &mut entries,
    );
    entries
}

fn walk(
    catalog: &Dict<'_>,
    pages: &HashMap<ObjectIdentifier, usize>,
    mut node: Option<Dict<'_>>,
    depth: usize,
    seen: &mut HashSet<ObjectIdentifier>,
    entries: &mut Vec<OutlineEntry>,
) {
    while let Some(item) = node {
        // Un «Next» que vuelve atrás haría un ciclo.
        if entries.len() >= MAX_OUTLINE_ENTRIES || item.obj_id().is_some_and(|id| !seen.insert(id))
        {
            return;
        }
        let title = item
            .get::<PdfString<'_>>("Title")
            .map(|title| decode_text(title.as_bytes()));
        if let (Some(title), Some(page)) = (title, target_page(catalog, pages, &item)) {
            entries.push(OutlineEntry { depth, title, page });
        }
        if depth + 1 < MAX_DEPTH {
            let child = item.get::<Dict<'_>>("First");
            walk(catalog, pages, child, depth + 1, seen, entries);
        }
        node = item.get::<Dict<'_>>("Next");
    }
}

/// Página a la que apunta una entrada: `/Dest` directo o una acción `GoTo`.
fn target_page(
    catalog: &Dict<'_>,
    pages: &HashMap<ObjectIdentifier, usize>,
    item: &Dict<'_>,
) -> Option<usize> {
    let action = item.get::<Dict<'_>>("A");
    let (holder, key) = match &action {
        _ if item.keys().any(|key| key.as_ref() == b"Dest") => (item, "Dest"),
        Some(action) => (action, "D"),
        None => return None,
    };
    let array = holder.get::<Array<'_>>(key).or_else(|| {
        let name = holder
            .get::<PdfString<'_>>(key)
            .map(|name| name.as_bytes().to_vec())
            .or_else(|| {
                holder
                    .get::<Name<'_>>(key)
                    .map(|name| name.as_ref().to_vec())
            })?;
        named_destination(catalog, &name)
    })?;
    let page: ObjRef = array.raw_iter().next()?.as_obj_ref()?;
    pages.get(&page.into()).copied()
}

/// Destinos con nombre: `/Dests` (PDF antiguos) o el árbol `/Names/Dests`.
fn named_destination<'a>(catalog: &Dict<'a>, name: &[u8]) -> Option<Array<'a>> {
    let unwrap = |dict: &Dict<'a>, key: &[u8]| {
        dict.get::<Array<'a>>(key)
            .or_else(|| dict.get::<Dict<'a>>(key)?.get::<Array<'a>>("D"))
    };
    if let Some(found) = catalog
        .get::<Dict<'a>>("Dests")
        .and_then(|dests| unwrap(&dests, name))
    {
        return Some(found);
    }
    let tree = catalog.get::<Dict<'a>>("Names")?.get::<Dict<'a>>("Dests")?;
    search_tree(tree, name, 0)
}

fn search_tree<'a>(node: Dict<'a>, name: &[u8], depth: usize) -> Option<Array<'a>> {
    if let Some(names) = node.get::<Array<'a>>("Names") {
        // Lista plana de pares nombre, destino.
        let mut values = names.iter::<hayro::hayro_syntax::object::Object<'a>>();
        while let (Some(key), Some(value)) = (values.next(), values.next()) {
            if key.into_string().is_some_and(|key| key.as_bytes() == name) {
                return match value.clone().into_array() {
                    Some(array) => Some(array),
                    None => value.into_dict()?.get::<Array<'a>>("D"),
                };
            }
        }
    }
    if depth >= MAX_DEPTH {
        return None;
    }
    node.get::<Array<'a>>("Kids")?
        .iter::<Dict<'a>>()
        .find_map(|kid| search_tree(kid, name, depth + 1))
}

/// Texto de un PDF: UTF-16BE o UTF-8 con marca; si no, se lee como Latin-1.
fn decode_text(bytes: &[u8]) -> std::string::String {
    let text = if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        let units: Vec<u16> = rest
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_be_bytes(*pair))
            .collect();
        std::string::String::from_utf16_lossy(&units)
    } else if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        std::string::String::from_utf8_lossy(rest).into_owned()
    } else {
        bytes.iter().map(|&byte| char::from(byte)).collect()
    };
    text.trim_matches(char::from(0)).trim().to_owned()
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// PDF mínimo con `pages` páginas de 200×400 y un índice de dos entradas
    /// (una con destino directo y otra con nombre) que apuntan a las dos primeras.
    pub fn sample_pdf(pages: usize) -> Vec<u8> {
        let kids: std::string::String = (0..pages).map(|i| format!("{} 0 R ", 6 + i)).collect();
        let mut objects = vec![
            "<</Type/Catalog/Pages 2 0 R/Outlines 3 0 R/Dests <</dos [7 0 R /Fit]>>>>".to_owned(),
            format!("<</Type/Pages/Count {pages}/Kids[{kids}]>>"),
            "<</Type/Outlines/First 4 0 R>>".to_owned(),
            "<</Title(Uno)/Dest[6 0 R /Fit]/Next 5 0 R>>".to_owned(),
            "<</Title<FEFF0044006F0073>/A<</S/GoTo/D(dos)>>/Next 4 0 R>>".to_owned(),
        ];
        for _ in 0..pages {
            objects.push("<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 400]>>".to_owned());
        }
        let mut pdf = b"%PDF-1.7\n".to_vec();
        let mut offsets = Vec::new();
        for (index, body) in objects.iter().enumerate() {
            offsets.push(pdf.len());
            pdf.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", index + 1).as_bytes());
        }
        let xref = pdf.len();
        let count = objects.len() + 1;
        pdf.extend_from_slice(format!("xref\n0 {count}\n0000000000 65535 f \n").as_bytes());
        for offset in offsets {
            pdf.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
        }
        pdf.extend_from_slice(
            format!("trailer\n<</Size {count}/Root 1 0 R>>\nstartxref\n{xref}\n%%EOF\n").as_bytes(),
        );
        pdf
    }

    fn write(name: &str, bytes: &[u8]) -> PdfDoc {
        let path = std::env::temp_dir().join(format!("koma-{name}-{}.pdf", std::process::id()));
        fs::write(&path, bytes).unwrap();
        PdfDoc::new(path)
    }

    #[test]
    fn reads_pages_size_pixels_and_outline() {
        let doc = write("ok", &sample_pdf(3));
        assert_eq!(doc.page_count(), Ok(3));
        assert_eq!(doc.dimensions(0), Ok((2000, 4000)));
        let image = doc.render(2, 100).unwrap();
        assert_eq!(image.dimensions(), (100, 200));
        assert_eq!(image.get_pixel(50, 100).0, [255, 255, 255, 255]);
        let outline: Vec<_> = doc
            .outline()
            .into_iter()
            .map(|entry| (entry.title, entry.page))
            .collect();
        assert_eq!(outline, [("Uno".to_owned(), 0), ("Dos".to_owned(), 1)]);
        let _ = fs::remove_file(&doc.path);
    }

    #[test]
    fn broken_files_are_errors_not_crashes() {
        let doc = write("bad", b"esto no es un pdf");
        assert!(doc.page_count().is_err());
        assert!(doc.render(0, 100).is_err());
        assert!(doc.outline().is_empty());
        let _ = fs::remove_file(&doc.path);
    }
}
