//! Cliente HTTP/GraphQL para Suwayomi-Server y coordinador de operaciones en
//! segundo plano.
//!
//! Suwayomi eliminó la API REST JSON `/api/v1` en versiones recientes; Koma usa
//! GraphQL en `POST /api/graphql` para todo el catálogo y las rutas REST de
//! imágenes (`/api/v1/manga/.../thumbnail`, `/api/v1/extension/icon/...` y las
//! URLs de páginas devueltas por GraphQL).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use eframe::egui::Context;
use reqwest::Url;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::core::workers::BgPool;
use crate::repos::process::{
    ManagedProcess, START_TIMEOUT, busy_port_message, local_server_port, log_file, prepare_command,
    read_log_tail,
};
use crate::repos::store::validate_repo_url;

pub const DEFAULT_SERVER_URL: &str = "http://127.0.0.1:4567";

/// Timeouts explícitos del cliente HTTP de la API (GraphQL).
pub const API_CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
pub const API_REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
/// Instalar una extensión o releer un repositorio hace que Suwayomi descargue
/// y convierta archivos antes de responder.
pub const SERVER_TASK_TIMEOUT: Duration = Duration::from_secs(180);

/// Timeouts explícitos para descargas de imágenes (portadas, iconos y páginas).
pub const IMAGE_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
pub const IMAGE_REQUEST_TIMEOUT: Duration = Duration::from_secs(60);

/// Límite de una imagen remota descargada (128 MiB).
pub const MAX_REMOTE_IMAGE_BYTES: usize = 128 * 1024 * 1024;

// ---------------------------------------------------------------------------
// Configuración
// ---------------------------------------------------------------------------

const HAS_REPO_FILE: &str = "hay-repositorio";

/// Las instalaciones anteriores no tienen la marca: cuenta que Suwayomi ya
/// haya leído sus repositorios alguna vez.
fn saved_repo(suwayomi_dir: &Path) -> bool {
    match std::fs::read_to_string(suwayomi_dir.join(HAS_REPO_FILE)) {
        Ok(mark) => mark == "si",
        Err(_) => suwayomi_dir.join("repos-leidos").exists(),
    }
}

fn default_enabled() -> bool {
    true
}

fn default_server_url() -> String {
    DEFAULT_SERVER_URL.to_owned()
}

fn default_auto_start() -> bool {
    true
}

/// Configuración de Suwayomi persistida dentro de `repos.json`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SuwayomiConfig {
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    #[serde(default = "default_server_url")]
    pub url: String,
    /// Arranca Suwayomi al abrir Koma (si no está corriendo) y lo detiene al
    /// cerrar la aplicación.
    #[serde(default = "default_auto_start")]
    pub auto_start: bool,
    /// Ruta opcional a un `.jar` o ejecutable de Suwayomi. Vacío usa el JAR
    /// oficial administrado por Koma.
    #[serde(default)]
    pub executable: String,
}

impl Default for SuwayomiConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            url: default_server_url(),
            auto_start: true,
            executable: String::new(),
        }
    }
}

/// Valida y normaliza la URL base del servidor (sin barra final).
///
/// Se aceptan `http://` y `https://`, con host y una ruta opcional para
/// instancias detrás de un proxy inverso (p. ej. `https://host/suwayomi`).
pub fn normalize_server_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Ingresá la URL del servidor Suwayomi.".to_owned());
    }

    let url = Url::parse(trimmed).map_err(|error| format!("URL del servidor inválida: {error}"))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("La URL del servidor debe empezar con http:// o https://.".to_owned());
    }
    if url.host_str().is_none() {
        return Err("La URL del servidor no tiene un host válido.".to_owned());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("No incluyas usuario ni contraseña en la URL del servidor.".to_owned());
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err("La URL del servidor no puede incluir query ni fragmento.".to_owned());
    }

    let mut text = url.to_string();
    while text.ends_with('/') {
        text.pop();
    }
    Ok(text)
}

fn normalize_config(mut config: SuwayomiConfig) -> SuwayomiConfig {
    config.url = normalize_server_url(&config.url).unwrap_or_else(|_| config.url.trim().to_owned());
    config.executable = config.executable.trim().to_owned();
    config
}

// ---------------------------------------------------------------------------
// Errores y modelos de la API
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SuwayomiError {
    /// Fallo de conexión, DNS, TLS o timeout: el servidor no responde.
    Network(String),
    /// Respuesta HTTP no exitosa.
    Http { status: u16, message: String },
    /// La respuesta GraphQL contiene `errors`.
    GraphQl(String),
    /// Respuesta inesperada o JSON inválido.
    Parse(String),
    /// URL o parámetros inválidos antes de llamar al servidor.
    InvalidUrl(String),
}

impl SuwayomiError {
    pub fn is_network(&self) -> bool {
        matches!(self, Self::Network(_))
    }
}

impl std::fmt::Display for SuwayomiError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Network(message) | Self::GraphQl(message) | Self::Parse(message) => {
                formatter.write_str(message)
            }
            Self::Http { message, .. } => formatter.write_str(message),
            Self::InvalidUrl(message) => formatter.write_str(message),
        }
    }
}

impl std::error::Error for SuwayomiError {}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ServerAbout {
    pub name: String,
    pub version: String,
}

fn deserialize_i64_id<'de, D>(deserializer: D) -> Result<i64, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum IdValue {
        Number(i64),
        Text(String),
    }

    match IdValue::deserialize(deserializer)? {
        IdValue::Number(value) => Ok(value),
        IdValue::Text(text) => text
            .trim()
            .parse::<i64>()
            .map_err(|error| serde::de::Error::custom(format!("id de fuente inválido: {error}"))),
    }
}

/// Acepta `null` como valor por defecto para campos que algunas versiones o
/// fuentes de Suwayomi pueden devolver nulos.
fn deserialize_null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

/// `true` si el aviso de contenido de Suwayomi marca NSFW o mixto.
pub fn content_warning_is_adult(value: &str) -> bool {
    matches!(value.trim().to_ascii_uppercase().as_str(), "NSFW" | "MIXED")
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Source {
    /// Suwayomi serializa el ID largo de las fuentes como cadena JSON.
    #[serde(deserialize_with = "deserialize_i64_id")]
    pub id: i64,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub lang: String,
    #[serde(default)]
    pub icon_url: String,
    #[serde(default)]
    pub supports_latest: bool,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub content_warning: String,
    #[serde(default)]
    pub extension: Option<SourceExtension>,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SourceExtension {
    pub pkg_name: String,
}

impl Source {
    /// Las variantes por idioma de una fuente comparten extensión y nombre.
    pub fn variant_key(&self) -> (String, String) {
        let package = self
            .extension
            .as_ref()
            .map_or_else(String::new, |extension| extension.pkg_name.clone());
        let name = match self.name.trim() {
            "" => self.id.to_string(),
            name => name.to_owned(),
        };
        (package, name)
    }

    #[cfg(test)]
    pub fn display_label(&self) -> String {
        let name = if self.display_name.trim().is_empty() {
            self.name.trim()
        } else {
            self.display_name.trim()
        };
        let lang = self.lang.trim();
        if lang.is_empty() || lang.eq_ignore_ascii_case("localsourcelang") {
            name.to_owned()
        } else {
            format!("{name} · {lang}")
        }
    }

    pub fn is_adult(&self) -> bool {
        content_warning_is_adult(&self.content_warning)
    }
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ExtensionStore {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub badge_label: String,
    pub index_url: String,
    #[serde(default)]
    pub is_legacy: bool,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Extension {
    pub pkg_name: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub lang: String,
    #[serde(default)]
    pub version_name: String,
    #[serde(default)]
    pub icon_url: String,
    #[serde(default)]
    pub is_installed: bool,
    #[serde(default)]
    pub has_update: bool,
    #[serde(default)]
    pub is_obsolete: bool,
    #[serde(default)]
    pub store_index_url: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub content_warning: String,
}

impl Extension {
    pub fn is_adult(&self) -> bool {
        content_warning_is_adult(&self.content_warning)
    }
}

fn deserialize_opt_i64_id<'de, D>(deserializer: D) -> Result<Option<i64>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum IdValue {
        Number(i64),
        Text(String),
    }

    match Option::<IdValue>::deserialize(deserializer)? {
        None => Ok(None),
        Some(IdValue::Number(value)) => Ok(Some(value)),
        Some(IdValue::Text(text)) => {
            text.trim().parse::<i64>().map(Some).map_err(|error| {
                serde::de::Error::custom(format!("id de fuente inválido: {error}"))
            })
        }
    }
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MangaSummary {
    pub id: i64,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub thumbnail_url: Option<String>,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub artist: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub genre: Vec<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub status: String,
    #[serde(default, deserialize_with = "deserialize_opt_i64_id")]
    pub source_id: Option<i64>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Chapter {
    pub id: i64,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub chapter_number: Option<f32>,
    #[serde(default)]
    pub scanlator: Option<String>,
    #[serde(default)]
    pub page_count: i32,
    #[serde(default)]
    pub source_order: i32,
    #[serde(default)]
    pub is_downloaded: bool,
    /// Publicación en milisegundos desde 1970; 0 si la fuente no la informa.
    #[serde(default, deserialize_with = "deserialize_opt_i64_id")]
    pub upload_date: Option<i64>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MangaDetail {
    pub manga: MangaSummary,
    #[serde(default)]
    pub chapters: Vec<Chapter>,
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DownloadState {
    Queued,
    Downloading,
    Finished,
    Error,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct QueuedChapter {
    pub id: i64,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct QueuedManga {
    #[serde(default)]
    pub title: String,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct QueuedDownload {
    pub state: DownloadState,
    #[serde(default)]
    pub progress: f32,
    pub chapter: QueuedChapter,
    pub manga: QueuedManga,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct DownloadedChapter {
    pub id: i64,
    pub manga: MangaSummary,
}

/// Cola del descargador y capítulos que Suwayomi ya tiene en disco.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DownloadSnapshot {
    pub stopped: bool,
    pub queue: Vec<QueuedDownload>,
    pub chapters: Vec<DownloadedChapter>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DownloadAction {
    Enqueue(Vec<i64>),
    Dequeue(Vec<i64>),
    Delete(Vec<i64>),
    Resume,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DownloadsResponse {
    download_status: DownloadStatus,
    chapters: Nodes<DownloadedChapter>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DownloadQueueResponse {
    download_status: DownloadStatus,
}

#[derive(Deserialize)]
struct DownloadStatus {
    state: String,
    queue: Vec<QueuedDownload>,
}

#[derive(Deserialize)]
struct StoredMangaResponse {
    manga: MangaSummary,
    chapters: Nodes<Chapter>,
}

#[derive(Deserialize)]
struct Nodes<T> {
    nodes: Vec<T>,
}

impl From<DownloadsResponse> for DownloadSnapshot {
    fn from(response: DownloadsResponse) -> Self {
        Self {
            stopped: response.download_status.state == "STOPPED",
            queue: response.download_status.queue,
            chapters: response.chapters.nodes,
        }
    }
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SourceMangaPage {
    #[serde(default)]
    pub mangas: Vec<MangaSummary>,
    #[serde(default)]
    pub has_next_page: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CatalogSnapshot {
    pub stores: Vec<ExtensionStore>,
    pub extensions: Vec<Extension>,
    /// Fallo al releer los repositorios; las listas son las que ya conocía el
    /// servidor.
    pub warning: Option<String>,
}

/// Estado de una extensión devuelto por `updateExtension`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExtensionState {
    is_installed: bool,
    has_update: bool,
    version_name: String,
}

#[derive(Debug, Deserialize)]
struct UpdateExtensionPayload {
    extension: Option<ExtensionState>,
}

#[derive(Debug, Deserialize)]
struct UpdateExtensionResponse {
    #[serde(rename = "updateExtension")]
    payload: Option<UpdateExtensionPayload>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceMangaKind {
    Search,
    Popular,
    Latest,
}

impl SourceMangaKind {
    fn as_graphql(self) -> &'static str {
        match self {
            Self::Search => "SEARCH",
            Self::Popular => "POPULAR",
            Self::Latest => "LATEST",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionStatus {
    Disabled,
    Checking,
    /// Koma está preparando o lanzando su propio proceso Suwayomi.
    Starting,
    Connected {
        name: String,
        version: String,
    },
    Disconnected(String),
    Error(String),
}

impl ConnectionStatus {
    pub fn is_connected(&self) -> bool {
        matches!(self, Self::Connected { .. })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub text: String,
    pub error: bool,
}

/// Acción en curso o completada sobre una extensión del servidor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtensionAction {
    Install,
    Update,
    Uninstall,
}

impl ExtensionAction {
    fn patch(self) -> Value {
        match self {
            Self::Install => json!({ "install": true }),
            Self::Update => json!({ "update": true }),
            Self::Uninstall => json!({ "uninstall": true }),
        }
    }

    fn progress_text(self) -> &'static str {
        match self {
            Self::Install => "Instalando extensión en el servidor...",
            Self::Update => "Actualizando extensión en el servidor...",
            Self::Uninstall => "Desinstalando extensión en el servidor...",
        }
    }

    fn done_text(self, name: &str) -> String {
        match self {
            Self::Install => format!("Extensión instalada: {name}"),
            Self::Update => format!("Extensión actualizada: {name}"),
            Self::Uninstall => format!("Extensión desinstalada: {name}"),
        }
    }
}

// ---------------------------------------------------------------------------
// Cliente HTTP/GraphQL
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct GraphQlEnvelope<T> {
    data: Option<T>,
    #[serde(default)]
    errors: Vec<GraphQlError>,
}

#[derive(Debug, Deserialize)]
struct GraphQlError {
    message: String,
}

#[derive(Debug, Deserialize)]
struct AboutResponse {
    #[serde(rename = "aboutServer")]
    about_server: ServerAbout,
}

#[derive(Debug, Deserialize)]
struct NodeList<T> {
    nodes: Vec<T>,
}

#[derive(Debug, Deserialize)]
struct SourcesResponse {
    sources: NodeList<Source>,
}

#[derive(Debug, Deserialize)]
struct ExtensionStoresResponse {
    #[serde(rename = "extensionStores")]
    extension_stores: NodeList<ExtensionStore>,
}

#[derive(Debug, Deserialize)]
struct ExtensionsResponse {
    extensions: NodeList<Extension>,
}

#[derive(Debug, Deserialize)]
struct FetchSourceMangaResponse {
    #[serde(rename = "fetchSourceManga")]
    payload: Option<SourceMangaPage>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FetchMangaAndChaptersPayload {
    manga: MangaSummary,
    #[serde(default)]
    chapters: Vec<Chapter>,
}

#[derive(Debug, Deserialize)]
struct FetchMangaAndChaptersResponse {
    #[serde(rename = "fetchMangaAndChapters")]
    payload: Option<FetchMangaAndChaptersPayload>,
}

#[derive(Debug, Deserialize)]
struct FetchChapterPagesPayload {
    #[serde(default)]
    pages: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct FetchChapterPagesResponse {
    #[serde(rename = "fetchChapterPages")]
    payload: Option<FetchChapterPagesPayload>,
}

const Q_ABOUT: &str = "query KomaAbout { aboutServer { name version } }";

const Q_SOURCES: &str = "query KomaSources { sources { nodes { id name displayName lang iconUrl supportsLatest contentWarning extension { pkgName } } } }";

const Q_EXTENSION_STORES: &str =
    "query KomaExtensionStores { extensionStores { nodes { name badgeLabel indexUrl isLegacy } } }";

const Q_EXTENSIONS: &str = "query KomaExtensions { extensions { nodes { pkgName name lang versionName iconUrl isInstalled hasUpdate isObsolete storeIndexUrl contentWarning } } }";

const M_FETCH_EXTENSIONS: &str = "mutation KomaFetchExtensions($input: FetchExtensionsInput!) { fetchExtensions(input: $input) { extensionStores { indexUrl } } }";

const M_ADD_EXTENSION_STORE: &str = "mutation KomaAddExtensionStore($input: AddExtensionStoreInput!) { addExtensionStore(input: $input) { extensionStore { indexUrl name } } }";

const M_REMOVE_EXTENSION_STORE: &str = "mutation KomaRemoveExtensionStore($input: RemoveExtensionStoreInput!) { removeExtensionStore(input: $input) { extensionStore { indexUrl } } }";

const M_UPDATE_EXTENSION: &str = "mutation KomaUpdateExtension($input: UpdateExtensionInput!) { updateExtension(input: $input) { extension { pkgName isInstalled hasUpdate versionName } } }";

const M_FETCH_SOURCE_MANGA: &str = "mutation KomaFetchSourceManga($input: FetchSourceMangaInput!) { fetchSourceManga(input: $input) { mangas { id title thumbnailUrl author artist description genre status sourceId } hasNextPage } }";

const M_FETCH_MANGA_AND_CHAPTERS: &str = "mutation KomaFetchMangaAndChapters($input: FetchMangaAndChaptersInput!) { fetchMangaAndChapters(input: $input) { manga { id title thumbnailUrl author artist description genre status sourceId } chapters { id name chapterNumber scanlator pageCount sourceOrder isDownloaded uploadDate } } }";

const M_FETCH_CHAPTER_PAGES: &str = "mutation KomaFetchChapterPages($input: FetchChapterPagesInput!) { fetchChapterPages(input: $input) { pages chapter { id pageCount } } }";

const Q_DOWNLOADS: &str = "query KomaDownloads { downloadStatus { state queue { state progress chapter { id name } manga { title } } } chapters(condition: { isDownloaded: true }, orderBy: ID) { nodes { id manga { id title thumbnailUrl author artist description genre status sourceId } } } }";

const Q_DOWNLOAD_QUEUE: &str = "query KomaDownloadQueue { downloadStatus { state queue { state progress chapter { id name } manga { title } } } }";

const Q_STORED_MANGA: &str = "query KomaStoredManga($id: Int!) { manga(id: $id) { id title thumbnailUrl author artist description genre status sourceId } chapters(condition: { mangaId: $id }, orderBy: SOURCE_ORDER) { nodes { id name chapterNumber scanlator pageCount sourceOrder isDownloaded uploadDate } } }";

const M_ENQUEUE: &str = "mutation KomaEnqueue($ids: [Int!]!) { enqueueChapterDownloads(input: { ids: $ids }) { clientMutationId } }";
const M_DEQUEUE: &str = "mutation KomaDequeue($ids: [Int!]!) { dequeueChapterDownloads(input: { ids: $ids }) { clientMutationId } }";
const M_DELETE_DOWNLOADS: &str = "mutation KomaDeleteDownloads($ids: [Int!]!) { deleteDownloadedChapters(input: { ids: $ids }) { clientMutationId } }";
const M_START_DOWNLOADER: &str =
    "mutation KomaStartDownloader { startDownloader(input: {}) { clientMutationId } }";

const REPOS_MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);

fn build_http_client(
    connect_timeout: Duration,
    request_timeout: Duration,
) -> Result<reqwest::blocking::Client, SuwayomiError> {
    reqwest::blocking::Client::builder()
        .connect_timeout(connect_timeout)
        .timeout(request_timeout)
        .user_agent(concat!("Koma/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|error| {
            SuwayomiError::Network(format!("No se pudo inicializar el cliente HTTP: {error}"))
        })
}

/// Cliente bloqueante para las descargas de imágenes; debe usarse en hilos de
/// trabajo, nunca en el hilo de UI.
pub fn image_client() -> Result<reqwest::blocking::Client, SuwayomiError> {
    static CLIENT: OnceLock<reqwest::blocking::Client> = OnceLock::new();
    shared_client(&CLIENT, IMAGE_CONNECT_TIMEOUT, IMAGE_REQUEST_TIMEOUT)
}

/// Un cliente por uso: cada uno trae su hilo y sus conexiones abiertas.
fn shared_client(
    cell: &OnceLock<reqwest::blocking::Client>,
    connect_timeout: Duration,
    request_timeout: Duration,
) -> Result<reqwest::blocking::Client, SuwayomiError> {
    if let Some(client) = cell.get() {
        return Ok(client.clone());
    }
    let client = build_http_client(connect_timeout, request_timeout)?;
    Ok(cell.get_or_init(|| client).clone())
}

fn map_reqwest_error(error: reqwest::Error) -> SuwayomiError {
    if error.is_timeout() {
        SuwayomiError::Network("El servidor no respondió a tiempo.".to_owned())
    } else if error.is_connect() {
        SuwayomiError::Network("No se pudo conectar con el servidor.".to_owned())
    } else {
        SuwayomiError::Network(format!(
            "Error de red al comunicarse con el servidor: {error}"
        ))
    }
}

/// Suwayomi agrega la traza de Java al mensaje: deja solo la causa.
fn clean_graphql_message(message: &str) -> String {
    let line = message.lines().next().unwrap_or_default().trim();
    let cause = match line.strip_prefix("Exception while fetching data (") {
        Some(rest) => rest.split_once(") : ").map_or(rest, |(_, cause)| cause),
        None => line,
    };
    if cause.is_empty() || cause == "null" {
        "Suwayomi tuvo un error interno.".to_owned()
    } else {
        snippet(cause)
    }
}

fn snippet(text: &str) -> String {
    let compact = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if compact.chars().count() <= 200 {
        compact
    } else {
        let mut short: String = compact.chars().take(199).collect();
        short.push('…');
        short
    }
}

#[derive(Clone)]
pub struct SuwayomiClient {
    /// URL base con barra final, para resolver rutas relativas.
    base: Url,
    http: reqwest::blocking::Client,
}

impl SuwayomiClient {
    /// Con cliente y tiempos propios.
    #[cfg(test)]
    pub fn new(
        base_url: &str,
        connect_timeout: Duration,
        request_timeout: Duration,
    ) -> Result<Self, SuwayomiError> {
        let http = build_http_client(connect_timeout, request_timeout)?;
        Self::with_client(base_url, http)
    }

    fn with_client(base_url: &str, http: reqwest::blocking::Client) -> Result<Self, SuwayomiError> {
        let normalized = normalize_server_url(base_url).map_err(SuwayomiError::InvalidUrl)?;
        let base = Url::parse(&format!("{normalized}/"))
            .map_err(|error| SuwayomiError::InvalidUrl(format!("URL inválida: {error}")))?;
        Ok(Self { base, http })
    }

    /// Cliente de API con `API_CONNECT_TIMEOUT` y `API_REQUEST_TIMEOUT`.
    pub fn for_api(base_url: &str) -> Result<Self, SuwayomiError> {
        static CLIENT: OnceLock<reqwest::blocking::Client> = OnceLock::new();
        let http = shared_client(&CLIENT, API_CONNECT_TIMEOUT, API_REQUEST_TIMEOUT)?;
        Self::with_client(base_url, http)
    }

    /// Resuelve una ruta devuelta por Suwayomi contra la base configurada,
    /// conservando una eventual subruta del servidor.
    pub fn resolve_url(&self, raw: &str) -> String {
        resolve_against_base(&self.base, raw).unwrap_or_else(|_| raw.trim().to_owned())
    }

    fn graphql<T: DeserializeOwned>(
        &self,
        query: &str,
        variables: Value,
    ) -> Result<T, SuwayomiError> {
        self.send(query, variables, None)
    }

    /// Como `graphql`, para tareas largas del servidor.
    fn graphql_task<T: DeserializeOwned>(
        &self,
        query: &str,
        variables: Value,
    ) -> Result<T, SuwayomiError> {
        self.send(query, variables, Some(SERVER_TASK_TIMEOUT))
    }

    fn send<T: DeserializeOwned>(
        &self,
        query: &str,
        variables: Value,
        timeout: Option<Duration>,
    ) -> Result<T, SuwayomiError> {
        let endpoint = self
            .base
            .join("api/graphql")
            .map_err(|error| SuwayomiError::InvalidUrl(format!("URL inválida: {error}")))?;
        let body = json!({ "query": query, "variables": variables });

        let mut request = self.http.post(endpoint).json(&body);
        if let Some(timeout) = timeout {
            request = request.timeout(timeout);
        }
        let response = request.send().map_err(map_reqwest_error)?;

        let status = response.status();
        let text = response.text().map_err(map_reqwest_error)?;

        if !status.is_success() {
            let code = status.as_u16();
            let message = if code == 401 {
                "El servidor requiere autenticación (HTTP 401). Koma todavía no soporta Basic Auth."
                    .to_owned()
            } else {
                format!("El servidor respondió HTTP {code}: {}", snippet(&text))
            };
            return Err(SuwayomiError::Http {
                status: code,
                message,
            });
        }

        let envelope: GraphQlEnvelope<T> = serde_json::from_str(&text).map_err(|error| {
            SuwayomiError::Parse(format!("Respuesta GraphQL inválida: {error}"))
        })?;

        if !envelope.errors.is_empty() {
            let message = envelope
                .errors
                .into_iter()
                .map(|error| clean_graphql_message(&error.message))
                .collect::<Vec<_>>()
                .join("; ");
            return Err(SuwayomiError::GraphQl(message));
        }

        envelope.data.ok_or_else(|| {
            SuwayomiError::Parse("La respuesta GraphQL no contiene datos.".to_owned())
        })
    }

    pub fn about(&self) -> Result<ServerAbout, SuwayomiError> {
        let response: AboutResponse = self.graphql(Q_ABOUT, Value::Null)?;
        Ok(response.about_server)
    }

    pub fn sources(&self) -> Result<Vec<Source>, SuwayomiError> {
        let response: SourcesResponse = self.graphql(Q_SOURCES, Value::Null)?;
        Ok(response.sources.nodes)
    }

    pub fn extension_stores(&self) -> Result<Vec<ExtensionStore>, SuwayomiError> {
        let response: ExtensionStoresResponse = self.graphql(Q_EXTENSION_STORES, Value::Null)?;
        Ok(response.extension_stores.nodes)
    }

    pub fn extensions(&self) -> Result<Vec<Extension>, SuwayomiError> {
        let response: ExtensionsResponse = self.graphql(Q_EXTENSIONS, Value::Null)?;
        Ok(response.extensions.nodes)
    }

    pub fn fetch_extensions(&self) -> Result<(), SuwayomiError> {
        self.graphql_task::<Value>(M_FETCH_EXTENSIONS, json!({ "input": {} }))?;
        Ok(())
    }

    /// Repositorios y extensiones que el servidor ya conoce, sin releer los
    /// índices.
    pub fn catalog_snapshot(&self) -> Result<CatalogSnapshot, SuwayomiError> {
        Ok(CatalogSnapshot {
            stores: self.extension_stores()?,
            extensions: self.extensions()?,
            warning: None,
        })
    }

    /// Relee los repositorios y devuelve el catálogo. Un repositorio caído no
    /// impide ver lo que el servidor ya conoce: queda en `warning`.
    pub fn refresh_catalog_snapshot(&self) -> Result<CatalogSnapshot, SuwayomiError> {
        let warning = self.fetch_extensions().err().map(|error| error.to_string());
        Ok(CatalogSnapshot {
            warning,
            ..self.catalog_snapshot()?
        })
    }

    /// Agrega un repositorio (índice `.pb` / `.min.json`) al servidor y
    /// refresca el catálogo de extensiones.
    pub fn add_store(&self, raw_url: &str) -> Result<CatalogSnapshot, SuwayomiError> {
        let url = validate_repo_url(raw_url).map_err(SuwayomiError::InvalidUrl)?;
        self.graphql_task::<Value>(
            M_ADD_EXTENSION_STORE,
            json!({ "input": { "indexUrl": url } }),
        )?;
        self.refresh_catalog_snapshot()
    }

    /// Quita un repositorio del servidor y refresca el catálogo.
    pub fn remove_store(&self, index_url: &str) -> Result<CatalogSnapshot, SuwayomiError> {
        self.graphql_task::<Value>(
            M_REMOVE_EXTENSION_STORE,
            json!({ "input": { "indexUrl": index_url } }),
        )?;
        self.refresh_catalog_snapshot()
    }

    /// Instala, actualiza o desinstala una extensión y devuelve cómo quedó.
    fn update_extension(
        &self,
        pkg_name: &str,
        action: ExtensionAction,
    ) -> Result<Option<ExtensionState>, SuwayomiError> {
        let response: UpdateExtensionResponse = self.graphql_task(
            M_UPDATE_EXTENSION,
            json!({ "input": { "id": pkg_name, "patch": action.patch() } }),
        )?;
        Ok(response.payload.and_then(|payload| payload.extension))
    }

    /// Pide una página del catálogo de una fuente. Suwayomi las cuenta desde 1.
    pub fn fetch_source_manga(
        &self,
        source_id: i64,
        kind: SourceMangaKind,
        page: i32,
        query: Option<&str>,
    ) -> Result<SourceMangaPage, SuwayomiError> {
        // El escalar `Long` de Suwayomi se envía como cadena JSON en las
        // variables GraphQL (igual que se recibe en `sources.id`).
        let input = json!({
            "source": source_id.to_string(),
            "type": kind.as_graphql(),
            "page": page,
            "query": query,
        });
        let response: FetchSourceMangaResponse =
            self.graphql(M_FETCH_SOURCE_MANGA, json!({ "input": input }))?;
        response
            .payload
            .ok_or_else(|| SuwayomiError::Parse("La fuente no devolvió resultados.".to_owned()))
    }

    /// Obtiene el detalle actualizado de una serie y su lista de capítulos.
    pub fn fetch_manga_and_chapters(&self, manga_id: i64) -> Result<MangaDetail, SuwayomiError> {
        let input = json!({
            "id": manga_id,
            "fetchManga": true,
            "fetchChapters": true,
        });
        let response: FetchMangaAndChaptersResponse =
            self.graphql(M_FETCH_MANGA_AND_CHAPTERS, json!({ "input": input }))?;
        let payload = response
            .payload
            .ok_or_else(|| SuwayomiError::Parse("La serie no devolvió datos.".to_owned()))?;
        Ok(MangaDetail {
            manga: payload.manga,
            chapters: payload.chapters,
        })
    }

    /// Serie y capítulos que Suwayomi ya tiene guardados; no usa internet.
    pub fn stored_manga(&self, manga_id: i64) -> Result<MangaDetail, SuwayomiError> {
        let response: StoredMangaResponse =
            self.graphql(Q_STORED_MANGA, json!({ "id": manga_id }))?;
        Ok(MangaDetail {
            manga: response.manga,
            chapters: response.chapters.nodes,
        })
    }

    /// Consulta la fuente y, si no responde, usa lo guardado. El segundo valor
    /// es el error de la fuente cuando se recurrió a lo guardado.
    pub fn manga_or_stored(
        &self,
        manga_id: i64,
    ) -> Result<(MangaDetail, Option<String>), SuwayomiError> {
        match self.fetch_manga_and_chapters(manga_id) {
            Ok(detail) => Ok((detail, None)),
            Err(error) => match self.stored_manga(manga_id) {
                Ok(detail) if !detail.chapters.is_empty() => Ok((detail, Some(error.to_string()))),
                _ => Err(error),
            },
        }
    }

    pub fn downloads(&self) -> Result<DownloadSnapshot, SuwayomiError> {
        let response: DownloadsResponse = self.graphql(Q_DOWNLOADS, Value::Null)?;
        Ok(response.into())
    }

    /// Solo el estado de la cola: se consulta cada segundo mientras baja algo.
    pub fn download_queue(&self) -> Result<DownloadSnapshot, SuwayomiError> {
        let response: DownloadQueueResponse = self.graphql(Q_DOWNLOAD_QUEUE, Value::Null)?;
        Ok(DownloadsResponse {
            download_status: response.download_status,
            chapters: Nodes { nodes: Vec::new() },
        }
        .into())
    }

    pub fn download_action(&self, action: &DownloadAction) -> Result<(), SuwayomiError> {
        let (query, variables) = match action {
            DownloadAction::Enqueue(ids) => (M_ENQUEUE, json!({ "ids": ids })),
            DownloadAction::Dequeue(ids) => (M_DEQUEUE, json!({ "ids": ids })),
            DownloadAction::Delete(ids) => (M_DELETE_DOWNLOADS, json!({ "ids": ids })),
            DownloadAction::Resume => (M_START_DOWNLOADER, Value::Null),
        };
        self.graphql::<Value>(query, variables).map(|_| ())
    }

    /// Obtiene las URLs de páginas de un capítulo, ya resueltas contra la base
    /// del servidor.
    pub fn fetch_chapter_pages(&self, chapter_id: i64) -> Result<Vec<String>, SuwayomiError> {
        let response: FetchChapterPagesResponse = self.graphql(
            M_FETCH_CHAPTER_PAGES,
            json!({ "input": { "chapterId": chapter_id } }),
        )?;
        let payload = response
            .payload
            .ok_or_else(|| SuwayomiError::Parse("El capítulo no devolvió páginas.".to_owned()))?;
        Ok(payload
            .pages
            .iter()
            // La URL lleva el orden del capítulo, no su ID. El fragmento no
            // viaja al servidor, pero distingue el capítulo en la caché.
            .map(|raw| format!("{}#{chapter_id}", self.resolve_url(raw)))
            .collect())
    }
}

fn resolve_against_base(base: &Url, raw: &str) -> Result<String, SuwayomiError> {
    let raw = raw.trim();
    if raw.starts_with("http://") || raw.starts_with("https://") {
        return Ok(raw.to_owned());
    }
    let relative = raw.trim_start_matches('/');
    base.join(relative)
        .map(|url| url.to_string())
        .map_err(|error| SuwayomiError::InvalidUrl(format!("URL relativa inválida: {error}")))
}

/// Ruta de la portada de una serie: la misma que Suwayomi da en `thumbnailUrl`.
pub fn thumbnail_path(manga_id: i64) -> String {
    format!("/api/v1/manga/{manga_id}/thumbnail")
}

/// Resuelve una URL de imagen devuelta por Suwayomi contra la base del servidor.
pub fn resolve_image_url(base_url: &str, raw: &str) -> Option<String> {
    let normalized = normalize_server_url(base_url).ok()?;
    let base = Url::parse(&format!("{normalized}/")).ok()?;
    resolve_against_base(&base, raw).ok()
}

/// Descarga bytes de una URL absoluta usando un cliente de imágenes con
/// timeouts explícitos.
pub fn get_absolute_bytes(
    http: &reqwest::blocking::Client,
    url: &str,
) -> Result<Vec<u8>, SuwayomiError> {
    let response = http.get(url).send().map_err(map_reqwest_error)?;
    let status = response.status();
    if !status.is_success() {
        return Err(SuwayomiError::Http {
            status: status.as_u16(),
            message: format!("No se pudo descargar la imagen (HTTP {}).", status.as_u16()),
        });
    }
    let bytes = response.bytes().map_err(map_reqwest_error)?;
    if bytes.len() > MAX_REMOTE_IMAGE_BYTES {
        return Err(SuwayomiError::Parse(format!(
            "La imagen remota supera el límite de {} MiB.",
            MAX_REMOTE_IMAGE_BYTES / (1024 * 1024)
        )));
    }
    Ok(bytes.to_vec())
}

/// Descarga una imagen remota creando un cliente con timeouts de imagen.
pub fn download_image_bytes(url: &str) -> Result<Vec<u8>, SuwayomiError> {
    let http = image_client()?;
    get_absolute_bytes(&http, url)
}

// ---------------------------------------------------------------------------
// Coordinador de operaciones en segundo plano
// ---------------------------------------------------------------------------

struct StartedServer {
    about: ServerAbout,
    process: Option<ManagedProcess>,
}

enum SwEvent {
    StartProgress {
        generation: u64,
        epoch: u64,
        message: String,
    },
    StartFinished {
        generation: u64,
        epoch: u64,
        base_url: String,
        result: Result<StartedServer, String>,
    },
    Probe {
        generation: u64,
        epoch: u64,
        base_url: String,
        result: Result<ServerAbout, SuwayomiError>,
    },
    Catalog {
        generation: u64,
        epoch: u64,
        base_url: String,
        result: Result<CatalogSnapshot, SuwayomiError>,
    },
    Sources {
        generation: u64,
        epoch: u64,
        base_url: String,
        result: Result<Vec<Source>, SuwayomiError>,
    },
    StoreAction {
        generation: u64,
        base_url: String,
        success_message: &'static str,
        result: Result<CatalogSnapshot, SuwayomiError>,
    },
    InstallDone {
        generation: u64,
        base_url: String,
        package: String,
        action: ExtensionAction,
        result: Result<Option<ExtensionState>, SuwayomiError>,
    },
}

/// Sin Explorar, capítulos en línea ni descargas durante este tiempo, se
/// apaga el Suwayomi que lanzó Koma.
const IDLE_STOP: Duration = Duration::from_secs(20 * 60);

/// Estado y operaciones de Suwayomi compartidos entre Repositorios y Explorar.
///
/// Todas las llamadas de red y la gestión del proceso externo se ejecutan en
/// un [`BgPool`] interno y se aplican en `poll`, llamado desde el hilo de UI
/// una vez por frame.
pub struct SuwayomiController {
    pub config: SuwayomiConfig,
    pub status: ConnectionStatus,
    /// Detalle del arranque en curso (descarga, lanzamiento, espera).
    pub startup_detail: Option<String>,
    pub stores: Vec<ExtensionStore>,
    pub extensions: Vec<Extension>,
    pub sources: Vec<Source>,
    pub catalog_loading: bool,
    pub catalog_error: Option<String>,
    pub sources_loading: bool,
    pub sources_error: Option<String>,
    pub store_busy: bool,
    quiet_store: bool,
    /// Hay (o se está por agregar) un repositorio de extensiones: sin eso
    /// Koma no arranca Suwayomi por su cuenta.
    has_repo: bool,
    pub busy_extensions: HashSet<String>,
    pub notices: Vec<Notice>,

    suwayomi_dir: PathBuf,
    managed: Option<ManagedProcess>,
    /// Cierre en curso: el arranque siguiente espera a que libere los datos.
    stopping: Option<std::thread::JoinHandle<()>>,
    last_used: Instant,
    idle_stopped: bool,
    generation: u64,
    probe_epoch: u64,
    catalog_epoch: u64,
    /// El catálogo cambió mientras se cargaba: hay que volver a leerlo.
    catalog_stale: bool,
    sources_epoch: u64,
    tx: Sender<SwEvent>,
    rx: Receiver<SwEvent>,
    pool: BgPool,
    /// Aparte, para que una instalación larga no frene las listas.
    install_pool: BgPool,
}

impl SuwayomiController {
    pub fn new(config: SuwayomiConfig, suwayomi_dir: PathBuf) -> Self {
        let config = normalize_config(config);
        let status = if config.enabled {
            ConnectionStatus::Disconnected("Sin comprobar todavía.".to_owned())
        } else {
            ConnectionStatus::Disabled
        };
        let (tx, rx) = mpsc::channel();

        Self {
            config,
            status,
            startup_detail: None,
            stores: Vec::new(),
            extensions: Vec::new(),
            sources: Vec::new(),
            catalog_loading: false,
            catalog_error: None,
            sources_loading: false,
            sources_error: None,
            store_busy: false,
            quiet_store: false,
            has_repo: saved_repo(&suwayomi_dir),
            busy_extensions: HashSet::new(),
            notices: Vec::new(),
            suwayomi_dir,
            managed: None,
            stopping: None,
            last_used: Instant::now(),
            idle_stopped: false,
            generation: 0,
            probe_epoch: 0,
            catalog_epoch: 0,
            catalog_stale: false,
            sources_epoch: 0,
            tx,
            rx,
            pool: BgPool::new(3, "suwayomi"),
            install_pool: BgPool::new(2, "suwayomi-install"),
        }
    }

    /// Detiene el proceso Suwayomi lanzado por Koma, si sigue vivo.
    pub fn shutdown(&mut self) {
        if let Some(mut process) = self.managed.take() {
            process.stop();
        }
        if let Some(stopping) = self.stopping.take() {
            let _ = stopping.join();
        }
    }

    /// El usuario pidió un repositorio que todavía no quedó agregado.
    pub fn expect_repo(&mut self) {
        self.has_repo = true;
    }

    /// Vale la pena mostrar el estado del servidor: hay repositorio, se está
    /// iniciando o lo administra otro.
    pub fn in_use(&self) -> bool {
        self.has_repo
            || matches!(self.status, ConnectionStatus::Starting)
            || local_server_port(&self.config.url).is_none()
    }

    fn remember_repo(&mut self, has_repo: bool) {
        self.has_repo = has_repo;
        // Si no se puede guardar, el próximo inicio decide con lo anterior.
        let _ = std::fs::create_dir_all(&self.suwayomi_dir);
        let _ = std::fs::write(
            self.suwayomi_dir.join(HAS_REPO_FILE),
            if has_repo { "si" } else { "no" },
        );
    }

    pub fn is_idle_stopped(&self) -> bool {
        self.idle_stopped
    }

    /// Apaga el proceso propio tras `IDLE_STOP` sin uso, sin borrar lo ya
    /// cargado. `wanted`: hay algo a la vista que lo necesita (y lo vuelve a
    /// arrancar). `busy`: trabajo en curso que solo impide apagarlo.
    pub fn tick_idle(&mut self, ctx: &Context, wanted: bool, busy: bool, now: Instant) {
        if wanted && self.idle_stopped {
            self.wake(ctx, now);
        }
        if wanted || busy || self.managed.is_none() || !self.status.is_connected() {
            self.last_used = now;
            return;
        }
        let idle = now.saturating_duration_since(self.last_used);
        if idle < IDLE_STOP {
            ctx.request_repaint_after(IDLE_STOP - idle);
            return;
        }
        self.stop_managed_async();
        self.bump_all();
        self.reset_operation_state();
        self.idle_stopped = true;
        self.status = ConnectionStatus::Disconnected("Apagado tras 20 minutos sin uso.".to_owned());
        ctx.request_repaint();
    }

    /// Vuelve a arrancar el Suwayomi apagado por falta de uso.
    pub fn wake(&mut self, ctx: &Context, now: Instant) {
        if self.idle_stopped {
            self.last_used = now;
            self.start_managed(ctx);
            ctx.request_repaint();
        }
    }

    fn stop_managed_async(&mut self) {
        if let Some(process) = self.managed.take() {
            // El cierre ordenado puede tardar unos segundos; no bloquear la UI.
            let previous = self.stopping.take();
            self.stopping = Some(std::thread::spawn(move || {
                drop(process);
                if let Some(previous) = previous {
                    let _ = previous.join();
                }
            }));
        }
    }

    /// Aplica una configuración ya validada y reinicia el estado de conexión.
    /// No inicia sondeo por sí solo.
    pub fn apply_config(&mut self, config: SuwayomiConfig) {
        self.stop_managed_async();
        self.idle_stopped = false;
        self.config = normalize_config(config);
        self.bump_all();
        self.stores.clear();
        self.extensions.clear();
        self.sources.clear();
        self.catalog_loading = false;
        self.catalog_error = None;
        self.sources_loading = false;
        self.sources_error = None;
        self.store_busy = false;
        self.busy_extensions.clear();
        self.notices.clear();
        self.startup_detail = None;
        self.status = if self.config.enabled {
            ConnectionStatus::Disconnected("Sin comprobar todavía.".to_owned())
        } else {
            ConnectionStatus::Disabled
        };
    }

    fn bump_all(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.probe_epoch = self.probe_epoch.wrapping_add(1);
        self.catalog_epoch = self.catalog_epoch.wrapping_add(1);
        self.sources_epoch = self.sources_epoch.wrapping_add(1);
    }

    fn reset_operation_state(&mut self) {
        self.catalog_loading = false;
        self.catalog_error = None;
        self.sources_loading = false;
        self.sources_error = None;
        self.store_busy = false;
        self.busy_extensions.clear();
        self.notices.clear();
    }

    fn is_current(&self, generation: u64, base_url: &str) -> bool {
        generation == self.generation && base_url == self.config.url
    }

    /// Indica si la URL configurada es local y Koma puede lanzar Suwayomi.
    pub fn can_start_locally(&self) -> bool {
        self.config.enabled && local_server_port(&self.config.url).is_some()
    }

    /// Indica si Koma tiene un proceso Suwayomi propio en ejecución.
    pub fn is_managed_running(&self) -> bool {
        self.managed.is_some()
    }

    /// Inicia Suwayomi de forma manual aunque `auto_start` esté desactivado.
    ///
    /// Solo aplica a servidores locales: las URLs remotas se conectan solas al
    /// sondear y no pueden ser lanzadas ni detenidas por Koma.
    pub fn start_server(&mut self, ctx: &Context) -> Result<(), String> {
        if !self.config.enabled {
            return Err("Activá primero el servidor Suwayomi.".to_owned());
        }
        if local_server_port(&self.config.url).is_none() {
            return Err("Solo se puede iniciar un servidor Suwayomi local.".to_owned());
        }
        if matches!(self.status, ConnectionStatus::Starting) || self.status.is_connected() {
            return Ok(());
        }
        if self
            .managed
            .as_mut()
            .is_some_and(|process| process.try_wait().is_some())
        {
            self.managed = None;
        }
        self.start_managed(ctx);
        Ok(())
    }

    /// Detiene el proceso Suwayomi lanzado por Koma sin cerrar la aplicación.
    pub fn stop_server(&mut self, ctx: &Context) -> Result<(), String> {
        let can_stop = self.managed.is_some() || matches!(self.status, ConnectionStatus::Starting);
        if !can_stop {
            return Err(
                "No hay un proceso Suwayomi administrado por Koma en ejecución.".to_owned(),
            );
        }
        self.stop_managed_async();
        self.bump_all();
        self.reset_operation_state();
        self.startup_detail = None;
        self.stores.clear();
        self.extensions.clear();
        self.sources.clear();
        self.status = if self.config.enabled {
            ConnectionStatus::Disconnected("Servidor detenido.".to_owned())
        } else {
            ConnectionStatus::Disabled
        };
        ctx.request_repaint();
        Ok(())
    }

    /// Sondea el servidor al arrancar sólo si la conexión está activada.
    /// Si el arranque automático está habilitado y la URL es local, lanza
    /// Suwayomi cuando no está corriendo.
    pub fn probe_if_enabled(&mut self, ctx: &Context) {
        if self.config.enabled {
            self.probe(ctx);
        }
    }

    /// Comprueba la conexión con `aboutServer` y, si responde, recarga
    /// repositorios, extensiones y fuentes en segundo plano. Si está activado
    /// el arranque automático y no hay ningún Suwayomi local respondiendo,
    /// prepara y lanza el proceso administrado por Koma.
    pub fn probe(&mut self, ctx: &Context) {
        if !self.config.enabled {
            self.status = ConnectionStatus::Disabled;
            self.startup_detail = None;
            return;
        }
        if matches!(self.status, ConnectionStatus::Starting) {
            return;
        }

        if self
            .managed
            .as_mut()
            .is_some_and(|process| process.try_wait().is_some())
        {
            self.managed = None;
        }
        let managed_alive = self.managed.is_some();
        let can_manage = self.config.auto_start
            && self.has_repo
            && local_server_port(&self.config.url).is_some();

        if can_manage && !managed_alive {
            self.start_managed(ctx);
            return;
        }

        let client = match SuwayomiClient::for_api(&self.config.url) {
            Ok(client) => client,
            Err(error) => {
                self.status = ConnectionStatus::Error(error.to_string());
                return;
            }
        };

        self.bump_all();
        self.reset_operation_state();
        self.startup_detail = None;
        self.status = ConnectionStatus::Checking;

        let generation = self.generation;
        let epoch = self.probe_epoch;
        let base_url = self.config.url.clone();
        let tx = self.tx.clone();
        let ctx = ctx.clone();

        self.pool.spawn(move || {
            let result = client.about();
            let _ = tx.send(SwEvent::Probe {
                generation,
                epoch,
                base_url,
                result,
            });
            ctx.request_repaint();
        });
    }

    fn start_managed(&mut self, ctx: &Context) {
        let client = match SuwayomiClient::for_api(&self.config.url) {
            Ok(client) => client,
            Err(error) => {
                self.status = ConnectionStatus::Error(error.to_string());
                return;
            }
        };

        self.bump_all();
        self.reset_operation_state();
        self.idle_stopped = false;
        let stopping = self.stopping.take();
        self.status = ConnectionStatus::Starting;
        self.startup_detail = Some("Preparando Suwayomi...".to_owned());

        let generation = self.generation;
        let epoch = self.probe_epoch;
        let base_url = self.config.url.clone();
        let config = self.config.clone();
        let suwayomi_dir = self.suwayomi_dir.clone();
        let tx = self.tx.clone();
        let progress_tx = self.tx.clone();
        let progress_ctx = ctx.clone();
        let ctx = ctx.clone();

        self.pool.spawn(move || {
            let mut report = |message: String| {
                let _ = progress_tx.send(SwEvent::StartProgress {
                    generation,
                    epoch,
                    message,
                });
                progress_ctx.request_repaint();
            };
            if let Some(stopping) = stopping {
                let _ = stopping.join();
            }
            let result =
                launch_managed_server(&config, &base_url, &suwayomi_dir, &client, &mut report);
            let _ = tx.send(SwEvent::StartFinished {
                generation,
                epoch,
                base_url,
                result,
            });
            ctx.request_repaint();
        });
    }

    /// Guarda qué servidor releyó los repositorios, y cuándo por su fecha.
    fn repos_stamp(&self) -> PathBuf {
        self.suwayomi_dir.join("repos-leidos")
    }

    /// Releer los repositorios sale a internet: al conectar, una vez al día.
    fn repos_due(&self) -> bool {
        let stamp = self.repos_stamp();
        let fresh = std::fs::metadata(&stamp)
            .and_then(|metadata| metadata.modified())
            .ok()
            .and_then(|modified| modified.elapsed().ok())
            .is_some_and(|age| age < REPOS_MAX_AGE);
        !fresh || std::fs::read_to_string(stamp).ok().as_deref() != Some(&self.config.url)
    }

    /// Hace que el servidor relea los repositorios y descarga el catálogo.
    pub fn refresh_catalog(&mut self, ctx: &Context) {
        self.load_catalog(ctx, true);
    }

    /// Vuelve a pedir extensiones y fuentes tras un cambio en el servidor. Si
    /// ya hay una carga en curso no la descarta: se repite al terminar.
    fn reload_lists(&mut self, ctx: &Context) {
        if self.catalog_loading {
            self.catalog_stale = true;
        } else {
            self.load_catalog(ctx, false);
        }
        self.refresh_sources(ctx);
    }

    fn load_catalog(&mut self, ctx: &Context, reread_repos: bool) {
        if !self.config.enabled || !self.status.is_connected() {
            return;
        }
        let client = match SuwayomiClient::for_api(&self.config.url) {
            Ok(client) => client,
            Err(error) => {
                self.catalog_error = Some(error.to_string());
                return;
            }
        };

        self.catalog_epoch = self.catalog_epoch.wrapping_add(1);
        self.catalog_loading = true;
        self.catalog_stale = false;
        self.catalog_error = None;

        let generation = self.generation;
        let epoch = self.catalog_epoch;
        let base_url = self.config.url.clone();
        let tx = self.tx.clone();
        let ctx = ctx.clone();

        let stamp = self.repos_stamp();
        self.pool.spawn(move || {
            // Un servidor con repositorios y sin catálogo los relee igual.
            let known = (!reread_repos).then(|| client.catalog_snapshot());
            let result = match known {
                Some(Ok(snapshot))
                    if snapshot.stores.is_empty() || !snapshot.extensions.is_empty() =>
                {
                    Ok(snapshot)
                }
                Some(Err(error)) => Err(error),
                _ => {
                    let fresh = client.refresh_catalog_snapshot();
                    if fresh.as_ref().is_ok_and(|s| s.warning.is_none()) {
                        if let Some(dir) = stamp.parent() {
                            let _ = std::fs::create_dir_all(dir);
                        }
                        let _ = std::fs::write(&stamp, &base_url);
                    }
                    fresh
                }
            };
            let _ = tx.send(SwEvent::Catalog {
                generation,
                epoch,
                base_url,
                result,
            });
            ctx.request_repaint();
        });
    }

    /// Descarga la lista de fuentes instaladas en el servidor.
    pub fn refresh_sources(&mut self, ctx: &Context) {
        if !self.config.enabled || !self.status.is_connected() {
            return;
        }
        let client = match SuwayomiClient::for_api(&self.config.url) {
            Ok(client) => client,
            Err(error) => {
                self.sources_error = Some(error.to_string());
                return;
            }
        };

        self.sources_epoch = self.sources_epoch.wrapping_add(1);
        self.sources_loading = true;
        self.sources_error = None;

        let generation = self.generation;
        let epoch = self.sources_epoch;
        let base_url = self.config.url.clone();
        let tx = self.tx.clone();
        let ctx = ctx.clone();

        self.pool.spawn(move || {
            let result = client.sources();
            let _ = tx.send(SwEvent::Sources {
                generation,
                epoch,
                base_url,
                result,
            });
            ctx.request_repaint();
        });
    }

    /// Agrega una URL de repositorio directamente al servidor Suwayomi.
    /// Como [`Self::add_store`] pero sin avisos: la primera apertura muestra
    /// el estado en pantalla y, sin conexión, reintenta sola.
    pub fn add_store_quietly(&mut self, raw_url: &str, ctx: &Context) -> Result<(), String> {
        let notices = self.notices.len();
        self.add_store(raw_url, ctx)?;
        self.notices.truncate(notices);
        self.quiet_store = true;
        Ok(())
    }

    pub fn add_store(&mut self, raw_url: &str, ctx: &Context) -> Result<(), String> {
        self.ensure_connected()?;
        if self.store_busy {
            return Err("Ya hay una operación de repositorios en curso.".to_owned());
        }
        let url = validate_repo_url(raw_url)?;
        let client =
            SuwayomiClient::for_api(&self.config.url).map_err(|error| error.to_string())?;

        self.store_busy = true;
        self.quiet_store = false;
        self.notices.push(Notice {
            text: "Agregando repositorio al servidor...".to_owned(),
            error: false,
        });

        let generation = self.generation;
        let base_url = self.config.url.clone();
        let tx = self.tx.clone();
        let ctx = ctx.clone();

        self.pool.spawn(move || {
            let result = client.add_store(&url);
            let _ = tx.send(SwEvent::StoreAction {
                generation,
                base_url,
                success_message: "Repositorio agregado y catálogo de extensiones actualizado.",
                result,
            });
            ctx.request_repaint();
        });
        Ok(())
    }

    /// Quita un repositorio del servidor Suwayomi.
    pub fn remove_store(&mut self, index_url: &str, ctx: &Context) -> Result<(), String> {
        self.ensure_connected()?;
        if self.store_busy {
            return Err("Ya hay una operación de repositorios en curso.".to_owned());
        }
        let index_url = index_url.trim().to_owned();
        if index_url.is_empty() {
            return Err("El repositorio no tiene URL.".to_owned());
        }
        let client =
            SuwayomiClient::for_api(&self.config.url).map_err(|error| error.to_string())?;

        self.store_busy = true;
        self.notices.push(Notice {
            text: "Quitando repositorio del servidor...".to_owned(),
            error: false,
        });

        let generation = self.generation;
        let base_url = self.config.url.clone();
        let tx = self.tx.clone();
        let ctx = ctx.clone();

        self.pool.spawn(move || {
            let result = client.remove_store(&index_url);
            let _ = tx.send(SwEvent::StoreAction {
                generation,
                base_url,
                success_message: "Repositorio quitado del servidor.",
                result,
            });
            ctx.request_repaint();
        });
        Ok(())
    }

    /// Instala o actualiza una extensión en el servidor.
    pub fn install_extension(
        &mut self,
        package: &str,
        update: bool,
        ctx: &Context,
    ) -> Result<(), String> {
        let action = if update {
            ExtensionAction::Update
        } else {
            ExtensionAction::Install
        };
        self.run_extension_action(package, action, ctx)
    }

    /// Desinstala una extensión del servidor.
    pub fn uninstall_extension(&mut self, package: &str, ctx: &Context) -> Result<(), String> {
        self.run_extension_action(package, ExtensionAction::Uninstall, ctx)
    }

    /// Actualiza todas las extensiones instaladas que tengan actualización.
    pub fn update_all_extensions(&mut self, ctx: &Context) -> Result<usize, String> {
        self.ensure_connected()?;
        let packages: Vec<String> = self
            .extensions
            .iter()
            .filter(|extension| {
                extension.is_installed
                    && extension.has_update
                    && !self.busy_extensions.contains(&extension.pkg_name)
            })
            .map(|extension| extension.pkg_name.clone())
            .collect();
        // El aviso único lo muestra la vista, no uno por extensión.
        let shown = self.notices.len();
        let mut queued = 0;
        for package in packages {
            if self.install_extension(&package, true, ctx).is_ok() {
                queued += 1;
            }
        }
        self.notices.truncate(shown);
        Ok(queued)
    }

    fn run_extension_action(
        &mut self,
        package: &str,
        action: ExtensionAction,
        ctx: &Context,
    ) -> Result<(), String> {
        self.ensure_connected()?;
        if self.busy_extensions.contains(package) {
            return Err("La extensión ya tiene una operación en curso.".to_owned());
        }
        let client =
            SuwayomiClient::for_api(&self.config.url).map_err(|error| error.to_string())?;

        let package = package.to_owned();
        self.busy_extensions.insert(package.clone());
        self.notices.push(Notice {
            text: action.progress_text().to_owned(),
            error: false,
        });

        let generation = self.generation;
        let base_url = self.config.url.clone();
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        let worker_package = package.clone();

        self.install_pool.spawn(move || {
            let result = client.update_extension(&worker_package, action);
            let _ = tx.send(SwEvent::InstallDone {
                generation,
                base_url,
                package: worker_package,
                action,
                result,
            });
            ctx.request_repaint();
        });
        Ok(())
    }

    /// Retira los avisos pendientes para convertirlos en toasts en la UI.
    pub fn take_notices(&mut self) -> Vec<Notice> {
        std::mem::take(&mut self.notices)
    }

    fn ensure_connected(&self) -> Result<(), String> {
        if !self.config.enabled {
            return Err("La conexión con Suwayomi está desactivada.".to_owned());
        }
        if !self.status.is_connected() {
            return Err("Conectá primero con el servidor Suwayomi.".to_owned());
        }
        Ok(())
    }

    /// Aplica los eventos recibidos de los hilos de trabajo. Llamar una vez por
    /// frame desde el hilo de UI.
    pub fn poll(&mut self, ctx: &Context) {
        while let Ok(event) = self.rx.try_recv() {
            match event {
                SwEvent::StartProgress {
                    generation,
                    epoch,
                    message,
                } => {
                    if generation != self.generation
                        || epoch != self.probe_epoch
                        || !matches!(self.status, ConnectionStatus::Starting)
                    {
                        continue;
                    }
                    self.startup_detail = Some(message);
                }
                SwEvent::StartFinished {
                    generation,
                    epoch,
                    base_url,
                    result,
                } => {
                    if !self.is_current(generation, &base_url) || epoch != self.probe_epoch {
                        if let Ok(started) = result
                            && let Some(process) = started.process
                        {
                            std::thread::spawn(move || drop(process));
                        }
                        continue;
                    }
                    self.startup_detail = None;
                    match result {
                        Ok(started) => {
                            let StartedServer { about, process } = started;
                            if let Some(process) = process
                                && let Some(previous) = self.managed.replace(process)
                            {
                                std::thread::spawn(move || drop(previous));
                            }
                            self.status = ConnectionStatus::Connected {
                                name: about.name,
                                version: about.version,
                            };
                            self.load_catalog(ctx, self.repos_due());
                            self.refresh_sources(ctx);
                        }
                        Err(message) => {
                            self.status = ConnectionStatus::Error(message);
                        }
                    }
                }
                SwEvent::Probe {
                    generation,
                    epoch,
                    base_url,
                    result,
                } => {
                    if !self.is_current(generation, &base_url) || epoch != self.probe_epoch {
                        continue;
                    }
                    match result {
                        Ok(about) => {
                            self.status = ConnectionStatus::Connected {
                                name: about.name,
                                version: about.version,
                            };
                            self.load_catalog(ctx, self.repos_due());
                            self.refresh_sources(ctx);
                        }
                        Err(error) if error.is_network() => {
                            self.status = ConnectionStatus::Disconnected(error.to_string());
                        }
                        Err(error) => {
                            self.status = ConnectionStatus::Error(error.to_string());
                        }
                    }
                }
                SwEvent::Catalog {
                    generation,
                    epoch,
                    base_url,
                    result,
                } => {
                    if !self.is_current(generation, &base_url) || epoch != self.catalog_epoch {
                        continue;
                    }
                    self.catalog_loading = false;
                    if self.catalog_stale {
                        self.load_catalog(ctx, false);
                        continue;
                    }
                    match result {
                        Ok(snapshot) => self.set_catalog(snapshot),
                        Err(error) => {
                            self.catalog_error = Some(error.to_string());
                            self.mark_disconnected_if_network(&error);
                        }
                    }
                }
                SwEvent::Sources {
                    generation,
                    epoch,
                    base_url,
                    result,
                } => {
                    if !self.is_current(generation, &base_url) || epoch != self.sources_epoch {
                        continue;
                    }
                    self.sources_loading = false;
                    match result {
                        Ok(sources) => {
                            self.sources = sources;
                            self.sources_error = None;
                        }
                        Err(error) => {
                            self.sources_error = Some(error.to_string());
                            self.mark_disconnected_if_network(&error);
                        }
                    }
                }
                SwEvent::StoreAction {
                    generation,
                    base_url,
                    success_message,
                    result,
                } => {
                    if !self.is_current(generation, &base_url) {
                        continue;
                    }
                    self.store_busy = false;
                    let quiet = std::mem::take(&mut self.quiet_store);
                    match result {
                        Ok(snapshot) => {
                            // Una carga anterior en vuelo traería la lista vieja.
                            self.catalog_stale = self.catalog_loading;
                            self.set_catalog(snapshot);
                            if !quiet {
                                self.notices.push(Notice {
                                    text: success_message.to_owned(),
                                    error: false,
                                });
                            }
                        }
                        Err(_) if quiet => self.reload_lists(ctx),
                        Err(error) => self.handle_action_error("Repositorios", error, ctx),
                    }
                }
                SwEvent::InstallDone {
                    generation,
                    base_url,
                    package,
                    action,
                    result,
                } => {
                    if !self.is_current(generation, &base_url) {
                        // Se reconectó durante la operación: las listas nuevas
                        // pueden ser anteriores a su final.
                        if base_url == self.config.url {
                            self.reload_lists(ctx);
                        }
                        continue;
                    }
                    self.busy_extensions.remove(&package);
                    let extension = self
                        .extensions
                        .iter_mut()
                        .find(|extension| extension.pkg_name == package);
                    let name = extension
                        .as_ref()
                        .map_or(package, |extension| extension.name.clone());
                    match result {
                        Ok(state) => {
                            if let Some(extension) = extension {
                                extension.is_installed = action != ExtensionAction::Uninstall;
                                extension.has_update = false;
                                if let Some(state) = state {
                                    extension.is_installed = state.is_installed;
                                    extension.has_update = state.has_update;
                                    extension.version_name = state.version_name;
                                }
                            }
                            self.notices.push(Notice {
                                text: action.done_text(&name),
                                error: false,
                            });
                            self.reload_lists(ctx);
                        }
                        Err(error) => self.handle_action_error(&name, error, ctx),
                    }
                }
            }
        }
    }

    fn set_catalog(&mut self, snapshot: CatalogSnapshot) {
        let CatalogSnapshot {
            mut stores,
            mut extensions,
            warning,
        } = snapshot;
        stores.sort_by(|left, right| {
            left.name
                .to_lowercase()
                .cmp(&right.name.to_lowercase())
                .then_with(|| left.index_url.cmp(&right.index_url))
        });
        extensions.sort_by(|left, right| {
            left.name
                .to_lowercase()
                .cmp(&right.name.to_lowercase())
                .then_with(|| left.pkg_name.cmp(&right.pkg_name))
        });
        self.remember_repo(!stores.is_empty());
        self.stores = stores;
        self.extensions = extensions;
        self.catalog_error = warning;
    }

    fn mark_disconnected_if_network(&mut self, error: &SuwayomiError) {
        if error.is_network() {
            self.status = ConnectionStatus::Disconnected(error.to_string());
        }
    }

    /// Un timeout no dice si el servidor terminó la operación ni si está caído:
    /// las listas se vuelven a pedir y son ellas las que lo confirman.
    fn handle_action_error(&mut self, subject: &str, error: SuwayomiError, ctx: &Context) {
        self.notices.push(Notice {
            text: format!("{subject}: {error}"),
            error: true,
        });
        self.reload_lists(ctx);
    }
}

impl Drop for SuwayomiController {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Comprueba si ya hay un Suwayomi respondiendo; si no, prepara el JAR o
/// ejecutable, lo lanza y espera hasta que `aboutServer` responde.
fn launch_managed_server(
    config: &SuwayomiConfig,
    base_url: &str,
    suwayomi_dir: &Path,
    client: &SuwayomiClient,
    report: &mut dyn FnMut(String),
) -> Result<StartedServer, String> {
    debug_assert_eq!(config.url, base_url);
    if let Ok(about) = client.about() {
        return Ok(StartedServer {
            about,
            process: None,
        });
    }
    if let Some(message) = local_server_port(base_url).and_then(busy_port_message) {
        return Err(message);
    }

    report("Preparando Suwayomi...".to_owned());
    let command = prepare_command(config, suwayomi_dir, report)?;
    report("Iniciando Suwayomi-Server...".to_owned());
    let mut process = ManagedProcess::spawn(command)?;
    report("Esperando a que Suwayomi responda...".to_owned());

    let started = Instant::now();
    let log_path = log_file(suwayomi_dir);
    loop {
        if let Ok(about) = client.about() {
            return Ok(StartedServer {
                about,
                process: Some(process),
            });
        }
        if let Some(status) = process.try_wait() {
            // Otra instancia pudo ganar la carrera por el puerto.
            if let Ok(about) = client.about() {
                return Ok(StartedServer {
                    about,
                    process: None,
                });
            }
            let tail = read_log_tail(&log_path, 280);
            let detail = if tail.is_empty() {
                String::new()
            } else {
                format!(" {tail}")
            };
            return Err(format!(
                "Suwayomi se cerró durante el inicio ({status}).{detail}"
            ));
        }
        if started.elapsed() >= START_TIMEOUT {
            return Err(format!(
                "Suwayomi no respondió en {} segundos; se detuvo el proceso. Revisá {}.",
                START_TIMEOUT.as_secs(),
                log_path.display()
            ));
        }
        std::thread::sleep(Duration::from_millis(350));
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    pub(crate) fn spawn_mock(
        handler: impl Fn(&str) -> (u16, String) + Send + Sync + 'static,
    ) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let handler = std::sync::Arc::new(handler);

        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else {
                    break;
                };
                let handler = std::sync::Arc::clone(&handler);
                thread::spawn(move || {
                    let mut buffer = Vec::new();
                    let mut chunk = [0_u8; 2048];
                    let mut content_length = 0_usize;
                    let mut header_end = None;

                    loop {
                        let Ok(read) = stream.read(&mut chunk) else {
                            return;
                        };
                        if read == 0 {
                            break;
                        }
                        buffer.extend_from_slice(&chunk[..read]);
                        if header_end.is_none()
                            && let Some(position) =
                                buffer.windows(4).position(|window| window == b"\r\n\r\n")
                        {
                            header_end = Some(position + 4);
                            let headers = String::from_utf8_lossy(&buffer[..position]);
                            for line in headers.lines() {
                                if let Some(value) =
                                    line.to_ascii_lowercase().strip_prefix("content-length:")
                                {
                                    content_length = value.trim().parse().unwrap_or(0);
                                }
                            }
                        }
                        if let Some(end) = header_end
                            && buffer.len() >= end + content_length
                        {
                            break;
                        }
                    }

                    let request = String::from_utf8_lossy(&buffer).into_owned();
                    let (status, body) = handler(&request);
                    let reason = if status == 200 { "OK" } else { "Error" };
                    let response = format!(
                        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(response.as_bytes());
                });
            }
        });

        format!("http://{address}")
    }

    const ABOUT: &str = r#"{"data":{"aboutServer":{"name":"S","version":"1"}}}"#;

    fn connected(base: &str) -> SuwayomiController {
        let config = SuwayomiConfig {
            url: base.to_owned(),
            auto_start: false,
            ..Default::default()
        };
        let mut controller =
            SuwayomiController::new(config, std::env::temp_dir().join("koma-test-suwayomi"));
        controller.status = ConnectionStatus::Connected {
            name: "S".into(),
            version: "1".into(),
        };
        controller
    }

    /// Aplica eventos hasta que no quede nada en vuelo.
    fn settle(controller: &mut SuwayomiController, ctx: &Context) {
        for _ in 0..300 {
            thread::sleep(Duration::from_millis(10));
            controller.poll(ctx);
            if controller.busy_extensions.is_empty()
                && !controller.catalog_loading
                && !controller.sources_loading
            {
                return;
            }
        }
        panic!("quedaron operaciones en vuelo");
    }

    fn extension_node(installed: bool) -> String {
        format!(
            r#"{{"pkgName":"p","name":"P","versionName":"2","isInstalled":{installed},"hasUpdate":false}}"#
        )
    }

    /// Servidor sano salvo por el repositorio de extensiones, que está caído.
    fn server_with_broken_repo() -> String {
        spawn_mock(|request| {
            let body = if request.contains("KomaUpdateExtension") {
                format!(
                    r#"{{"data":{{"updateExtension":{{"extension":{}}}}}}}"#,
                    extension_node(true)
                )
            } else if request.contains("KomaFetchExtensions") {
                r#"{"errors":[{"message":"Exception while fetching data (/fetchExtensions) : HTTP error 404\r\n\r\njava.lang.Exception\n\tat suwayomi.X"}]}"#.to_owned()
            } else if request.contains("KomaExtensionStores") {
                r#"{"data":{"extensionStores":{"nodes":[]}}}"#.to_owned()
            } else if request.contains("KomaExtensions") {
                format!(
                    r#"{{"data":{{"extensions":{{"nodes":[{}]}}}}}}"#,
                    extension_node(true)
                )
            } else if request.contains("KomaSources") {
                r#"{"data":{"sources":{"nodes":[{"id":"5","name":"F"}]}}}"#.to_owned()
            } else {
                ABOUT.to_owned()
            };
            (200, body)
        })
    }

    #[test]
    fn install_updates_lists_even_when_a_repo_is_down() {
        let ctx = Context::default();
        let mut controller = connected(&server_with_broken_repo());
        controller.extensions = vec![serde_json::from_str(&extension_node(false)).unwrap()];
        controller.install_extension("p", false, &ctx).unwrap();
        while !controller.busy_extensions.is_empty() {
            thread::sleep(Duration::from_millis(5));
            controller.poll(&ctx);
        }
        assert!(
            controller.extensions[0].is_installed,
            "al soltar el botón la lista ya refleja la instalación"
        );
        settle(&mut controller, &ctx);
        assert!(controller.extensions[0].is_installed);
        assert_eq!(controller.sources.len(), 1);
        assert_eq!(controller.catalog_error, None);
    }

    #[test]
    fn broken_repo_keeps_the_known_extensions_and_reports_a_short_error() {
        let ctx = Context::default();
        let mut controller = connected(&server_with_broken_repo());
        controller.refresh_catalog(&ctx);
        settle(&mut controller, &ctx);
        assert_eq!(controller.extensions.len(), 1);
        let error = controller.catalog_error.clone().unwrap();
        assert!(error.contains("HTTP error 404"), "{error}");
        assert!(!error.contains("java"), "sin traza de Java: {error}");
    }

    #[test]
    fn slow_install_does_not_disconnect_a_healthy_server() {
        let ctx = Context::default();
        let mut controller = connected(&server_with_broken_repo());
        controller.busy_extensions.insert("p".into());
        let event = SwEvent::InstallDone {
            generation: controller.generation,
            base_url: controller.config.url.clone(),
            package: "p".into(),
            action: ExtensionAction::Install,
            result: Err(SuwayomiError::Network("tarde".into())),
        };
        controller.tx.send(event).unwrap();
        settle(&mut controller, &ctx);
        assert!(controller.status.is_connected());
        assert_eq!(controller.sources.len(), 1, "las listas se vuelven a pedir");
    }

    #[test]
    fn page_urls_identify_the_chapter_not_only_its_position() {
        let base = spawn_mock(|_| {
            (
                200,
                r#"{"data":{"fetchChapterPages":{"pages":["/api/v1/manga/2/chapter/3/page/0"]}}}"#
                    .to_owned(),
            )
        });
        let client = SuwayomiClient::for_api(&base).unwrap();
        // La URL lleva el orden del capítulo, que cambia si la fuente reordena.
        assert_ne!(
            client.fetch_chapter_pages(10).unwrap(),
            client.fetch_chapter_pages(11).unwrap()
        );
    }

    #[test]
    fn server_url_is_normalized() {
        assert_eq!(
            normalize_server_url("  http://127.0.0.1:4567/// ").unwrap(),
            "http://127.0.0.1:4567"
        );
        assert_eq!(
            normalize_server_url("https://example.org/suwayomi/").unwrap(),
            "https://example.org/suwayomi"
        );
        assert!(normalize_server_url("").is_err());
        assert!(normalize_server_url("ftp://example.org").is_err());
        assert!(normalize_server_url("http://user:pass@example.org").is_err());
        assert!(normalize_server_url("http://example.org?x=1").is_err());
    }

    #[test]
    fn graphql_about_and_sources_are_parsed() {
        let base = spawn_mock(|request| {
            if request.contains("aboutServer") {
                (
                    200,
                    r#"{"data":{"aboutServer":{"name":"Suwayomi","version":"2.4.0"}}}"#.to_owned(),
                )
            } else if request.contains("KomaSources") {
                (
                    200,
                    r#"{"data":{"sources":{"nodes":[{"id":"6247824327199706550","name":"Fuente de prueba","displayName":"Fuente de prueba","lang":"en","iconUrl":"/api/v1/extension/icon/x","supportsLatest":true,"contentWarning":"NSFW"},{"id":7,"name":"Local source","displayName":"Local source","lang":"localsourcelang","iconUrl":"","supportsLatest":true}]}}}"#
                        .to_owned(),
                )
            } else {
                (200, r#"{"data":{}}"#.to_owned())
            }
        });

        let client =
            SuwayomiClient::new(&base, Duration::from_secs(1), Duration::from_secs(2)).unwrap();
        let about = client.about().unwrap();
        assert_eq!(about.version, "2.4.0");

        let sources = client.sources().unwrap();
        assert_eq!(sources.len(), 2);
        assert_eq!(sources[0].id, 6_247_824_327_199_706_550);
        assert_eq!(sources[0].display_label(), "Fuente de prueba · en");
        assert!(sources[0].supports_latest);
        assert!(sources[0].is_adult());
        assert_eq!(sources[1].id, 7);
        assert_eq!(sources[1].display_label(), "Local source");
        assert!(!sources[1].is_adult());

        // Las rutas relativas conservan la subruta del servidor.
        let prefixed = SuwayomiClient::new(
            "https://example.org/suwayomi",
            Duration::from_secs(1),
            Duration::from_secs(2),
        )
        .unwrap();
        assert_eq!(
            prefixed.resolve_url("/api/v1/manga/1/thumbnail"),
            "https://example.org/suwayomi/api/v1/manga/1/thumbnail"
        );
    }

    #[test]
    fn source_manga_sends_long_source_id_as_string() {
        let base = spawn_mock(|request| {
            assert!(
                request.contains(r#""source":"6247824327199706550""#),
                "el ID Long debe viajar como cadena: {request}"
            );
            (
                200,
                r#"{"data":{"fetchSourceManga":{"mangas":[{"id":1,"title":"Solo Swordmaster","thumbnailUrl":"/api/v1/manga/1/thumbnail"}],"hasNextPage":true}}}"#
                    .to_owned(),
            )
        });
        let client =
            SuwayomiClient::new(&base, Duration::from_secs(1), Duration::from_secs(2)).unwrap();
        let page = client
            .fetch_source_manga(
                6_247_824_327_199_706_550,
                SourceMangaKind::Search,
                1,
                Some("solo"),
            )
            .unwrap();
        assert_eq!(page.mangas.len(), 1);
        assert_eq!(page.mangas[0].title, "Solo Swordmaster");
        assert!(page.has_next_page);
    }

    #[test]
    fn graphql_errors_and_timeouts_are_reported() {
        let base = spawn_mock(|_| {
            (
                200,
                r#"{"errors":[{"message":"Source does not support latest"}]}"#.to_owned(),
            )
        });
        let client =
            SuwayomiClient::new(&base, Duration::from_secs(1), Duration::from_secs(2)).unwrap();
        let error = client.about().unwrap_err();
        assert!(matches!(error, SuwayomiError::GraphQl(_)));
        assert!(error.to_string().contains("does not support latest"));

        // Servidor que acepta la conexión pero nunca responde: el timeout de
        // lectura/request debe cortar el hilo.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        thread::spawn(move || {
            let mut held = Vec::new();
            for stream in listener.incoming().flatten() {
                held.push(stream);
            }
        });
        let slow = SuwayomiClient::new(
            &format!("http://{address}"),
            Duration::from_millis(300),
            Duration::from_millis(250),
        )
        .unwrap();
        let started = std::time::Instant::now();
        let error = slow.about().unwrap_err();
        assert!(
            error.is_network(),
            "se esperaba error de red/timeout: {error}"
        );
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "el timeout debe cortar rápido, tardó {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn server_auto_starts_only_with_a_repository() {
        let dir = std::env::temp_dir().join(format!("koma-has-repo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!saved_repo(&dir), "una instalación nueva no arranca nada");

        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("repos-leidos"), "x").unwrap();
        assert!(saved_repo(&dir), "una instalación anterior lo conserva");

        let mut controller = SuwayomiController::new(SuwayomiConfig::default(), dir.clone());
        controller.remember_repo(false);
        assert!(!saved_repo(&dir));
        controller.remember_repo(true);
        assert!(saved_repo(&dir));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn legacy_suwayomi_config_enables_auto_start_by_default() {
        let legacy: SuwayomiConfig =
            serde_json::from_str(r#"{"enabled":true,"url":"http://127.0.0.1:4567"}"#).unwrap();
        assert!(legacy.enabled);
        assert_eq!(legacy.url, DEFAULT_SERVER_URL);
        assert!(legacy.auto_start);
        assert!(legacy.executable.is_empty());

        let empty: SuwayomiConfig = serde_json::from_str("{}").unwrap();
        assert_eq!(empty, SuwayomiConfig::default());
    }

    #[test]
    fn nullable_metadata_and_long_source_id_deserialize() {
        let manga: MangaSummary = serde_json::from_str(
            r#"{"id":7,"title":"Serie","genre":null,"status":null,"sourceId":"6247824327199706550"}"#,
        )
        .unwrap();
        assert!(manga.genre.is_empty());
        assert!(manga.status.is_empty());
        assert_eq!(manga.source_id, Some(6_247_824_327_199_706_550));

        let numeric: MangaSummary =
            serde_json::from_str(r#"{"id":8,"title":"Otra","sourceId":42}"#).unwrap();
        assert_eq!(numeric.source_id, Some(42));
        let none: MangaSummary =
            serde_json::from_str(r#"{"id":9,"title":"Sin fuente","sourceId":null}"#).unwrap();
        assert_eq!(none.source_id, None);

        let extension: Extension = serde_json::from_str(
            r#"{"pkgName":"p","name":"P","lang":"es","versionName":"1","contentWarning":null}"#,
        )
        .unwrap();
        assert!(!extension.is_adult());
        assert!(content_warning_is_adult("MIXED"));
        assert!(content_warning_is_adult("nsfw"));
        assert!(!content_warning_is_adult("SAFE"));
    }

    #[test]
    fn manual_start_and_stop_validate_server_configuration() {
        let ctx = Context::default();
        let mut disabled = SuwayomiController::new(
            SuwayomiConfig {
                enabled: false,
                auto_start: false,
                ..Default::default()
            },
            PathBuf::from("/tmp/koma-suwayomi-start-test"),
        );
        assert!(!disabled.can_start_locally());
        assert!(disabled.start_server(&ctx).is_err());
        assert!(disabled.stop_server(&ctx).is_err());

        let mut local = SuwayomiController::new(
            SuwayomiConfig {
                enabled: true,
                url: "http://127.0.0.1:4567".into(),
                auto_start: false,
                executable: String::new(),
            },
            PathBuf::from("/tmp/koma-suwayomi-start-test"),
        );
        assert!(local.can_start_locally());
        assert!(!local.is_managed_running());
        // Sin proceso lanzado, detener devuelve un error claro en vez de fingir.
        assert!(local.stop_server(&ctx).is_err());

        local.apply_config(SuwayomiConfig {
            enabled: true,
            url: "https://example.org/suwayomi".into(),
            auto_start: false,
            executable: String::new(),
        });
        assert!(!local.can_start_locally());
        assert!(local.start_server(&ctx).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn idle_managed_server_stops_after_twenty_minutes_and_wakes_on_demand() {
        let ctx = Context::default();
        let mut controller = SuwayomiController::new(
            SuwayomiConfig {
                enabled: true,
                url: "http://127.0.0.1:1".into(),
                auto_start: false,
                executable: "/koma-no-existe".into(),
            },
            PathBuf::from("/tmp/koma-suwayomi-idle-test"),
        );
        let mut command = std::process::Command::new("sleep");
        command.arg("30");
        controller.managed = Some(ManagedProcess::spawn(command).unwrap());
        controller.status = ConnectionStatus::Connected {
            name: "s".into(),
            version: "1".into(),
        };
        controller.stores.push(ExtensionStore {
            index_url: "https://example.org/index.pb".into(),
            name: "repo".into(),
            badge_label: String::new(),
            is_legacy: false,
        });

        let start = Instant::now();
        let at = |minutes: u64| start + Duration::from_secs(minutes * 60);
        controller.tick_idle(&ctx, false, false, at(19));
        assert!(controller.is_managed_running());
        // Una descarga larga lo mantiene y el plazo cuenta desde que termina.
        controller.tick_idle(&ctx, false, true, at(45));
        controller.tick_idle(&ctx, false, false, at(64));
        assert!(controller.is_managed_running());
        controller.tick_idle(&ctx, false, false, at(65));
        assert!(!controller.is_managed_running());
        assert!(controller.is_idle_stopped());
        assert_eq!(controller.stores.len(), 1);

        // Sin nada que lo pida sigue apagado; al entrar a Explorar vuelve.
        controller.tick_idle(&ctx, false, false, at(90));
        assert!(controller.is_idle_stopped());
        controller.tick_idle(&ctx, true, false, at(91));
        assert!(!controller.is_idle_stopped());
        assert!(matches!(controller.status, ConnectionStatus::Starting));
        controller.shutdown();
    }

    #[test]
    fn default_timeouts_are_explicit() {
        assert_eq!(API_CONNECT_TIMEOUT, Duration::from_secs(3));
        assert_eq!(API_REQUEST_TIMEOUT, Duration::from_secs(15));
        assert_eq!(IMAGE_CONNECT_TIMEOUT, Duration::from_secs(5));
        assert_eq!(IMAGE_REQUEST_TIMEOUT, Duration::from_secs(60));
    }
}
