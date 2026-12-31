//! AniList: anota en tu lista hasta qué capítulo leíste las series vinculadas.
//! El acceso y los vínculos viven en `anilist.json`, fuera de la copia de
//! seguridad y de la carpeta de sincronización, porque incluyen el token.
//!
//! shortcut: solo series de Suwayomi (los archivos locales no tienen número de
//! capítulo); sumar vínculo por ítem local si hace falta.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use eframe::egui::{Context, RichText, Ui};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::core::settings::Language;
use crate::core::storage::{load_json, save_json};
use crate::core::workers::BgPool;
use crate::ui::theme::Palette;
use crate::ui::widgets::{quiet_button, secondary_button, section_title, text_input};

const API: &str = "https://graphql.anilist.co";
const DEVELOPER_PAGE: &str = "https://anilist.co/settings/developer";
/// Donde Koma espera la respuesta de AniList. Tiene que coincidir, letra por
/// letra, con la Redirect URL del cliente.
const CALLBACK_ADDRESS: &str = "127.0.0.1:7823";
const CALLBACK_URL: &str = "http://127.0.0.1:7823/callback";
const CALLBACK_WAIT: Duration = Duration::from_secs(5 * 60);

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Store {
    client_id: String,
    token: String,
    user: String,
    links: Vec<Link>,
    /// Series que se desvincularon a mano: no se vuelven a vincular solas.
    unlinked: Vec<(String, i64)>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Link {
    server: String,
    manga_id: i64,
    media_id: i64,
    title: String,
    /// Capítulo más alto leído en Koma y el último que AniList ya recibió.
    #[serde(default)]
    read: u32,
    #[serde(default)]
    sent: u32,
}

#[derive(Debug)]
struct Media {
    id: i64,
    title: String,
    year: Option<i64>,
    /// Todos los nombres con los que AniList la conoce.
    names: Vec<String>,
    novel: bool,
}

/// Serie leída y sin vincular, a la espera de la búsqueda automática.
struct Wanted {
    title: String,
    read: u32,
    searched: bool,
}

struct Search {
    server: String,
    manga_id: i64,
    query: String,
    loading: bool,
    results: Option<Vec<Media>>,
}

enum Event {
    Connected {
        token: String,
        user: Result<String, String>,
    },
    /// El sistema no pudo abrir el navegador.
    OpenFailed(String),
    /// Token recibido del navegador, o el aviso de que se cansó de esperar.
    Callback(Result<String, &'static str>),
    Found {
        query: String,
        result: Result<Vec<Media>, String>,
    },
    /// Resultado de buscar sola una serie leída.
    Auto {
        key: (String, i64),
        result: Result<Vec<Media>, String>,
    },
    Sent {
        media_id: i64,
        progress: u32,
        result: Result<(), String>,
    },
}

pub struct AniList {
    path: PathBuf,
    store: Store,
    /// Un solo hilo: los envíos salen en orden y de a uno.
    pool: BgPool,
    tx: Sender<Event>,
    rx: Receiver<Event>,
    /// Vínculos con un envío en vuelo.
    sending: HashSet<i64>,
    /// Hay algo nuevo que mandar (también lo que quedó de la sesión anterior).
    dirty: bool,
    token_input: String,
    connecting: bool,
    /// Hay un hilo esperando la respuesta en `CALLBACK_ADDRESS`.
    listening: bool,
    /// Dirección que se intentó abrir: queda a mano por si la pestaña no se ve.
    opened: Option<String>,
    /// Por qué falló lo último del acceso. Queda en la tarjeta.
    problem: Option<String>,
    search: Option<Search>,
    wanted: HashMap<(String, i64), Wanted>,
    errors: Vec<String>,
}

impl AniList {
    pub fn new(data_dir: &Path) -> Self {
        let path = data_dir.join("anilist.json");
        let mut errors = Vec::new();
        let store = match load_json(&path) {
            Ok(store) => store.unwrap_or_default(),
            Err(error) => {
                errors.push(error);
                Store::default()
            }
        };
        let (tx, rx) = mpsc::channel();
        Self {
            path,
            store,
            pool: BgPool::new(1, "anilist"),
            tx,
            rx,
            sending: HashSet::new(),
            dirty: true,
            token_input: String::new(),
            connecting: false,
            listening: false,
            opened: None,
            problem: None,
            search: None,
            wanted: HashMap::new(),
            errors,
        }
    }

    fn save(&mut self) {
        if let Err(error) = save_json(&self.path, &self.store) {
            self.errors.push(error);
            return;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&self.path, std::fs::Permissions::from_mode(0o600));
        }
    }

    fn link(&self, server: &str, manga_id: i64) -> Option<&Link> {
        self.store
            .links
            .iter()
            .find(|link| link.server == server && link.manga_id == manga_id)
    }

    /// Se terminó de leer el capítulo `number`. Nunca baja lo ya anotado. Una
    /// serie sin vincular se busca sola por su título.
    pub fn reached(&mut self, server: &str, manga_id: i64, title: &str, number: f32) {
        // AniList cuenta capítulos enteros: el 45.5 no completa el 46.
        let number = number.max(0.0) as u32;
        let Some(link) = self
            .store
            .links
            .iter_mut()
            .find(|link| link.server == server && link.manga_id == manga_id)
        else {
            let key = (server.to_owned(), manga_id);
            if number > 0 && !self.store.token.is_empty() && !self.store.unlinked.contains(&key) {
                let wanted = self.wanted.entry(key).or_insert_with(|| Wanted {
                    title: title.to_owned(),
                    read: 0,
                    searched: false,
                });
                wanted.read = wanted.read.max(number);
            }
            return;
        };
        if number > link.read {
            link.read = number;
            self.dirty = true;
            self.save();
        }
    }

    /// Recibe respuestas y manda lo pendiente. Devuelve los errores a mostrar.
    pub fn tick(&mut self, ctx: &Context) -> Vec<String> {
        while let Ok(event) = self.rx.try_recv() {
            match event {
                Event::Connected { token, user } => {
                    self.connecting = false;
                    match user {
                        Ok(user) => {
                            self.store.token = token;
                            self.store.user = user;
                            self.token_input.clear();
                            self.opened = None;
                            self.problem = None;
                            self.dirty = true;
                            self.save();
                        }
                        Err(error) => {
                            self.problem = Some(error.clone());
                            self.errors.push(error);
                        }
                    }
                }
                Event::OpenFailed(error) => {
                    self.problem = Some(error.clone());
                    self.errors.push(error);
                }
                Event::Callback(received) => {
                    self.listening = false;
                    match received {
                        Ok(token) => self.connect(ctx, token),
                        Err(expired) if self.store.token.is_empty() => {
                            self.problem = Some(expired.to_owned());
                        }
                        Err(_) => {}
                    }
                }
                Event::Found { query, result } => {
                    if let Some(search) = &mut self.search
                        && search.query == query
                    {
                        search.loading = false;
                        match result {
                            Ok(results) => search.results = Some(results),
                            Err(error) => self.errors.push(error),
                        }
                    }
                }
                Event::Auto { key, result } => self.auto_link(key, result),
                Event::Sent {
                    media_id,
                    progress,
                    result,
                } => {
                    self.sending.remove(&media_id);
                    match result {
                        Ok(()) => {
                            for link in &mut self.store.links {
                                if link.media_id == media_id {
                                    link.sent = link.sent.max(progress);
                                    // Puede haber avanzado mientras viajaba.
                                    self.dirty |= link.read > link.sent;
                                }
                            }
                            self.save();
                        }
                        // Token vencido o revocado: AniList no da refresh token,
                        // así que hay que volver a autorizar.
                        Err(error) if rejected_token(&error) => {
                            self.store.token.clear();
                            self.store.user.clear();
                            self.save();
                            self.problem = Some(error.clone());
                            self.errors.push(error);
                        }
                        // Se reintenta con el próximo capítulo o al reabrir Koma.
                        Err(error) => self.errors.push(error),
                    }
                }
            }
        }
        let search: Vec<((String, i64), String)> = self
            .wanted
            .iter_mut()
            .filter_map(|(key, wanted)| {
                let new = !std::mem::replace(&mut wanted.searched, true);
                new.then(|| (key.clone(), wanted.title.clone()))
            })
            .collect();
        for (key, title) in search {
            self.spawn(ctx, move || Event::Auto {
                result: search_manga(API, &title),
                key,
            });
        }
        if std::mem::take(&mut self.dirty) && !self.store.token.is_empty() {
            let pending: Vec<(i64, u32)> = self
                .store
                .links
                .iter()
                .filter(|link| link.read > link.sent)
                .map(|link| (link.media_id, link.read))
                .collect();
            for (media_id, progress) in pending {
                if !self.sending.insert(media_id) {
                    continue;
                }
                let token = self.store.token.clone();
                self.spawn(ctx, move || Event::Sent {
                    media_id,
                    progress,
                    result: send_progress(API, &token, media_id, progress),
                });
            }
        }
        std::mem::take(&mut self.errors)
    }

    /// Vincula solo si exactamente una obra se llama igual: anotar en la
    /// equivocada tocaría la lista pública de quien lee.
    fn auto_link(&mut self, key: (String, i64), result: Result<Vec<Media>, String>) {
        let Some(wanted) = self.wanted.get(&key) else {
            return;
        };
        if self.link(&key.0, key.1).is_some() || self.store.unlinked.contains(&key) {
            return;
        }
        let results = match result {
            Ok(results) => results,
            Err(error) => return self.errors.push(error),
        };
        let name = plain(&wanted.title);
        let mut same = results
            .iter()
            .filter(|media| !media.novel && media.names.iter().any(|other| plain(other) == name));
        match (same.next(), same.next()) {
            (Some(media), None) if !name.is_empty() => {
                self.store.links.push(Link {
                    server: key.0,
                    manga_id: key.1,
                    media_id: media.id,
                    title: media.title.clone(),
                    read: wanted.read,
                    sent: 0,
                });
                self.dirty = true;
                self.save();
            }
            _ => self.errors.push(format!(
                "AniList: «{}» no se pudo vincular sola. Vinculala desde el detalle de la serie.",
                wanted.title
            )),
        }
    }

    fn spawn(&self, ctx: &Context, job: impl FnOnce() -> Event + Send + 'static) {
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        self.pool.spawn(move || {
            let _ = tx.send(job());
            ctx.request_repaint();
        });
    }

    /// Comprueba el token contra AniList; el resultado llega como `Connected`.
    fn connect(&mut self, ctx: &Context, token: String) {
        self.problem = None;
        self.connecting = true;
        self.spawn(ctx, move || Event::Connected {
            user: viewer(API, &token),
            token,
        });
    }

    /// Empieza a esperar la respuesta del navegador. Si el puerto está ocupado
    /// lo dice y devuelve `false`: no conviene autorizar.
    fn listen(&mut self, ctx: &Context, lang: Language) -> bool {
        if self.listening {
            return true;
        }
        let listener = match TcpListener::bind(CALLBACK_ADDRESS) {
            Ok(listener) => listener,
            Err(error) => {
                self.problem = Some(format!(
                    "{} {CALLBACK_ADDRESS}: {error}",
                    lang.pick(
                        "Koma no pudo usar el puerto (¿hay otro Koma abierto?)",
                        "Koma could not use the port (is another Koma open?)",
                    )
                ));
                return false;
            }
        };
        self.listening = true;
        let done = lang.pick("Listo. Volvé a Koma.", "Done. Go back to Koma.");
        let expired = lang.pick(
            "No llegó la autorización. Volvé a tocar «Autorizar en el navegador».",
            "No authorization arrived. Press \"Authorize in the browser\" again.",
        );
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let token = wait_for_token(&listener, Instant::now() + CALLBACK_WAIT, done);
            // Se libera el puerto antes de avisar, para poder reintentar.
            drop(listener);
            let _ = tx.send(Event::Callback(token.ok_or(expired)));
            ctx.request_repaint();
        });
        true
    }

    /// Tarjeta de Ajustes.
    pub fn show_settings(&mut self, ui: &mut Ui, palette: &Palette, lang: Language) {
        let muted = |text: &str| RichText::new(text).color(palette.muted);
        section_title(ui, "AniList", palette);
        ui.label(muted(lang.pick(
            "Anota en tu lista de AniList hasta qué capítulo leíste las series de Suwayomi. Las que tienen el mismo título se vinculan solas; el resto, desde su detalle. Los archivos locales no se anotan.",
            "Records on your AniList list how far you have read Suwayomi series. Those with a matching title link by themselves; link the rest from their details page. Local files are not recorded.",
        )));
        if !self.store.token.is_empty() {
            ui.horizontal(|ui| {
                ui.label(format!(
                    "{} {}",
                    lang.pick("Conectado como", "Connected as"),
                    self.store.user
                ));
                let disconnect = lang.pick("Desconectar", "Disconnect");
                if ui.add(quiet_button(disconnect, palette)).clicked() {
                    self.store.token.clear();
                    self.store.user.clear();
                    self.save();
                }
            });
            return;
        }

        ui.label(muted(lang.pick(
            "1. En la página de desarrolladores de AniList creá un cliente y poné esta Redirect URL:",
            "1. On AniList's developer page create a client with this Redirect URL:",
        )));
        ui.horizontal(|ui| {
            ui.label(CALLBACK_URL);
            let copy = lang.pick("Copiar", "Copy");
            if ui.add(quiet_button(copy, palette)).clicked() {
                ui.ctx().copy_text(CALLBACK_URL.to_owned());
            }
            let open = lang.pick("Abrir la página", "Open the page");
            if ui.add(secondary_button(open, palette)).clicked() {
                self.open(DEVELOPER_PAGE);
            }
        });
        ui.label(muted(lang.pick(
            "2. Pegá el número de Client ID y autorizá a Koma. El Client Secret no se usa.",
            "2. Paste the Client ID number and authorize Koma. The Client Secret is not used.",
        )));
        ui.horizontal(|ui| {
            ui.add(text_input(&mut self.store.client_id, "Client ID").desired_width(140.0));
            let id = self.store.client_id.trim().to_owned();
            let valid = !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit());
            let authorize = lang.pick("Autorizar en el navegador", "Authorize in the browser");
            if ui
                .add_enabled(valid, secondary_button(authorize, palette))
                .clicked()
            {
                self.save();
                self.problem = None;
                if self.listen(ui.ctx(), lang) {
                    let url = format!(
                        "https://anilist.co/api/v2/oauth/authorize?client_id={id}&response_type=token"
                    );
                    self.open(&url);
                    self.opened = Some(url);
                }
            }
        });
        let id = self.store.client_id.trim();
        if !id.is_empty() && !id.bytes().all(|byte| byte.is_ascii_digit()) {
            ui.colored_label(
                palette.error,
                lang.pick(
                    "El Client ID son solo números. No pegues acá el Client Secret.",
                    "The Client ID is digits only. Do not paste the Client Secret here.",
                ),
            );
        }
        if let Some(url) = &self.opened {
            ui.horizontal_wrapped(|ui| {
                ui.label(muted(lang.pick(
                    "Se abre en una pestaña de tu navegador, que puede quedar detrás de Koma. Si no aparece, copiá el enlace.",
                    "It opens in a browser tab, which may stay behind Koma. If you do not see it, copy the link.",
                )));
                let copy = lang.pick("Copiar enlace", "Copy link");
                if ui.add(quiet_button(copy, palette)).clicked() {
                    ui.ctx().copy_text(url.clone());
                }
            });
        }
        ui.label(muted(lang.pick(
            "3. Al autorizar, Koma se conecta solo. Si no pasa, pegá acá el token o la dirección entera de la página a la que volviste.",
            "3. Once you authorize, Koma connects by itself. If it does not, paste here the token or the whole address of the page you landed on.",
        )));
        ui.horizontal(|ui| {
            ui.add(
                text_input(&mut self.token_input, "Token")
                    .password(true)
                    .desired_width(320.0),
            );
            // Un token copiado en varios renglones llega con espacios en el medio.
            let pasted: String = self.token_input.split_whitespace().collect();
            let token = token_in(&pasted).to_owned();
            let ready = !token.is_empty() && !self.connecting;
            let connect = lang.pick("Conectar", "Connect");
            if ui
                .add_enabled(ready, secondary_button(connect, palette))
                .clicked()
            {
                if looks_like_token(&token) {
                    self.connect(ui.ctx(), token);
                } else {
                    self.problem = Some(
                        lang.pick(
                            "Eso no es el token. El token es un texto muy largo, con puntos, que aparece después de autorizar; no es el Client Secret.",
                            "That is not the token. The token is a very long text with dots, shown after you authorize; it is not the Client Secret.",
                        )
                        .to_owned(),
                    );
                }
            }
            if self.connecting {
                ui.spinner();
            }
        });
        if let Some(problem) = &self.problem {
            ui.colored_label(palette.error, problem);
        }
    }

    fn open(&mut self, url: &str) {
        let (program, args): (&str, &[&str]) = if cfg!(windows) {
            ("rundll32", &["url.dll,FileProtocolHandler"])
        } else {
            ("xdg-open", &[])
        };
        match std::process::Command::new(program)
            .args(args)
            .arg(url)
            .spawn()
        {
            // Sin esperarlo quedaría como proceso zombi.
            Ok(mut child) => {
                let tx = self.tx.clone();
                let url = url.to_owned();
                std::thread::spawn(move || {
                    let failed = match child.wait() {
                        Ok(status) if status.success() => return,
                        Ok(status) => status.to_string(),
                        Err(error) => error.to_string(),
                    };
                    // rundll32 no informa nada útil con su código de salida.
                    if !cfg!(windows) {
                        let _ = tx.send(Event::OpenFailed(format!("{url}: {failed}")));
                    }
                });
            }
            Err(error) => self.errors.push(format!("{url}: {error}")),
        }
    }

    /// Vínculo de una serie, en su detalle. No dibuja nada sin cuenta conectada.
    pub fn show_link(
        &mut self,
        ui: &mut Ui,
        server: &str,
        manga_id: i64,
        title: &str,
        palette: &Palette,
        lang: Language,
    ) {
        if self.store.token.is_empty() {
            return;
        }
        if let Some(link) = self.link(server, manga_id) {
            let label = if link.sent > 0 {
                format!(
                    "AniList: {} ({} {})",
                    link.title,
                    lang.pick("anotado el capítulo", "recorded chapter"),
                    link.sent
                )
            } else {
                format!("AniList: {}", link.title)
            };
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(label).color(palette.muted));
                let unlink = lang.pick("Desvincular", "Unlink");
                if ui.add(quiet_button(unlink, palette)).clicked() {
                    self.store
                        .links
                        .retain(|link| !(link.server == server && link.manga_id == manga_id));
                    self.store.unlinked.push((server.to_owned(), manga_id));
                    self.save();
                }
            });
            return;
        }

        let open = self
            .search
            .as_ref()
            .is_some_and(|search| search.server == server && search.manga_id == manga_id);
        if !open {
            let link = lang.pick("Vincular con AniList", "Link to AniList");
            if ui.add(secondary_button(link, palette)).clicked() {
                self.search = Some(Search {
                    server: server.to_owned(),
                    manga_id,
                    query: title.to_owned(),
                    loading: false,
                    results: None,
                });
                self.run_search(ui.ctx());
            }
            return;
        }

        let mut search_again = false;
        let mut chosen = None;
        let mut cancel = false;
        if let Some(search) = &mut self.search {
            ui.horizontal(|ui| {
                ui.add(text_input(&mut search.query, "").desired_width(320.0));
                let find = lang.pick("Buscar en AniList", "Search AniList");
                search_again = ui.add(secondary_button(find, palette)).clicked();
                let close = lang.pick("Cancelar", "Cancel");
                cancel = ui.add(quiet_button(close, palette)).clicked();
                if search.loading {
                    ui.spinner();
                }
            });
            if let Some(results) = &search.results {
                if results.is_empty() {
                    ui.label(lang.pick(
                        "Sin resultados. Probá con otro título.",
                        "No results. Try another title.",
                    ));
                }
                for media in results {
                    let label = match media.year {
                        Some(year) => format!("{} ({year})", media.title),
                        None => media.title.clone(),
                    };
                    if ui.add(quiet_button(&label, palette)).clicked() {
                        chosen = Some((media.id, media.title.clone()));
                    }
                }
            }
        }
        if let Some((media_id, title)) = chosen {
            self.store
                .unlinked
                .retain(|key| !(key.0 == server && key.1 == manga_id));
            self.store.links.push(Link {
                server: server.to_owned(),
                manga_id,
                media_id,
                title,
                read: 0,
                sent: 0,
            });
            self.search = None;
            self.save();
        } else if cancel {
            self.search = None;
        } else if search_again {
            self.run_search(ui.ctx());
        }
    }

    fn run_search(&mut self, ctx: &Context) {
        let Some(search) = &mut self.search else {
            return;
        };
        search.loading = true;
        search.results = None;
        let query = search.query.clone();
        self.spawn(ctx, move || Event::Found {
            result: search_manga(API, &query),
            query,
        });
    }
}

/// Título comparable: sin mayúsculas, espacios ni signos.
fn plain(title: &str) -> String {
    title
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// El token de AniList es un JWT: tres partes separadas por puntos.
fn looks_like_token(text: &str) -> bool {
    text.split('.').filter(|part| !part.is_empty()).count() == 3
}

/// Lo pegado puede ser el token solo o la dirección que lo trae.
fn token_in(pasted: &str) -> &str {
    pasted
        .split_once("access_token=")
        .map_or(pasted, |(_, rest)| rest.split('&').next().unwrap_or(rest))
}

/// AniList manda el token después del `#`, que el navegador no envía al
/// servidor: esta página lo lee, lo borra de la barra y se lo pasa a Koma.
fn callback_page(done: &str) -> String {
    format!(
        r#"<!doctype html><meta charset="utf-8"><title>Koma</title>
<p id="m">…</p>
<script>
const token = new URLSearchParams(location.hash.slice(1)).get("access_token");
history.replaceState(null, "", location.pathname);
const say = (text) => document.getElementById("m").textContent = text;
if (token) fetch("/token", {{ method: "POST", body: token }})
  .then((reply) => say(reply.ok ? "{done}" : "Error " + reply.status), (error) => say(error));
else say("Error: access_token");
</script>"#
    )
}

/// Atiende un pedido del navegador. Devuelve el token si es el que lo trae.
fn serve_callback(stream: &mut TcpStream, address: &str, done: &str) -> Option<String> {
    // En Windows el socket aceptado hereda el modo no bloqueante.
    stream.set_nonblocking(false).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    let mut reader = BufReader::new(stream.take(16 * 1024));
    let mut request = String::new();
    reader.read_line(&mut request).ok()?;
    let (mut host, mut origin, mut length) = (String::new(), String::new(), 0);
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).ok()? == 0 || line.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            let value = value.trim();
            match name.to_ascii_lowercase().as_str() {
                "host" => host = value.to_owned(),
                "origin" => origin = value.to_owned(),
                "content-length" => length = value.parse().unwrap_or(0),
                _ => {}
            }
        }
    }
    let mut token = None;
    let (status, body) = if request.starts_with("GET /callback") {
        ("200 OK", callback_page(done))
    } else if request.starts_with("POST /token ") {
        // Solo la página que sirvió Koma: otra web no puede mandar un token.
        let mut sent = vec![0; length.min(8 * 1024)];
        reader.read_exact(&mut sent).ok()?;
        let sent = String::from_utf8(sent).ok()?;
        if host == address && origin == format!("http://{address}") && looks_like_token(&sent) {
            token = Some(sent);
            ("200 OK", String::new())
        } else {
            ("403 Forbidden", String::new())
        }
    } else {
        ("404 Not Found", String::new())
    };
    let _ = write!(
        reader.into_inner().into_inner(),
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    token
}

/// Atiende pedidos hasta que llegue el token o se cumpla el plazo.
fn wait_for_token(listener: &TcpListener, deadline: Instant, done: &str) -> Option<String> {
    let address = listener.local_addr().ok()?.to_string();
    listener.set_nonblocking(true).ok()?;
    while Instant::now() < deadline {
        match listener.accept() {
            Ok((mut stream, _)) => {
                if let Some(token) = serve_callback(&mut stream, &address, done) {
                    return Some(token);
                }
            }
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
    None
}

fn rejected_token(error: &str) -> bool {
    error.contains("Invalid token") || error.contains("HTTP 401")
}

fn graphql(api: &str, token: Option<&str>, query: &str, variables: Value) -> Result<Value, String> {
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|error| format!("AniList: {error}"))?;
    let mut request = client
        .post(api)
        .json(&json!({ "query": query, "variables": variables }));
    if let Some(token) = token {
        request = request.bearer_auth(token);
    }
    let response = request
        .send()
        .map_err(|error| format!("AniList: {error}"))?;
    let status = response.status();
    let body: Value = response
        .json()
        .map_err(|_| format!("AniList: HTTP {status}"))?;
    if let Some(message) = body["errors"][0]["message"].as_str() {
        return Err(format!("AniList: {message}"));
    }
    if !status.is_success() {
        return Err(format!("AniList: HTTP {status}"));
    }
    Ok(body["data"].clone())
}

fn viewer(api: &str, token: &str) -> Result<String, String> {
    let data = graphql(api, Some(token), "query { Viewer { name } }", json!({}))?;
    data["Viewer"]["name"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| "AniList: respuesta sin usuario".to_owned())
}

fn search_manga(api: &str, search: &str) -> Result<Vec<Media>, String> {
    let data = graphql(
        api,
        None,
        "query ($s: String) { Page(perPage: 8) { media(search: $s, type: MANGA) \
         { id format synonyms title { romaji english native } startDate { year } } } }",
        json!({ "s": search }),
    )?;
    Ok(data["Page"]["media"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|media| {
            let title = media["title"]["romaji"]
                .as_str()
                .or_else(|| media["title"]["english"].as_str())?;
            Some(Media {
                id: media["id"].as_i64()?,
                title: title.to_owned(),
                year: media["startDate"]["year"].as_i64(),
                names: ["romaji", "english", "native"]
                    .iter()
                    .filter_map(|kind| media["title"][kind].as_str())
                    .chain(
                        media["synonyms"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(Value::as_str),
                    )
                    .map(str::to_owned)
                    .collect(),
                novel: media["format"] == "NOVEL",
            })
        })
        .collect())
}

/// Sube el progreso solo si supera lo que ya figura en tu lista.
fn send_progress(api: &str, token: &str, media_id: i64, progress: u32) -> Result<(), String> {
    let data = graphql(
        api,
        Some(token),
        "query ($m: Int) { Media(id: $m) { mediaListEntry { progress status } } }",
        json!({ "m": media_id }),
    )?;
    let entry = &data["Media"]["mediaListEntry"];
    if entry["progress"].as_u64().unwrap_or(0) >= u64::from(progress) {
        return Ok(());
    }
    let mut variables = json!({ "m": media_id, "p": progress });
    // «Completado» y «releyendo» se respetan.
    if matches!(
        entry["status"].as_str(),
        None | Some("PLANNING" | "PAUSED" | "DROPPED")
    ) {
        variables["s"] = json!("CURRENT");
    }
    graphql(
        api,
        Some(token),
        "mutation ($m: Int, $p: Int, $s: MediaListStatus) \
         { SaveMediaListEntry(mediaId: $m, progress: $p, status: $s) { progress } }",
        variables,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::thread;

    /// Atiende un pedido por respuesta y devuelve los cuerpos recibidos.
    fn serve(replies: Vec<&'static str>) -> (String, thread::JoinHandle<Vec<Value>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let api = format!("http://{}", listener.local_addr().unwrap());
        let server = thread::spawn(move || {
            replies
                .into_iter()
                .map(|reply| {
                    let (stream, _) = listener.accept().unwrap();
                    let mut reader = BufReader::new(stream);
                    let mut length = 0;
                    loop {
                        let mut line = String::new();
                        reader.read_line(&mut line).unwrap();
                        let line = line.to_ascii_lowercase();
                        if let Some(value) = line.strip_prefix("content-length:") {
                            length = value.trim().parse().unwrap();
                        }
                        if line == "\r\n" {
                            break;
                        }
                    }
                    let mut body = vec![0; length];
                    reader.read_exact(&mut body).unwrap();
                    write!(
                        reader.get_mut(),
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\
                         Connection: close\r\nContent-Length: {}\r\n\r\n{reply}",
                        reply.len()
                    )
                    .unwrap();
                    serde_json::from_slice(&body).unwrap()
                })
                .collect()
        });
        (api, server)
    }

    #[test]
    fn progress_is_only_raised() {
        let (api, server) = serve(vec![
            r#"{"data":{"Media":{"mediaListEntry":{"progress":10,"status":"CURRENT"}}}}"#,
            r#"{"data":{"Media":{"mediaListEntry":{"progress":3,"status":"PLANNING"}}}}"#,
            r#"{"data":{"SaveMediaListEntry":{"progress":12}}}"#,
            r#"{"data":{"Media":{"mediaListEntry":{"progress":1,"status":"REPEATING"}}}}"#,
            r#"{"errors":[{"message":"Invalid token"}],"data":null}"#,
        ]);
        send_progress(&api, "t", 7, 5).unwrap();
        send_progress(&api, "t", 7, 12).unwrap();
        let error = send_progress(&api, "t", 7, 2).unwrap_err();
        assert_eq!(error, "AniList: Invalid token");

        let bodies = server.join().unwrap();
        assert_eq!(bodies[2]["variables"], json!({"m":7,"p":12,"s":"CURRENT"}));
        assert_eq!(bodies[4]["variables"], json!({"m":7,"p":2}));
    }

    #[test]
    fn a_secret_is_not_a_token_and_a_revoked_token_disconnects() {
        assert!(!looks_like_token(
            "aB3dEfGh1jKlMnOpQrStUvWxYz0123456789abcd"
        ));
        assert!(looks_like_token("eyJ0.eyJh.c2ln"));

        let dir = std::env::temp_dir().join(format!("koma-anilist-token-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut anilist = AniList::new(&dir);
        anilist.store.token = "a.b.c".into();
        anilist
            .tx
            .send(Event::Sent {
                media_id: 7,
                progress: 1,
                result: Err("AniList: Invalid token".into()),
            })
            .unwrap();
        let errors = anilist.tick(&Context::default());
        assert_eq!(errors, ["AniList: Invalid token"]);
        assert!(AniList::new(&dir).store.token.is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_browser_hands_the_token_back_only_from_our_own_page() {
        assert_eq!(token_in("a.b.c"), "a.b.c");
        let url = format!("{CALLBACK_URL}#access_token=a.b.c&token_type=Bearer");
        assert_eq!(token_in(&url), "a.b.c");

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let deadline = Instant::now() + Duration::from_secs(10);
        let server = std::thread::spawn(move || wait_for_token(&listener, deadline, "Listo"));
        let send = |request: String| {
            let mut stream = TcpStream::connect(&address).unwrap();
            stream.write_all(request.as_bytes()).unwrap();
            let mut reply = String::new();
            stream.read_to_string(&mut reply).unwrap();
            reply
        };
        let post = |origin: &str, token: &str| {
            send(format!(
                "POST /token HTTP/1.1\r\nHost: {address}\r\nOrigin: {origin}\r\nContent-Length: {}\r\n\r\n{token}",
                token.len()
            ))
        };
        let page = send(format!("GET /callback HTTP/1.1\r\nHost: {address}\r\n\r\n"));
        assert!(page.contains("access_token") && page.contains("Listo"));
        assert!(post("http://otra.example", "x.y.z").starts_with("HTTP/1.1 403"));
        assert!(post(&format!("http://{address}"), "a.b.c").starts_with("HTTP/1.1 200"));
        assert_eq!(server.join().unwrap().as_deref(), Some("a.b.c"));
    }

    #[test]
    fn an_unlinked_series_links_itself_only_on_a_single_exact_title() {
        let dir = std::env::temp_dir().join(format!("koma-anilist-auto-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut anilist = AniList::new(&dir);
        anilist.store.token = "a.b.c".into();
        let media = |id, name: &str, novel| Media {
            id,
            title: name.to_owned(),
            year: None,
            names: vec![name.to_owned()],
            novel,
        };
        anilist.reached("s", 1, "Solo Leveling", 12.0);
        anilist.reached("s", 2, "Berserk", 3.0);
        anilist.auto_link(
            ("s".into(), 1),
            Ok(vec![
                media(7, "SOLO LEVELING!", false),
                media(8, "Solo Leveling", true),
                media(9, "Solo Leveling: Ragnarok", false),
            ]),
        );
        anilist.auto_link(
            ("s".into(), 2),
            Ok(vec![media(1, "Berserk", false), media(2, "Berserk", false)]),
        );
        let link = anilist.link("s", 1).unwrap();
        assert_eq!((link.media_id, link.read), (7, 12));
        assert!(anilist.link("s", 2).is_none());
        assert_eq!(anilist.errors.len(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn reading_is_remembered_and_never_goes_back() {
        let dir = std::env::temp_dir().join(format!("koma-anilist-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut anilist = AniList::new(&dir);
        anilist.store.links.push(Link {
            server: "s".into(),
            manga_id: 1,
            media_id: 7,
            title: "T".into(),
            read: 0,
            sent: 0,
        });
        anilist.reached("s", 1, "T", 45.5);
        anilist.reached("s", 1, "T", 3.0);
        anilist.reached("s", 2, "T", 90.0);
        assert_eq!(AniList::new(&dir).link("s", 1).unwrap().read, 45);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
