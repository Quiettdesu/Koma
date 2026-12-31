//! Libros EPUB 2 y 3: metadatos, índice y capítulos como bloques de texto.
//!
//! No interpreta CSS ni scripts: cada XHTML se reduce a párrafos, títulos,
//! listas, citas e imágenes que la vista dibuja con egui.

use std::collections::HashMap;
use std::fs::{self, File};
use std::path::{Path, PathBuf};

use image::RgbaImage;
use quick_xml::events::{BytesStart, Event};
use zip::ZipArchive;

use crate::core::xml;
use crate::reader::source::{MAX_PAGE_BYTES, decode_rgba, dimensions_from_bytes, read_limited};

/// Tope de un documento de texto ya descomprimido.
const MAX_TEXT_BYTES: u64 = 16 * 1024 * 1024;

type Archive = ZipArchive<File>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TocEntry {
    pub depth: usize,
    pub title: String,
    /// Índice en el orden de lectura.
    pub chapter: usize,
    pub anchor: Option<String>,
}

/// Un EPUB abierto. Solo guarda la estructura: el contenido se lee por capítulo.
#[derive(Debug, Clone, Default)]
pub struct EpubDoc {
    pub path: PathBuf,
    pub title: Option<String>,
    pub author: Option<String>,
    cover: Option<String>,
    /// Documentos en orden de lectura (rutas dentro del ZIP).
    pub chapters: Vec<String>,
    pub toc: Vec<TocEntry>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TextKind {
    #[default]
    Paragraph,
    /// Nivel 1–6.
    Heading(u8),
    Quote,
    Preformatted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    Text {
        kind: TextKind,
        /// Nivel de lista o cita.
        indent: u8,
        /// Viñeta o número del ítem de lista.
        marker: Option<String>,
        spans: Vec<Span>,
    },
    Image {
        /// Ruta dentro del ZIP.
        entry: String,
        alt: String,
        /// (0, 0) si la imagen falta o su formato no se soporta.
        size: (u32, u32),
    },
    Rule,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Chapter {
    pub blocks: Vec<Block>,
    /// `id` del documento → bloque donde aparece.
    pub anchors: HashMap<String, usize>,
}

impl EpubDoc {
    pub fn open(path: &Path) -> Result<Self, String> {
        let mut archive = open_archive(path)?;
        if let Ok(bytes) = read_entry(&mut archive, "META-INF/encryption.xml", MAX_TEXT_BYTES)
            && has_drm(&xml::decode(&bytes))
        {
            return Err("el libro está protegido con DRM y no se puede abrir".to_owned());
        }
        let container = read_text(&mut archive, "META-INF/container.xml")?;
        let opf_path = first_attr(&container, "rootfile", "full-path")
            .ok_or("el EPUB no indica dónde está su contenido")?;
        let opf = parse_opf(&read_text(&mut archive, &opf_path)?, &opf_path);
        if opf.spine.is_empty() {
            return Err("el EPUB no tiene capítulos".to_owned());
        }

        let mut toc = Vec::new();
        for (toc_path, is_nav) in [(&opf.nav, true), (&opf.ncx, false)] {
            let Some(toc_path) = toc_path else { continue };
            if let Ok(text) = read_text(&mut archive, toc_path) {
                toc = parse_toc(&text, toc_path, is_nav, &opf.spine);
            }
            if !toc.is_empty() {
                break;
            }
        }

        Ok(Self {
            path: path.to_owned(),
            title: opf.title,
            author: (!opf.authors.is_empty()).then(|| opf.authors.join(", ")),
            cover: opf.cover,
            chapters: opf.spine,
            toc,
        })
    }

    /// Lee y convierte un capítulo, con las medidas de sus imágenes.
    pub fn chapter(&self, index: usize) -> Result<Chapter, String> {
        let entry = self
            .chapters
            .get(index)
            .ok_or_else(|| format!("capítulo {index} fuera de rango"))?;
        let mut archive = open_archive(&self.path)?;
        let mut chapter = parse_xhtml(&read_text(&mut archive, entry)?, entry);
        for block in &mut chapter.blocks {
            if let Block::Image { entry, size, .. } = block
                && let Ok(bytes) = read_entry(&mut archive, entry, MAX_PAGE_BYTES)
            {
                *size = dimensions_from_bytes(&bytes).unwrap_or_default();
            }
        }
        Ok(chapter)
    }

    pub fn image(&self, entry: &str) -> Result<RgbaImage, String> {
        let mut archive = open_archive(&self.path)?;
        decode_rgba(&read_entry(&mut archive, entry, MAX_PAGE_BYTES)?)
    }

    pub fn cover_rgba(&self) -> Result<RgbaImage, String> {
        let inside = self
            .cover
            .as_deref()
            .ok_or_else(|| "el EPUB no trae portada".to_owned())
            .and_then(|cover| self.image(cover));
        inside.or_else(|error| {
            let bytes = fs::read(cover_beside(&self.path)).map_err(|_| error)?;
            decode_rgba(&bytes)
        })
    }
}

/// Portada del catálogo para un libro que no la trae adentro. El nombre oculto
/// y sin extensión de imagen evita que el escaneo la tome por una página.
pub fn cover_beside(path: &Path) -> PathBuf {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    path.with_file_name(format!(".{name}.cover"))
}

fn open_archive(path: &Path) -> Result<Archive, String> {
    let file = File::open(path)
        .map_err(|error| format!("no se pudo abrir {}: {error}", path.display()))?;
    ZipArchive::new(file).map_err(|error| format!("EPUB inválido: {error}"))
}

fn read_entry(archive: &mut Archive, name: &str, limit: u64) -> Result<Vec<u8>, String> {
    // Algunos libros escriben los enlaces con otras mayúsculas que el ZIP.
    let index = archive
        .index_for_name(name)
        .or_else(|| {
            archive
                .file_names()
                .position(|other| other.is_ok_and(|other| other.eq_ignore_ascii_case(name)))
        })
        .ok_or_else(|| format!("falta «{name}» en el EPUB"))?;
    let entry = archive
        .by_index(index)
        .map_err(|error| format!("no se pudo leer «{name}»: {error}"))?;
    if entry.encrypted() {
        return Err(format!("«{name}» está cifrado"));
    }
    if entry.size() > limit {
        return Err(format!("«{name}» supera el tamaño permitido"));
    }
    read_limited(entry, limit, name)
}

fn read_text(archive: &mut Archive, name: &str) -> Result<String, String> {
    read_entry(archive, name, MAX_TEXT_BYTES).map(|bytes| xml::decode(&bytes))
}

/// `encryption.xml` también se usa para ofuscar tipografías, que no es DRM.
fn has_drm(text: &str) -> bool {
    const FONT_ONLY: [&str; 2] = [
        "http://www.idpf.org/2008/embedding",
        "http://ns.adobe.com/pdf/enc#RC",
    ];
    let mut reader = xml::reader(text);
    loop {
        match reader.read_event() {
            Ok(Event::Start(tag)) if name_of(&tag) == "encryptionmethod" => {
                let algorithm = xml::attr(&tag, "algorithm").unwrap_or_default();
                if !FONT_ONLY.contains(&algorithm.as_str()) {
                    return true;
                }
            }
            Ok(Event::Eof) | Err(_) => return false,
            Ok(_) => {}
        }
    }
}

fn name_of(tag: &BytesStart) -> String {
    xml::local_name(tag.name().as_ref())
}

fn first_attr(text: &str, element: &str, attribute: &str) -> Option<String> {
    let mut reader = xml::reader(text);
    loop {
        match reader.read_event() {
            Ok(Event::Start(tag)) if name_of(&tag) == element => {
                return xml::attr(&tag, attribute);
            }
            Ok(Event::Eof) | Err(_) => return None,
            Ok(_) => {}
        }
    }
}

#[derive(Default)]
struct Opf {
    title: Option<String>,
    authors: Vec<String>,
    cover: Option<String>,
    spine: Vec<String>,
    nav: Option<String>,
    ncx: Option<String>,
}

struct ManifestItem {
    id: String,
    path: String,
    media_type: String,
    properties: String,
}

fn parse_opf(text: &str, opf_path: &str) -> Opf {
    let mut opf = Opf::default();
    let mut manifest: Vec<ManifestItem> = Vec::new();
    let mut spine_ids = Vec::new();
    let mut cover_id = None;
    let mut buffer = String::new();
    let mut reader = xml::reader(text);
    loop {
        match reader.read_event() {
            Ok(Event::Start(tag)) => {
                buffer.clear();
                match name_of(&tag).as_str() {
                    "item" => {
                        let href = xml::attr(&tag, "href").unwrap_or_default();
                        if let Some((path, _)) = resolve(opf_path, &href) {
                            manifest.push(ManifestItem {
                                id: xml::attr(&tag, "id").unwrap_or_default(),
                                path,
                                media_type: xml::attr(&tag, "media-type").unwrap_or_default(),
                                properties: xml::attr(&tag, "properties").unwrap_or_default(),
                            });
                        }
                    }
                    "itemref" => spine_ids.extend(xml::attr(&tag, "idref")),
                    "meta" if xml::attr(&tag, "name").as_deref() == Some("cover") => {
                        cover_id = xml::attr(&tag, "content");
                    }
                    _ => {}
                }
            }
            Ok(Event::Text(text)) => buffer.push_str(&text.decode().unwrap_or_default()),
            Ok(Event::CData(text)) => buffer.push_str(&text.decode().unwrap_or_default()),
            Ok(Event::GeneralRef(reference)) => buffer.push_str(&xml::entity(&reference)),
            Ok(Event::End(tag)) => {
                let value = squeeze(&buffer);
                buffer.clear();
                if value.is_empty() {
                    continue;
                }
                match xml::local_name(tag.name().as_ref()).as_str() {
                    "title" if opf.title.is_none() => opf.title = Some(value),
                    "creator" if !opf.authors.contains(&value) => opf.authors.push(value),
                    _ => {}
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            Ok(_) => {}
        }
    }

    let is_image = |item: &&ManifestItem| item.media_type.starts_with("image/");
    let has_property =
        |item: &ManifestItem, name: &str| item.properties.split_whitespace().any(|p| p == name);
    let find = |id: &str| manifest.iter().find(|item| item.id == id);
    opf.cover = manifest
        .iter()
        .find(|item| has_property(item, "cover-image"))
        .or_else(|| cover_id.as_deref().and_then(find).filter(is_image))
        .or_else(|| {
            manifest.iter().filter(is_image).find(|item| {
                item.id.to_lowercase().contains("cover")
                    || item.path.to_lowercase().contains("cover")
            })
        })
        .map(|item| item.path.clone());
    opf.spine = spine_ids
        .iter()
        .filter_map(|id| find(id))
        .filter(|item| item.media_type.contains("html"))
        .map(|item| item.path.clone())
        .collect();
    opf.nav = manifest
        .iter()
        .find(|item| has_property(item, "nav"))
        .map(|item| item.path.clone());
    opf.ncx = manifest
        .iter()
        .find(|item| item.media_type == "application/x-dtbncx+xml")
        .map(|item| item.path.clone());
    opf
}

/// Índice de un `nav` de EPUB 3 o un NCX de EPUB 2. Las entradas que apuntan
/// fuera del orden de lectura se descartan.
fn parse_toc(text: &str, toc_path: &str, is_nav: bool, spine: &[String]) -> Vec<TocEntry> {
    let (list, link, target) = if is_nav {
        ("ol", "a", "href")
    } else {
        ("navpoint", "content", "src")
    };
    let mut entries = Vec::new();
    let mut active = !is_nav;
    let mut depth = 0usize;
    let mut href = None;
    let mut label = String::new();
    let mut push = |depth: usize, label: &str, href: &str| {
        let title = squeeze(label);
        if let Some((path, anchor)) = resolve(toc_path, href)
            && let Some(chapter) = spine.iter().position(|entry| *entry == path)
            && !title.is_empty()
        {
            entries.push(TocEntry {
                depth: depth.saturating_sub(1),
                title,
                chapter,
                anchor,
            });
        }
    };
    let mut reader = xml::reader(text);
    loop {
        match reader.read_event() {
            Ok(Event::Start(tag)) => {
                let name = name_of(&tag);
                if is_nav && name == "nav" {
                    active = xml::attr(&tag, "type").is_none_or(|kind| kind == "toc");
                } else if !active {
                    continue;
                } else if name == list {
                    depth += 1;
                } else if name == link {
                    let value = xml::attr(&tag, target).unwrap_or_default();
                    if is_nav {
                        label.clear();
                        href = Some(value);
                    } else {
                        push(depth, &label, &value);
                    }
                } else if name == "text" {
                    label.clear();
                }
            }
            Ok(Event::Text(text)) => label.push_str(&text.decode().unwrap_or_default()),
            Ok(Event::GeneralRef(reference)) => label.push_str(&xml::entity(&reference)),
            Ok(Event::End(tag)) => {
                let name = xml::local_name(tag.name().as_ref());
                if !active {
                    continue;
                }
                if name == list {
                    depth = depth.saturating_sub(1);
                } else if name == link
                    && let Some(href) = href.take()
                {
                    push(depth, &label, &href);
                } else if is_nav && name == "nav" {
                    active = false;
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            Ok(_) => {}
        }
    }
    entries
}

/// Une espacios y saltos de línea.
fn squeeze(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Resuelve un enlace interno contra el archivo que lo contiene. `None` si
/// apunta fuera del libro.
fn resolve(base: &str, href: &str) -> Option<(String, Option<String>)> {
    let (path, anchor) = match href.split_once('#') {
        Some((path, anchor)) => (path, Some(percent_decode(anchor))),
        None => (href, None),
    };
    if path
        .split('/')
        .next()
        .is_some_and(|first| first.contains(':'))
    {
        return None;
    }
    if path.is_empty() {
        return anchor.map(|anchor| (base.to_owned(), Some(anchor)));
    }
    let path = percent_decode(path);
    let mut parts: Vec<&str> = if path.starts_with('/') {
        Vec::new()
    } else {
        base.split('/').collect()
    };
    parts.pop();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    Some((parts.join("/"), anchor.filter(|anchor| !anchor.is_empty())))
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let hex = (bytes[index] == b'%')
            .then(|| text.get(index + 1..index + 3))
            .flatten()
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        out.push(hex.unwrap_or(bytes[index]));
        index += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[derive(Clone, Copy, Default)]
struct Style {
    bold: bool,
    italic: bool,
    skip: bool,
    kind: TextKind,
    indent: u8,
}

/// Construye bloques a medida que se recorre el XHTML.
#[derive(Default)]
struct Builder {
    chapter: Chapter,
    style: Style,
    /// Etiquetas abiertas con el estilo a restaurar al cerrarlas.
    open: Vec<(String, Style)>,
    spans: Vec<Span>,
    marker: Option<String>,
    /// Contador de cada lista abierta; `None` si no es numerada.
    lists: Vec<Option<u32>>,
}

impl Builder {
    fn text(&mut self, text: &str) {
        if self.style.skip {
            return;
        }
        let mut out = String::new();
        if self.style.kind == TextKind::Preformatted {
            out.push_str(&text.replace("\r\n", "\n"));
        } else {
            let mut spaced = self
                .spans
                .last()
                .is_none_or(|span| span.text.ends_with([' ', '\n']));
            for ch in text.chars() {
                // El espacio duro no se colapsa.
                if matches!(ch, ' ' | '\n' | '\r' | '\t') {
                    if !spaced {
                        out.push(' ');
                    }
                    spaced = true;
                } else {
                    out.push(ch);
                    spaced = false;
                }
            }
        }
        self.push(&out);
    }

    fn push(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        let Style { bold, italic, .. } = self.style;
        match self.spans.last_mut() {
            Some(span) if span.bold == bold && span.italic == italic => span.text.push_str(text),
            _ => self.spans.push(Span {
                text: text.to_owned(),
                bold,
                italic,
            }),
        }
    }

    fn line_break(&mut self) {
        if let Some(span) = self.spans.last_mut() {
            let kept = span.text.trim_end_matches(' ').len();
            span.text.truncate(kept);
            span.text.push('\n');
        }
    }

    /// Cierra el párrafo en curso.
    fn flush(&mut self) {
        let mut spans = std::mem::take(&mut self.spans);
        while let Some(last) = spans.last_mut() {
            let kept = last.text.trim_end().len();
            last.text.truncate(kept);
            if kept > 0 {
                break;
            }
            spans.pop();
        }
        if spans.iter().all(|span| span.text.trim().is_empty()) {
            return;
        }
        self.chapter.blocks.push(Block::Text {
            kind: self.style.kind,
            indent: self.style.indent,
            marker: self.marker.take(),
            spans,
        });
    }

    fn start(&mut self, tag: &BytesStart, base: &str) {
        let name = name_of(tag);
        if is_block(&name) {
            self.flush();
        }
        for attribute in ["id", "name"] {
            if let Some(id) = xml::attr(tag, attribute) {
                let block = self.chapter.blocks.len();
                self.chapter.anchors.entry(id).or_insert(block);
            }
        }
        match name.as_str() {
            "br" => return self.line_break(),
            "hr" => {
                if !self.style.skip {
                    self.chapter.blocks.push(Block::Rule);
                }
                return;
            }
            // `image` es la portada envuelta en SVG de muchos libros.
            "img" | "image" => {
                let href = xml::attr(tag, "src").or_else(|| xml::attr(tag, "href"));
                if let Some((entry, _)) = href.and_then(|href| resolve(base, &href)) {
                    // shortcut: toda imagen corta el párrafo; las fórmulas en línea
                    // necesitarían un layout que mezcle texto e imágenes.
                    self.flush();
                    self.chapter.blocks.push(Block::Image {
                        entry,
                        alt: squeeze(&xml::attr(tag, "alt").unwrap_or_default()),
                        size: (0, 0),
                    });
                }
                return;
            }
            name if is_void(name) => return,
            _ => {}
        }

        self.open.push((name.clone(), self.style));
        let style = &mut self.style;
        if tag
            .html_attributes()
            .with_checks(false)
            .flatten()
            .any(|attribute| attribute.key.as_ref() == b"hidden")
        {
            style.skip = true;
        }
        match name.as_str() {
            "head" | "script" | "style" | "rt" | "rp" | "template" => style.skip = true,
            "b" | "strong" | "th" | "dt" => style.bold = true,
            "i" | "em" | "cite" | "dfn" | "var" => style.italic = true,
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                style.kind = TextKind::Heading(name.as_bytes()[1] - b'0');
            }
            "blockquote" => {
                style.kind = TextKind::Quote;
                style.indent = style.indent.saturating_add(1);
            }
            "pre" => style.kind = TextKind::Preformatted,
            "ul" | "ol" => {
                style.indent = style.indent.saturating_add(1);
                self.lists.push((name == "ol").then(|| {
                    xml::attr(tag, "start")
                        .and_then(|start| start.parse().ok())
                        .unwrap_or(1)
                }));
            }
            "li" => {
                self.marker = Some(match self.lists.last_mut() {
                    Some(Some(number)) => {
                        *number = number.saturating_add(1);
                        format!("{}.", *number - 1)
                    }
                    _ => "•".to_owned(),
                });
            }
            _ => {}
        }
    }

    fn end(&mut self, name: &str) {
        if is_void(name) {
            return;
        }
        if is_block(name) {
            self.flush();
        }
        if matches!(name, "td" | "th") {
            self.push("\u{2003}");
        }
        // Un cierre sin apertura se ignora; uno salteado cierra lo de adentro.
        let Some(index) = self.open.iter().rposition(|(open, _)| open == name) else {
            return;
        };
        for (open, _) in &self.open[index..] {
            match open.as_str() {
                "ul" | "ol" => {
                    self.lists.pop();
                }
                "li" => self.marker = None,
                _ => {}
            }
        }
        self.style = self.open[index].1;
        self.open.truncate(index);
    }
}

fn is_void(name: &str) -> bool {
    matches!(
        name,
        "br" | "hr" | "img" | "image" | "meta" | "link" | "input" | "col" | "wbr" | "source"
    )
}

fn is_block(name: &str) -> bool {
    matches!(
        name,
        "p" | "div"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "li"
            | "ul"
            | "ol"
            | "dl"
            | "dt"
            | "dd"
            | "blockquote"
            | "pre"
            | "section"
            | "article"
            | "aside"
            | "header"
            | "footer"
            | "nav"
            | "figure"
            | "figcaption"
            | "table"
            | "caption"
            | "tr"
            | "hr"
            | "body"
    )
}

fn parse_xhtml(text: &str, base: &str) -> Chapter {
    let mut builder = Builder::default();
    let mut reader = xml::reader(text);
    loop {
        match reader.read_event() {
            Ok(Event::Start(tag)) => builder.start(&tag, base),
            Ok(Event::End(tag)) => builder.end(&xml::local_name(tag.name().as_ref())),
            Ok(Event::Text(text)) => builder.text(&text.decode().unwrap_or_default()),
            Ok(Event::CData(text)) => builder.text(&text.decode().unwrap_or_default()),
            Ok(Event::GeneralRef(reference)) => builder.text(&xml::entity(&reference)),
            // Un documento roto a la mitad se lee hasta donde se pudo.
            Ok(Event::Eof) | Err(_) => break,
            Ok(_) => {}
        }
    }
    builder.flush();
    builder.chapter
}

/// EPUB 3 mínimo de dos capítulos, con portada, para los tests.
#[cfg(test)]
pub fn write_sample_epub(path: &Path) {
    use std::io::{Cursor, Write};
    use zip::write::SimpleFileOptions;

    let mut cover = Cursor::new(Vec::new());
    RgbaImage::from_pixel(20, 30, image::Rgba([9, 80, 160, 255]))
        .write_to(&mut cover, image::ImageFormat::Png)
        .unwrap();
    let files: [(&str, &[u8]); 7] = [
        ("mimetype", b"application/epub+zip"),
        (
            "META-INF/container.xml",
            br#"<?xml version="1.0"?><container xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
        ),
        (
            "OEBPS/content.opf",
            r#"<?xml version="1.0" encoding="utf-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
<dc:title>El faro &amp; la niebla</dc:title><dc:creator>Ana Ruiz</dc:creator><dc:creator>Leo Paz</dc:creator><dc:language>es</dc:language>
</metadata><manifest>
<item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
<item id="img" href="img/tapa%201.png" media-type="image/png" properties="cover-image"/>
<item id="c1" href="text/uno.xhtml" media-type="application/xhtml+xml"/>
<item id="c2" href="text/dos.xhtml" media-type="application/xhtml+xml"/>
</manifest><spine><itemref idref="c1"/><itemref idref="c2"/></spine></package>"#.as_bytes(),
        ),
        (
            "OEBPS/nav.xhtml",
            br##"<html xmlns:epub="http://www.idpf.org/2007/ops"><body>
<nav epub:type="landmarks"><ol><li><a href="text/uno.xhtml">Inicio</a></li></ol></nav>
<nav epub:type="toc"><h1>Contenido</h1><ol><li><a href="text/uno.xhtml">Primera <i>parte</i></a>
<ol><li><a href="text/uno.xhtml#costa">La costa</a></li></ol></li><li><a href="text/dos.xhtml">Segunda parte</a></li>
<li><a href="https://example.com/">Web</a></li></ol></nav></body></html>"##,
        ),
        (
            "OEBPS/text/uno.xhtml",
            r#"<?xml version="1.0"?><html><head><title>No se muestra</title><style>p{}</style></head><body>
<h1>Primera parte</h1>
<p>El   faro <em>parpadeaba</em>
sobre&nbsp;el mar &#8212; lento.<br/>Otra línea.</p>
<h2 id="costa">La costa</h2>
<ol><li><p>Uno</p></li><li>Dos <b>fuerte</b></li></ol>
<blockquote><p>Cita</p></blockquote><hr/>
<img src="../img/tapa%201.png" alt="Tapa"/>
</body></html>"#.as_bytes(),
        ),
        (
            "OEBPS/text/dos.xhtml",
            b"<html><body><p>Fin & ya<br>sin cerrar<p>Otro</body></html>",
        ),
        ("OEBPS/img/tapa 1.png", cover.get_ref()),
    ];
    let mut writer = zip::ZipWriter::new(File::create(path).unwrap());
    for (name, bytes) in files {
        writer
            .start_file(name, SimpleFileOptions::default())
            .unwrap();
        writer.write_all(bytes).unwrap();
    }
    writer.finish().unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(name: &str) -> (PathBuf, EpubDoc) {
        let path = std::env::temp_dir().join(format!("koma-epub-{name}-{}", std::process::id()));
        write_sample_epub(&path);
        let doc = EpubDoc::open(&path).unwrap();
        (path, doc)
    }

    fn plain(block: &Block) -> String {
        match block {
            Block::Text { spans, .. } => spans.iter().map(|span| span.text.as_str()).collect(),
            _ => String::new(),
        }
    }

    #[test]
    fn reads_metadata_cover_and_toc() {
        let (path, doc) = sample("meta");
        assert_eq!(doc.title.as_deref(), Some("El faro & la niebla"));
        assert_eq!(doc.author.as_deref(), Some("Ana Ruiz, Leo Paz"));
        assert_eq!(doc.cover_rgba().unwrap().dimensions(), (20, 30));
        assert_eq!(doc.chapters.len(), 2);
        let toc: Vec<_> = doc
            .toc
            .iter()
            .map(|e| (e.depth, e.title.as_str(), e.chapter, e.anchor.as_deref()))
            .collect();
        assert_eq!(
            toc,
            [
                (0, "Primera parte", 0, None),
                (1, "La costa", 0, Some("costa")),
                (0, "Segunda parte", 1, None),
            ]
        );
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn the_catalog_cover_stands_in_when_the_book_has_none() {
        let (path, mut doc) = sample("beside");
        doc.cover = None;
        assert!(doc.cover_rgba().is_err());
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::new(4, 6)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let beside = cover_beside(&path);
        fs::write(&beside, png.get_ref()).unwrap();
        assert_eq!(doc.cover_rgba().unwrap().dimensions(), (4, 6));
        fs::remove_file(beside).unwrap();
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn chapters_become_blocks() {
        let (path, doc) = sample("blocks");
        let chapter = doc.chapter(0).unwrap();
        let texts: Vec<String> = chapter.blocks.iter().map(plain).collect();
        assert_eq!(texts[0], "Primera parte");
        assert_eq!(
            texts[1],
            "El faro parpadeaba sobre\u{a0}el mar — lento.\nOtra línea."
        );
        assert_eq!(chapter.anchors["costa"], 2);
        let Block::Text { marker, spans, .. } = &chapter.blocks[4] else {
            panic!("se esperaba un ítem de lista");
        };
        assert_eq!(marker.as_deref(), Some("2."));
        assert!(!spans[0].bold && spans[1].bold);
        assert!(matches!(
            &chapter.blocks[5],
            Block::Text {
                kind: TextKind::Quote,
                indent: 1,
                marker: None,
                ..
            }
        ));
        assert_eq!(chapter.blocks[6], Block::Rule);
        assert!(
            matches!(&chapter.blocks[7], Block::Image { size: (20, 30), alt, .. } if alt == "Tapa")
        );
        assert_eq!(chapter.blocks.len(), 8);

        // HTML descuidado: `&` suelto y etiquetas sin cerrar.
        let texts: Vec<String> = doc.chapter(1).unwrap().blocks.iter().map(plain).collect();
        assert_eq!(texts, ["Fin & ya\nsin cerrar", "Otro"]);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn ncx_toc_and_drm_detection() {
        let ncx = r#"<ncx><docTitle><text>Libro</text></docTitle><navMap>
<navPoint><navLabel><text>Uno</text></navLabel><content src="a.xhtml"/>
<navPoint><navLabel><text>Uno bis</text></navLabel><content src="a.xhtml#b"/></navPoint></navPoint>
<navPoint><navLabel><text>Dos</text></navLabel><content src="c.xhtml"/></navPoint></navMap></ncx>"#;
        let spine = ["OPS/a.xhtml".to_owned(), "OPS/c.xhtml".to_owned()];
        let toc = parse_toc(ncx, "OPS/toc.ncx", false, &spine);
        let toc: Vec<_> = toc
            .iter()
            .map(|e| (e.depth, e.title.as_str(), e.chapter))
            .collect();
        assert_eq!(toc, [(0, "Uno", 0), (1, "Uno bis", 0), (0, "Dos", 1)]);

        let method = |algorithm: &str| {
            format!(
                "<encryption><EncryptedData><EncryptionMethod Algorithm=\"{algorithm}\"/></EncryptedData></encryption>"
            )
        };
        assert!(!has_drm(&method("http://www.idpf.org/2008/embedding")));
        assert!(has_drm(&method(
            "http://www.w3.org/2001/04/xmlenc#aes128-cbc"
        )));
    }

    #[test]
    fn links_resolve_inside_the_book() {
        assert_eq!(
            resolve("OPS/text/a.xhtml", "../img/x%20y.png"),
            Some(("OPS/img/x y.png".to_owned(), None))
        );
        assert_eq!(resolve("a.xhtml", "https://example.com/x"), None);
        assert_eq!(
            resolve("OPS/a.xhtml", "../../../etc/passwd").unwrap().0,
            "etc/passwd"
        );
    }
}
