//! Catálogos de libros OPDS: lectura de feeds, búsqueda y descarga de libros.
//!
//! [`Feed`] no depende del formato: [`parse_feed`] lo llena desde OPDS 1.2
//! (Atom) o 2.0 (JSON). Todo es bloqueante: se usa desde hilos de trabajo.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use quick_xml::events::{BytesStart, Event};
use reqwest::Url;
use reqwest::blocking::{Client, Response};
use serde_json::Value;

use crate::core::library::{BOOK_ID_OPEN, is_pdf_path, item_id};
use crate::core::pdf::PdfDoc;
use crate::core::xml;
use crate::reader::epub::{EpubDoc, cover_beside};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const FEED_TIMEOUT: Duration = Duration::from_secs(30);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(15 * 60);
const MAX_FEED_BYTES: u64 = 8 * 1024 * 1024;
const MAX_BOOK_BYTES: u64 = 512 * 1024 * 1024;
const EPUB_TYPE: &str = "application/epub+zip";
const PDF_TYPE: &str = "application/pdf";
const OPDS2_TYPE: &str = "application/opds+json";
const ACQUISITION: &str = "http://opds-spec.org/acquisition";

/// Catálogos públicos que se ofrecen con un clic en Ajustes.
pub const QUICK_CATALOGS: [(&str, &str); 3] = [
    (
        "Project Gutenberg",
        "https://www.gutenberg.org/ebooks.opds/",
    ),
    ("textos.info", "https://www.textos.info/catalogo.atom"),
    ("Internet Archive", "https://archive.org/services/opds"),
];

/// Una página de un catálogo.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Feed {
    pub title: String,
    pub entries: Vec<Entry>,
    pub next: Option<String>,
    pub search: Option<Search>,
}

/// Cómo busca un catálogo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Search {
    /// URL con `{searchTerms}`.
    Template(String),
    /// Documento OpenSearch que contiene la plantilla.
    Description(String),
}

/// Una categoría o un libro.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Entry {
    pub title: String,
    pub author: Option<String>,
    /// Texto sin etiquetas, un párrafo por línea.
    pub summary: String,
    pub languages: Vec<String>,
    pub cover: Option<String>,
    pub thumbnail: Option<String>,
    /// Feed que se abre con esta entrada.
    pub open: Option<String>,
    /// Tiene enlaces para conseguir el libro, sirvan o no para Koma.
    pub is_book: bool,
    /// Ediciones de descarga directa, la recomendada primero y los PDF al final.
    pub files: Vec<BookFile>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookFile {
    pub url: String,
    pub label: String,
    pub size: Option<u64>,
    /// PDF en lugar de EPUB.
    pub pdf: bool,
}

impl Feed {
    /// El libro, si el feed es la ficha de uno solo.
    pub fn single_book(&self) -> Option<&Entry> {
        match self.entries.as_slice() {
            [entry] if entry.is_book => Some(entry),
            _ => None,
        }
    }
}

/// Descarga y lee una página del catálogo.
pub fn fetch_feed(url: &str) -> Result<Feed, String> {
    let (bytes, base) = fetch(url)?;
    parse_feed(&bytes, &base)
}

/// Busca `query` y devuelve la página de resultados.
pub fn search(search: &Search, query: &str) -> Result<Feed, String> {
    let template = match search {
        Search::Template(template) => template.clone(),
        Search::Description(url) => {
            let (bytes, base) = fetch(url)?;
            parse_opensearch(&bytes, &base)
                .ok_or("El catálogo no explica cómo buscar en formato OPDS.")?
        }
    };
    fetch_feed(&fill_template(&template, query))
}

/// Nombre del archivo de un libro. La URL entra en el nombre: dos ediciones no
/// se pisan y la misma siempre cae en el mismo archivo.
pub fn book_file_name(entry: &Entry, file: &BookFile) -> String {
    let mut stem = entry.title.clone();
    if let Some(author) = &entry.author {
        stem = format!("{stem} - {author}");
    }
    let clean: String = stem
        .chars()
        .map(|ch| match ch {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => ' ',
            ch if ch.is_control() => ' ',
            ch => ch,
        })
        .collect();
    // 60 caracteres entran en 255 bytes aunque ocupen cuatro cada uno.
    let short: String = squeeze(&clean).chars().take(56).collect();
    let short = short.trim_matches(['.', ' ']);
    let short = if short.is_empty() { "Libro" } else { short };
    let id = &item_id(&file.url)[..8];
    // Un PDF toma el título del archivo: el escaneo reconoce los corchetes y
    // quita el código.
    if file.pdf {
        format!("{short}{BOOK_ID_OPEN}{id}].pdf")
    } else {
        format!("{short} {id}.epub")
    }
}

/// Descarga `url` a `dest` pasando por un temporal, y comprueba que sea un libro
/// legible: EPUB o PDF, según la extensión de `dest`. `progress(recibidos, total)` devuelve `false` para cancelar.
pub fn download_book(
    url: &str,
    dest: &Path,
    progress: &mut dyn FnMut(u64, Option<u64>) -> bool,
) -> Result<(), String> {
    let pdf = is_pdf_path(dest);
    let kind = if pdf { PDF_TYPE } else { EPUB_TYPE };
    let response = get(url, &format!("{kind}, */*;q=0.5"), DOWNLOAD_TIMEOUT)?;
    let total = response.content_length().filter(|total| *total > 0);
    let dir = dest.parent().ok_or("Ruta de destino inválida.")?;
    let name = dest.file_name().unwrap_or_default().to_string_lossy();
    fs::create_dir_all(dir)
        .map_err(|error| format!("No se pudo crear {}: {error}", dir.display()))?;
    let temp = dest.with_file_name(format!(".{name}.download"));

    let result = save_book(response, total, &temp, progress).and_then(|()| {
        if pdf {
            PdfDoc::new(temp.clone()).page_count()?;
        } else {
            EpubDoc::open(&temp)?;
        }
        fs::rename(&temp, dest).map_err(|error| format!("No se pudo guardar el libro: {error}"))
    });
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

/// Guarda la portada del catálogo si el EPUB no trae una; la de un PDF es su
/// primera página. Sin ella el libro se
/// lee igual, así que los fallos no se informan.
pub fn save_missing_cover(url: &str, book: &Path) {
    if is_pdf_path(book) || EpubDoc::open(book).is_ok_and(|doc| doc.cover_rgba().is_ok()) {
        return;
    }
    if let Ok((bytes, _)) = fetch(url)
        && image::guess_format(&bytes).is_ok()
    {
        let _ = fs::write(cover_beside(book), bytes);
    }
}

fn save_book(
    source: impl Read,
    total: Option<u64>,
    temp: &PathBuf,
    progress: &mut dyn FnMut(u64, Option<u64>) -> bool,
) -> Result<(), String> {
    let write_error = |error| format!("No se pudo guardar el libro: {error}");
    let mut file = File::create(temp).map_err(write_error)?;
    let mut source = source.take(MAX_BOOK_BYTES + 1);
    let mut buffer = [0_u8; 64 * 1024];
    let mut received = 0;
    loop {
        if !progress(received, total) {
            return Err("Descarga cancelada.".to_owned());
        }
        let read = source
            .read(&mut buffer)
            .map_err(|_| "Se interrumpió la descarga.".to_owned())?;
        if read == 0 {
            break;
        }
        received += read as u64;
        if received > MAX_BOOK_BYTES {
            return Err("El libro es demasiado grande.".to_owned());
        }
        file.write_all(&buffer[..read]).map_err(write_error)?;
    }
    file.sync_all().map_err(write_error)
}

fn get(url: &str, accept: &str, timeout: Duration) -> Result<Response, String> {
    static CLIENT: OnceLock<Option<Client>> = OnceLock::new();
    let client = CLIENT
        .get_or_init(|| {
            Client::builder()
                .connect_timeout(CONNECT_TIMEOUT)
                .user_agent(concat!("Koma/", env!("CARGO_PKG_VERSION")))
                .build()
                .ok()
        })
        .as_ref()
        .ok_or("No se pudo inicializar el cliente HTTP.")?;
    let response = client
        .get(url)
        .header(reqwest::header::ACCEPT, accept)
        .timeout(timeout)
        .send()
        .map_err(network_error)?;
    match response.status().as_u16() {
        200..=299 => Ok(response),
        401 | 403 => Err("El catálogo no permite el acceso sin una cuenta.".to_owned()),
        404 | 410 => Err("El catálogo ya no tiene esa página (HTTP 404).".to_owned()),
        status => Err(format!(
            "El catálogo respondió con un error (HTTP {status})."
        )),
    }
}

fn network_error(error: reqwest::Error) -> String {
    if error.is_timeout() {
        "El catálogo no respondió a tiempo.".to_owned()
    } else if error.is_connect() {
        "No se pudo conectar con el catálogo.".to_owned()
    } else {
        "Se cortó la comunicación con el catálogo.".to_owned()
    }
}

/// Contenido y URL final, tras las redirecciones.
fn fetch(url: &str) -> Result<(Vec<u8>, Url), String> {
    let accept =
        "application/atom+xml, application/opds+json;q=0.9, application/xml;q=0.9, */*;q=0.5";
    let response = get(url, accept, FEED_TIMEOUT)?;
    let base = response.url().clone();
    let mut bytes = Vec::new();
    response
        .take(MAX_FEED_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Se cortó la comunicación con el catálogo.".to_owned())?;
    if bytes.len() as u64 > MAX_FEED_BYTES {
        return Err("La página del catálogo es demasiado grande.".to_owned());
    }
    Ok((bytes, base))
}

/// Lee un feed en cualquiera de los formatos admitidos.
pub fn parse_feed(bytes: &[u8], base: &Url) -> Result<Feed, String> {
    let text = xml::decode(bytes);
    let feed = if text.trim_start().starts_with('{') {
        parse_json(&text, base)
    } else {
        parse_atom(&text, base)
    };
    let mut feed = feed.ok_or("La dirección no devolvió un catálogo OPDS.".to_owned())?;
    merge_editions(&mut feed.entries);
    if base.host_str().is_some_and(is_gutenberg) {
        adapt_gutenberg(&mut feed);
    }
    for entry in &mut feed.entries {
        entry.files.sort_by_key(|file| file.pdf);
    }
    Ok(feed)
}

/// Si el tipo de un enlace es un libro que Koma lee, `Some(es_pdf)`.
fn book_kind(kind: &str) -> Option<bool> {
    if kind.starts_with(EPUB_TYPE) {
        Some(false)
    } else {
        kind.starts_with(PDF_TYPE).then_some(true)
    }
}

/// Comprar, pedir prestado o ver una muestra no son descargas directas.
fn is_direct(rel: &str) -> bool {
    rel.strip_prefix(ACQUISITION)
        .is_some_and(|kind| matches!(kind, "" | "/open-access"))
}

fn parse_json(text: &str, base: &Url) -> Option<Feed> {
    let root: Value = serde_json::from_str(text).ok()?;
    let sections = ["navigation", "publications", "groups"];
    if !sections.iter().any(|name| root[*name].is_array()) {
        return None;
    }
    let mut feed = Feed {
        title: json_text(&root["metadata"]["title"]).unwrap_or_default(),
        next: json_link(&root, "next", base),
        search: items(&root["links"])
            .find(|link| has_rel(link, "search"))
            .and_then(|link| json_search(link["href"].as_str()?, base))
            .map(Search::Template),
        ..Feed::default()
    };
    json_entries(&mut feed, &root, base);
    for group in items(&root["groups"]) {
        // Un grupo adelanta parte de otra sección: alcanza con el enlace a ella.
        match json_link(group, "self", base) {
            Some(url) => {
                let title = json_text(&group["metadata"]["title"]);
                push_category(&mut feed, title, url);
            }
            None => json_entries(&mut feed, group, base),
        }
    }
    Some(feed)
}

fn json_entries(feed: &mut Feed, section: &Value, base: &Url) {
    for link in items(&section["navigation"]) {
        let kind = link["type"].as_str().unwrap_or(OPDS2_TYPE);
        let opens = kind.starts_with(OPDS2_TYPE) || kind.starts_with("application/atom+xml");
        if let Some(url) = web_url(link, base).filter(|_| opens) {
            push_category(feed, json_text(&link["title"]), url);
        }
    }
    let books = items(&section["publications"]).filter_map(|book| json_book(book, base));
    feed.entries.extend(books);
}

fn push_category(feed: &mut Feed, title: Option<String>, url: String) {
    let known = |entry: &Entry| entry.open.as_ref() == Some(&url);
    if let Some(title) = title
        && !feed.entries.iter().any(known)
    {
        feed.entries.push(Entry {
            title,
            open: Some(url),
            ..Entry::default()
        });
    }
}

fn json_book(book: &Value, base: &Url) -> Option<Entry> {
    let data = &book["metadata"];
    let authors: Vec<String> = items(&data["author"]).filter_map(json_text).collect();
    let files = items(&book["links"]).filter_map(|link| {
        let pdf = book_kind(link["type"].as_str()?)?;
        let direct = items(&link["rel"]).any(|rel| rel.as_str().is_some_and(is_direct));
        Some(BookFile {
            url: web_url(link, base).filter(|_| direct)?,
            label: json_text(&link["title"]).unwrap_or_default(),
            size: link["properties"]["size"].as_u64(),
            pdf,
        })
    });
    // Algunos catálogos mandan el ancho como texto.
    let width = |image: &Value| match &image["width"] {
        Value::String(width) => width.parse().unwrap_or(0),
        width => width.as_u64().unwrap_or(0),
    };
    let mut images: Vec<(u64, String)> = items(&book["images"])
        .filter_map(|image| Some((width(image), web_url(image, base)?)))
        .collect();
    images.sort_by_key(|(width, _)| *width);
    Some(Entry {
        title: json_text(&data["title"])?,
        author: (!authors.is_empty()).then(|| authors.join(", ")),
        summary: html_text(data["description"].as_str().unwrap_or_default()),
        languages: items(&data["language"])
            .filter_map(|code| Some(code.as_str()?.to_owned()))
            .collect(),
        cover: images.last().map(|(_, url)| url.clone()),
        thumbnail: images.first().map(|(_, url)| url.clone()),
        open: None,
        is_book: true,
        files: files.collect(),
    })
}

/// OPDS 2.0 permite un valor suelto donde va una lista.
fn items(value: &Value) -> impl Iterator<Item = &Value> {
    match value {
        Value::Array(list) => list.as_slice(),
        Value::Null => &[],
        one => std::slice::from_ref(one),
    }
    .iter()
}

/// Un texto puede venir suelto, por idioma o como `{"name": …}`.
fn json_text(value: &Value) -> Option<String> {
    let text = match value {
        Value::String(text) => text.clone(),
        Value::Object(map) => match map.get("name") {
            Some(name) => json_text(name)?,
            None => map.values().find_map(Value::as_str)?.to_owned(),
        },
        _ => return None,
    };
    Some(squeeze(&text)).filter(|text| !text.is_empty())
}

fn has_rel(link: &Value, rel: &str) -> bool {
    items(&link["rel"]).any(|value| value == rel)
}

fn json_link(section: &Value, rel: &str, base: &Url) -> Option<String> {
    items(&section["links"])
        .find(|link| has_rel(link, rel))
        .and_then(|link| web_url(link, base))
}

fn web_url(link: &Value, base: &Url) -> Option<String> {
    let url = base.join(link["href"].as_str()?.trim()).ok()?;
    matches!(url.scheme(), "http" | "https").then(|| url.into())
}

/// Pasa `buscar{?query,language}` a la forma `buscar?query={searchTerms}`.
fn json_search(href: &str, base: &Url) -> Option<String> {
    let mut template = String::new();
    let mut rest = href;
    while let Some((before, after)) = rest.split_once('{') {
        let (names, tail) = after.split_once('}')?;
        template.push_str(before);
        let mark = names
            .chars()
            .next()
            .filter(|mark| matches!(mark, '?' | '&'));
        let mut names = names.trim_start_matches(['?', '&']).split(',');
        if let Some(name) = names.find(|name| matches!(*name, "query" | "searchTerms" | "q")) {
            if let Some(mark) = mark {
                template.push_str(&format!("{mark}{name}="));
            }
            template.push_str("{searchTerms}");
        }
        rest = tail;
    }
    template.push_str(rest);
    let url = base.join(&template).ok()?;
    let url = url.as_str().replace("%7B", "{").replace("%7D", "}");
    (url.starts_with("http") && url.contains("{searchTerms}")).then_some(url)
}

/// Qué etiqueta de Atom está juntando texto.
#[derive(Clone, Copy, PartialEq)]
enum Field {
    Title,
    Author,
    Language,
    Summary,
    Content,
}

fn parse_atom(text: &str, base: &Url) -> Option<Feed> {
    let mut reader = xml::reader(text);
    let mut feed = Feed::default();
    let mut entry: Option<Entry> = None;
    let mut summary = String::new();
    let mut is_feed = false;
    let mut in_author = false;
    // Campo abierto, si trae HTML escapado y cuántas etiquetas lleva adentro.
    let mut field: Option<(Field, bool, usize)> = None;
    let mut buffer = String::new();
    loop {
        match reader.read_event() {
            Ok(Event::Start(tag)) => {
                let name = xml::local_name(tag.name().as_ref());
                if let Some((_, _, depth)) = &mut field {
                    *depth += 1;
                    if is_block(&name) {
                        buffer.push('\n');
                    }
                    continue;
                }
                field = match name.as_str() {
                    "feed" => {
                        is_feed = true;
                        None
                    }
                    "entry" => {
                        is_feed = true;
                        summary.clear();
                        entry = Some(Entry::default());
                        None
                    }
                    "author" => {
                        in_author = true;
                        None
                    }
                    "link" => {
                        match &mut entry {
                            Some(entry) => entry_link(entry, &tag, base),
                            None => feed_link(&mut feed, &tag, base),
                        }
                        None
                    }
                    "title" => Some(Field::Title),
                    "name" if in_author => Some(Field::Author),
                    "language" => Some(Field::Language),
                    "summary" => Some(Field::Summary),
                    "content" => Some(Field::Content),
                    _ => None,
                }
                .map(|field| {
                    let kind = xml::attr(&tag, "type").unwrap_or_default();
                    (field, matches!(kind.as_str(), "html" | "text/html"), 0)
                });
                buffer.clear();
            }
            // En XHTML los saltos de línea del archivo no son párrafos.
            Ok(Event::Text(text)) if field.is_some() => {
                buffer.push_str(&text.decode().unwrap_or_default().replace(['\n', '\r'], " "));
            }
            Ok(Event::CData(text)) if field.is_some() => {
                buffer.push_str(&text.decode().unwrap_or_default().replace(['\n', '\r'], " "));
            }
            Ok(Event::GeneralRef(reference)) if field.is_some() => {
                buffer.push_str(&xml::entity(&reference));
            }
            Ok(Event::End(tag)) => {
                let name = xml::local_name(tag.name().as_ref());
                match &mut field {
                    Some((_, _, depth)) if *depth > 0 => {
                        *depth -= 1;
                        if is_block(&name) {
                            buffer.push('\n');
                        }
                    }
                    Some((kind, html, _)) => {
                        let value = if *html {
                            html_text(&buffer)
                        } else {
                            clean_lines(&buffer)
                        };
                        let kind = *kind;
                        field = None;
                        match (&mut entry, kind) {
                            _ if value.is_empty() => {}
                            (Some(entry), Field::Title) => entry.title = squeeze(&value),
                            (Some(entry), Field::Author) => {
                                let value = squeeze(&value);
                                entry.author = Some(match entry.author.take() {
                                    Some(others) => format!("{others}, {value}"),
                                    None => value,
                                });
                            }
                            (Some(entry), Field::Language) => entry.languages.push(value),
                            (Some(entry), Field::Content) => entry.summary = value,
                            (Some(_), Field::Summary) => summary = value,
                            (None, Field::Title) => feed.title = squeeze(&value),
                            (None, _) => {}
                        }
                    }
                    None if name == "author" => in_author = false,
                    None if name == "entry" => {
                        if let Some(mut entry) = entry.take() {
                            if entry.summary.is_empty() {
                                entry.summary = std::mem::take(&mut summary);
                            }
                            if !entry.title.is_empty() && (entry.is_book || entry.open.is_some()) {
                                feed.entries.push(entry);
                            }
                        }
                    }
                    None => {}
                }
            }
            // Un feed cortado a la mitad se muestra hasta donde se pudo leer.
            Ok(Event::Eof) | Err(_) => break,
            Ok(_) => {}
        }
    }
    is_feed.then_some(feed)
}

struct Link {
    rel: String,
    kind: String,
    href: String,
}

impl Link {
    /// Solo enlaces web: descarta `data:`, `file:` y demás.
    fn read(tag: &BytesStart, base: &Url) -> Option<Self> {
        let url = base.join(xml::attr(tag, "href")?.trim()).ok()?;
        matches!(url.scheme(), "http" | "https").then(|| Self {
            rel: xml::attr(tag, "rel").unwrap_or_default(),
            kind: xml::attr(tag, "type")
                .unwrap_or_default()
                .to_ascii_lowercase(),
            href: url.into(),
        })
    }

    fn is_atom(&self) -> bool {
        self.kind.starts_with("application/atom+xml")
    }
}

fn feed_link(feed: &mut Feed, tag: &BytesStart, base: &Url) {
    let Some(link) = Link::read(tag, base) else {
        return;
    };
    match link.rel.as_str() {
        "next" => feed.next = Some(link.href),
        "search" if link.kind.starts_with("application/opensearchdescription") => {
            feed.search.get_or_insert(Search::Description(link.href));
        }
        "search" if link.is_atom() => {
            // `Url` escapa las llaves de la plantilla.
            let template = link.href.replace("%7B", "{").replace("%7D", "}");
            if template.contains("{searchTerms}") {
                feed.search = Some(Search::Template(template));
            }
        }
        _ => {}
    }
}

fn entry_link(entry: &mut Entry, tag: &BytesStart, base: &Url) {
    let Some(link) = Link::read(tag, base) else {
        return;
    };
    match link.rel.as_str() {
        "http://opds-spec.org/image/thumbnail"
        | "http://opds-spec.org/thumbnail"
        | "x-stanza-cover-image-thumbnail" => entry.thumbnail = Some(link.href),
        "http://opds-spec.org/image" | "http://opds-spec.org/cover" | "x-stanza-cover-image" => {
            entry.cover = Some(link.href);
        }
        rel if rel.starts_with(ACQUISITION) => {
            entry.is_book = true;
            if let Some(pdf) = book_kind(&link.kind).filter(|_| is_direct(rel)) {
                entry.files.push(BookFile {
                    url: link.href,
                    label: xml::attr(tag, "title")
                        .map(|title| squeeze(&title))
                        .filter(|title| !title.is_empty())
                        .unwrap_or_default(),
                    size: xml::attr(tag, "length").and_then(|size| size.trim().parse().ok()),
                    pdf,
                });
            }
        }
        "subsection" if link.is_atom() => entry.open = Some(link.href),
        "self" | "related" | "up" | "start" | "next" | "previous" => {}
        _ if link.is_atom() => {
            entry.open.get_or_insert(link.href);
        }
        _ => {}
    }
}

/// Una ficha puede repetir el libro, una entrada por edición: queda uno solo
/// con todos los archivos.
fn merge_editions(entries: &mut Vec<Entry>) {
    let Some(first) = entries.first() else {
        return;
    };
    let same =
        |entry: &Entry| entry.is_book && entry.title == first.title && entry.author == first.author;
    if entries.len() < 2 || !entries.iter().all(same) {
        return;
    }
    let editions = entries.split_off(1);
    entries[0]
        .files
        .extend(editions.into_iter().flat_map(|entry| entry.files));
}

fn is_gutenberg(host: &str) -> bool {
    host == "gutenberg.org" || host.ends_with(".gutenberg.org")
}

/// Project Gutenberg enlaza un documento de búsqueda que ya no existe y lista
/// los libros sin portada; las dos cosas se deducen de sus URLs.
fn adapt_gutenberg(feed: &mut Feed) {
    feed.search = Some(Search::Template(
        "https://www.gutenberg.org/ebooks/search.opds/?query={searchTerms}".to_owned(),
    ));
    for entry in &mut feed.entries {
        if entry.is_book {
            // El resumen es un párrafo entre datos de la edición.
            entry.summary = entry
                .summary
                .lines()
                .find_map(|line| line.strip_prefix("Summary:"))
                .unwrap_or_default()
                .trim()
                .to_owned();
            if let Some((last, first)) = entry.author.as_deref().and_then(|a| a.split_once(", ")) {
                entry.author = Some(format!("{first} {last}"));
            }
            entry.thumbnail.clone_from(&entry.cover);
            entry
                .files
                .sort_by_key(|file| (file.url.contains("noimages"), !file.url.contains("epub3")));
        } else if let Some(id) = entry.open.as_deref().and_then(gutenberg_id) {
            entry.thumbnail = Some(format!(
                "https://www.gutenberg.org/cache/epub/{id}/pg{id}.cover.medium.jpg"
            ));
            entry.author = Some(std::mem::take(&mut entry.summary)).filter(|name| !name.is_empty());
        }
    }
}

fn gutenberg_id(url: &str) -> Option<u32> {
    let (_, path) = url.split_once("/ebooks/")?;
    path.strip_suffix(".opds")?.parse().ok()
}

/// Plantilla de búsqueda de un documento OpenSearch; prefiere la de OPDS.
fn parse_opensearch(bytes: &[u8], base: &Url) -> Option<String> {
    let text = xml::decode(bytes);
    let mut reader = xml::reader(&text);
    let mut found: Option<String> = None;
    loop {
        match reader.read_event() {
            Ok(Event::Start(tag)) if xml::local_name(tag.name().as_ref()) == "url" => {
                let kind = xml::attr(&tag, "type").unwrap_or_default();
                let template = xml::attr(&tag, "template").unwrap_or_default();
                if kind.starts_with("application/atom+xml")
                    && template.contains("{searchTerms}")
                    && (found.is_none() || kind.contains("opds-catalog"))
                    && let Ok(url) = base.join(&template)
                    && matches!(url.scheme(), "http" | "https")
                {
                    found = Some(url.as_str().replace("%7B", "{").replace("%7D", "}"));
                }
            }
            Ok(Event::Eof) | Err(_) => return found,
            Ok(_) => {}
        }
    }
}

/// Completa la plantilla; los parámetros opcionales que no se usan van vacíos.
fn fill_template(template: &str, query: &str) -> String {
    let mut url = String::new();
    let mut rest = template;
    while let Some((before, after)) = rest.split_once('{') {
        url.push_str(before);
        let Some((name, tail)) = after.split_once('}') else {
            break;
        };
        match name.trim_end_matches('?') {
            "searchTerms" => {
                for byte in query.trim().bytes() {
                    match byte {
                        b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                            url.push(char::from(byte));
                        }
                        _ => url.push_str(&format!("%{byte:02X}")),
                    }
                }
            }
            "startPage" | "startIndex" => url.push('1'),
            _ => {}
        }
        rest = tail;
    }
    url.push_str(rest);
    url
}

fn is_block(name: &str) -> bool {
    matches!(
        name,
        "p" | "br" | "div" | "li" | "ul" | "ol" | "blockquote" | "tr" | "h1" | "h2" | "h3" | "h4"
    )
}

/// Texto de un HTML, un párrafo por línea.
fn html_text(html: &str) -> String {
    let mut reader = xml::reader(html);
    let mut text = String::new();
    loop {
        match reader.read_event() {
            Ok(Event::Start(tag)) if is_block(&xml::local_name(tag.name().as_ref())) => {
                text.push('\n');
            }
            Ok(Event::End(tag)) if is_block(&xml::local_name(tag.name().as_ref())) => {
                text.push('\n');
            }
            Ok(Event::Text(part)) => text.push_str(&part.decode().unwrap_or_default()),
            Ok(Event::GeneralRef(reference)) => text.push_str(&xml::entity(&reference)),
            Ok(Event::Eof) | Err(_) => break,
            Ok(_) => {}
        }
    }
    clean_lines(&text)
}

fn squeeze(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn clean_lines(text: &str) -> String {
    let lines = text.lines().map(squeeze).filter(|line| !line.is_empty());
    lines.collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reader::epub::write_sample_epub;

    fn feed(text: &str, base: &str) -> Feed {
        parse_feed(text.as_bytes(), &Url::parse(base).unwrap()).unwrap()
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("koma-opds-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn navigation_feeds_list_categories_with_safe_links() {
        let feed = feed(
            include_str!("fixtures/opds_navigation.xml"),
            "https://libros.example/opds/",
        );
        assert_eq!(feed.title, "Catálogo de prueba");
        assert_eq!(
            feed.search,
            Some(Search::Description(
                "https://libros.example/opds/buscar.xml".to_owned()
            ))
        );
        assert_eq!(feed.entries.len(), 2, "el enlace `file:` se descarta");
        let popular = &feed.entries[0];
        assert!(!popular.is_book);
        assert_eq!(popular.summary, "Los más leídos");
        assert_eq!(popular.thumbnail, None, "los íconos `data:` no se usan");
        assert_eq!(
            popular.open.as_deref(),
            Some("https://libros.example/opds/populares.atom?orden=1&pagina=1")
        );
        let authors = &feed.entries[1];
        assert_eq!(authors.title, "Autores & temas");
        assert_eq!(authors.summary, "Por nombre\ny tema");
        assert_eq!(
            authors.open.as_deref(),
            Some("https://otro.example/autores.atom")
        );
        assert!(feed.single_book().is_none());
    }

    #[test]
    fn acquisition_feeds_list_books() {
        let feed = feed(
            include_str!("fixtures/opds_books.xml"),
            "https://libros.example/opds/novedades.atom",
        );
        assert_eq!(
            feed.next.as_deref(),
            Some("https://libros.example/opds/novedades.atom?p=2")
        );
        let book = &feed.entries[0];
        assert!(book.is_book);
        assert_eq!(book.author.as_deref(), Some("Ana Prueba, Beto Ejemplo"));
        assert_eq!(book.languages, ["es"]);
        assert_eq!(
            book.summary,
            "Un faro y su guardián.\nSegunda parte — final."
        );
        assert_eq!(
            book.thumbnail.as_deref(),
            Some("https://libros.example/tapas/1-chica.jpg")
        );
        assert_eq!(
            book.files[0],
            BookFile {
                url: "https://libros.example/bajar/1.epub".to_owned(),
                label: "EPUB 3".to_owned(),
                size: Some(2048),
                pdf: false,
            }
        );
        assert_eq!(book.files.len(), 2);
        assert!(book.files[1].pdf, "el PDF queda como alternativa");
        let for_sale = &feed.entries[1];
        assert!(for_sale.is_book && for_sale.files.is_empty());
        assert_eq!(for_sale.summary, "Resumen de respaldo.");

        let Some(Search::Template(template)) = &feed.search else {
            panic!("falta la plantilla de búsqueda");
        };
        assert_eq!(
            fill_template(template, " año & té "),
            "https://libros.example/opds/buscar?q=a%C3%B1o%20%26%20t%C3%A9&p=1&l="
        );
    }

    #[test]
    fn gutenberg_editions_become_one_book() {
        let feed = feed(
            include_str!("fixtures/opds_gutenberg_book.xml"),
            "https://www.gutenberg.org/ebooks/99.opds",
        );
        let book = feed.single_book().expect("un solo libro");
        assert_eq!(book.author.as_deref(), Some("Ana de Prueba"));
        assert_eq!(
            book.summary,
            "Una historia inventada para probar el lector."
        );
        let files: Vec<&str> = book.files.iter().map(|file| file.label.as_str()).collect();
        assert_eq!(
            files,
            ["EPUB3", "EPUB (older e-readers)", "EPUB (no images)"]
        );
        assert!(matches!(feed.search, Some(Search::Template(_))));
        assert_eq!(
            gutenberg_id("https://www.gutenberg.org/ebooks/99.opds"),
            Some(99)
        );
        assert_eq!(
            gutenberg_id("https://www.gutenberg.org/ebooks/search.opds/?x"),
            None
        );
    }

    #[test]
    fn opensearch_prefers_the_opds_template() {
        let base = Url::parse("https://libros.example/opds/buscar.xml").unwrap();
        assert_eq!(
            parse_opensearch(include_bytes!("fixtures/opensearch.xml"), &base).as_deref(),
            Some("https://libros.example/opds/buscar?q={searchTerms}&p={startPage?}&l={language?}")
        );
        assert_eq!(parse_opensearch(b"<html></html>", &base), None);
    }

    #[test]
    fn json_feeds_give_the_same_entries_as_atom() {
        let feed = feed(
            include_str!("fixtures/opds2_books.json"),
            "https://libros.example/opds2/inicio",
        );
        assert_eq!(feed.title, "Catálogo 2.0");
        assert_eq!(
            feed.next.as_deref(),
            Some("https://libros.example/opds2/inicio?page=2")
        );
        let Some(Search::Template(template)) = &feed.search else {
            panic!("falta la plantilla de búsqueda");
        };
        assert_eq!(
            fill_template(template, "té & año"),
            "https://libros.example/opds2/buscar?query=t%C3%A9%20%26%20a%C3%B1o&type=search"
        );
        let titles: Vec<&str> = feed.entries.iter().map(|e| e.title.as_str()).collect();
        assert_eq!(titles, ["Novelas", "El faro", "En préstamo", "Ensayos"]);
        assert_eq!(
            feed.entries[3].open.as_deref(),
            Some("https://libros.example/opds2/ensayos")
        );

        let book = &feed.entries[1];
        assert_eq!(book.author.as_deref(), Some("Ana Prueba, Beto Ejemplo"));
        assert_eq!(book.languages, ["es"]);
        assert_eq!(book.summary, "Un faro & su guardián.\nSegunda parte.");
        assert!(book.cover.as_deref().unwrap().ends_with("grande.jpg"));
        assert!(book.thumbnail.as_deref().unwrap().ends_with("chica.jpg"));
        let files: Vec<_> = book.files.iter().map(|f| (f.url.as_str(), f.pdf)).collect();
        assert_eq!(
            files,
            [
                ("https://libros.example/bajar/1.epub", false),
                ("https://libros.example/bajar/1?glob=*.pdf", true)
            ],
            "el EPUB va primero y la muestra no cuenta"
        );
        assert!(feed.entries[2].is_book && feed.entries[2].files.is_empty());
    }

    #[test]
    fn unsupported_answers_are_explained() {
        let base = Url::parse("https://libros.example/").unwrap();
        assert!(parse_feed(b" {\"detail\":\"no\"}", &base).is_err());
        assert!(parse_feed(b"{\"navigation\":", &base).is_err());
        assert!(parse_feed(b"<html><title>Hola</title></html>", &base).is_err());
    }

    #[test]
    fn file_names_are_safe_and_stable() {
        let entry = Entry {
            title: "../¿Qué?: a/b\\c".to_owned(),
            author: Some("ñ".repeat(200)),
            ..Entry::default()
        };
        let file = |url: &str| BookFile {
            url: url.to_owned(),
            label: String::new(),
            size: None,
            pdf: false,
        };
        let name = book_file_name(&entry, &file("https://a/1"));
        assert!(name.starts_with("¿Qué a b c - ñ"), "{name}");
        assert!(!name.contains(['/', '\\', ':', '?']) && name.len() < 200);
        assert_eq!(name, book_file_name(&entry, &file("https://a/1")));
        assert_ne!(name, book_file_name(&entry, &file("https://a/2")));

        let mut pdf = file("https://a/1");
        pdf.pdf = true;
        let name = book_file_name(&entry, &pdf);
        let dir = temp_dir("pdf");
        let path = dir.join(&name);
        let url = serve(crate::core::pdf::tests::sample_pdf(2), 1);
        download_book(&url, &path, &mut |_, _| true).unwrap();
        let item = crate::core::library::scan_archive(&path).unwrap();
        assert_eq!(item.total_pages, 2);
        assert!(item.title.starts_with("¿Qué a b c - ñ"), "{}", item.title);
        assert!(item.title.ends_with('ñ'), "sin el código: {}", item.title);
        let _ = fs::remove_dir_all(dir);
    }

    /// Servidor HTTP mínimo: responde lo mismo a cada pedido.
    fn serve(body: Vec<u8>, requests: usize) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/libro", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming().take(requests) {
                let mut stream = stream.unwrap();
                let _ = stream.read(&mut [0; 4096]);
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&body);
            }
        });
        url
    }

    #[test]
    fn downloads_are_checked_and_leave_no_leftovers() {
        let dir = temp_dir("bajar");
        let sample = dir.join("muestra.epub");
        write_sample_epub(&sample);
        let bytes = fs::read(&sample).unwrap();
        fs::remove_file(&sample).unwrap();
        let dest = dir.join("libros").join("libro.epub");
        let files = || fs::read_dir(dir.join("libros")).unwrap().count();

        let size = bytes.len() as u64;
        let url = serve(bytes, 2);
        assert!(download_book(&url, &dest, &mut |_, _| false).is_err());
        assert_eq!(files(), 0, "cancelar no deja temporales");
        let mut last = (0, None);
        download_book(&url, &dest, &mut |received, total| {
            last = (received, total);
            true
        })
        .unwrap();
        assert_eq!(last, (size, Some(size)));
        assert_eq!(files(), 1);

        let page = serve(b"<html>no es un libro</html>".to_vec(), 1);
        let other = dir.join("libros").join("otro.epub");
        assert!(download_book(&page, &other, &mut |_, _| true).is_err());
        assert_eq!(files(), 1);
        let _ = fs::remove_dir_all(dir);
    }
}
