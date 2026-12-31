//! AniList: anota en tu lista hasta qué capítulo leíste las series vinculadas.
//! El acceso y los vínculos viven en `anilist.json`, fuera de la copia de
//! seguridad y de la carpeta de sincronización, porque incluyen el token.
//!
//! shortcut: solo series de Suwayomi (los archivos locales no tienen número de
//! capítulo); sumar vínculo por ítem local si hace falta.

use std::collections::HashSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use eframe::egui::{Align2, Context, RichText, ScrollArea, Sense, Ui, Window, vec2};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::core::settings::Language;
use crate::core::storage::{load_json, save_json};
use crate::core::workers::BgPool;
use crate::repos::images::RemoteImageCache;
use crate::ui::theme::Palette;
use crate::ui::widgets::{quiet_button, remote_cover, secondary_button, section_title, text_input};

const API: &str = "https://graphql.anilist.co";
const DEVELOPER_PAGE: &str = "https://anilist.co/settings/developer";
/// Donde Koma espera la respuesta de AniList. Tiene que coincidir, letra por
/// letra, con la Redirect URL del cliente.
const CALLBACK_ADDRESS: &str = "127.0.0.1:7823";
const CALLBACK_URL: &str = "http://127.0.0.1:7823/callback";
const CALLBACK_WAIT: Duration = Duration::from_secs(5 * 60);
/// Tope de la espera entre reintentos sin conexión.
const RETRY_MAX: Duration = Duration::from_secs(30 * 60);
/// Cuántas veces más lectores tiene que tener una obra para ganar un empate.
const POPULARITY_LEAD: u64 = 10;
/// Palabras que una fuente agrega al título sin cambiar de obra.
const HARMLESS: [&str; 13] = [
    "color", "colored", "coloured", "full", "fan", "digital", "official", "edition", "version",
    "comics", "webtoon", "manhwa", "manhua",
];
const FIELDS: &str = "id format popularity chapters synonyms title { romaji english native } \
     startDate { year } coverImage { medium } staff(perPage: 4) { edges { role node { name { full } } } }";

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Store {
    client_id: String,
    token: String,
    user: String,
    links: Vec<Link>,
    /// Series que se desvincularon a mano: no se vuelven a vincular solas.
    unlinked: Vec<(String, i64)>,
    /// Series leídas que todavía no tienen obra.
    pending: Vec<Pending>,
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

#[derive(Serialize, Deserialize)]
struct Pending {
    server: String,
    manga_id: i64,
    title: String,
    #[serde(default)]
    author: Option<String>,
    #[serde(default)]
    read: u32,
    /// Ya se buscó y quedó la duda: no se vuelve a buscar sola.
    #[serde(default)]
    asked: bool,
}

#[derive(Debug, Default)]
struct Media {
    id: i64,
    title: String,
    year: Option<i64>,
    /// Todos los nombres con los que AniList la conoce.
    names: Vec<String>,
    authors: Vec<String>,
    popularity: u64,
    chapters: Option<u64>,
    cover: Option<String>,
    novel: bool,
    one_shot: bool,
}

/// Por qué no salió un pedido: los dos primeros se reintentan solos.
#[derive(Debug)]
enum Failure {
    Offline,
    Busy(Duration),
    Error(String),
}

impl Failure {
    fn message(self) -> String {
        match self {
            Self::Offline => "AniList: sin conexión.".to_owned(),
            Self::Busy(wait) => format!(
                "AniList: demasiados pedidos, probá en {} s.",
                wait.as_secs()
            ),
            Self::Error(message) => message,
        }
    }
}

/// Ventana «Elegir»: candidatas de una serie.
struct Picker {
    key: (String, i64),
    title: String,
    query: String,
    loading: bool,
    results: Option<Vec<Media>>,
    problem: Option<String>,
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
        result: Result<Vec<Media>, Failure>,
    },
    /// Resultado de buscar sola una serie leída.
    Auto {
        key: (String, i64),
        result: Result<Vec<Media>, Failure>,
    },
    Sent {
        media_id: i64,
        progress: u32,
        result: Result<(), Failure>,
    },
}

pub struct AniList {
    path: PathBuf,
    store: Store,
    /// Un solo hilo: los envíos salen en orden y de a uno.
    pool: BgPool,
    tx: Sender<Event>,
    rx: Receiver<Event>,
    api: String,
    /// Hay una búsqueda automática o un envío en vuelo: sale de a uno.
    busy: bool,
    /// Lo que falló sin remedio en esta sesión, para no insistir.
    failed_sends: HashSet<i64>,
    failed_searches: HashSet<(String, i64)>,
    paused_until: Option<Instant>,
    offline_tries: u32,
    /// Hay que avisar, una sola vez por sesión, que quedaron series sin vincular.
    notify: bool,
    notified: bool,
    token_input: String,
    connecting: bool,
    /// Hay un hilo esperando la respuesta en `CALLBACK_ADDRESS`.
    listening: bool,
    /// Dirección que se intentó abrir: queda a mano por si la pestaña no se ve.
    opened: Option<String>,
    /// Por qué falló lo último del acceso. Queda en la tarjeta.
    problem: Option<String>,
    picker: Option<Picker>,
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
            api: API.to_owned(),
            busy: false,
            failed_sends: HashSet::new(),
            failed_searches: HashSet::new(),
            paused_until: None,
            offline_tries: 0,
            notify: false,
            notified: false,
            token_input: String::new(),
            connecting: false,
            listening: false,
            opened: None,
            problem: None,
            picker: None,
            errors,
        }
    }

    fn save(&mut self) {
        if let Err(error) = save_json(&self.path, &self.store) {
            self.errors.push(error);
        }
        // También si falló: el archivo anterior tiene que seguir siendo privado.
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
    /// serie sin vincular queda pendiente y se busca sola por su título.
    pub fn reached(
        &mut self,
        server: &str,
        manga_id: i64,
        title: &str,
        author: Option<&str>,
        number: f32,
    ) {
        // AniList cuenta capítulos enteros: el 45.5 no completa el 46.
        let number = number.max(0.0) as u32;
        if let Some(link) = self
            .store
            .links
            .iter_mut()
            .find(|link| link.server == server && link.manga_id == manga_id)
        {
            if number > link.read {
                link.read = number;
                self.failed_sends.remove(&link.media_id);
                self.save();
            }
            return;
        }
        let ignored = self
            .store
            .unlinked
            .iter()
            .any(|key| key.0 == server && key.1 == manga_id);
        if number == 0 || self.store.token.is_empty() || ignored {
            return;
        }
        match self
            .store
            .pending
            .iter_mut()
            .find(|pending| pending.server == server && pending.manga_id == manga_id)
        {
            Some(pending) if number > pending.read => pending.read = number,
            Some(_) => return,
            None => self.store.pending.push(Pending {
                server: server.to_owned(),
                manga_id,
                title: title.to_owned(),
                author: author.map(str::to_owned),
                read: number,
                asked: false,
            }),
        }
        self.save();
    }

    /// Hay que ofrecer «Elegir»; lo dice una sola vez.
    pub fn take_notice(&mut self) -> bool {
        std::mem::take(&mut self.notify)
    }

    /// «Elegir» está abierta: las teclas son suyas, no del lector.
    pub fn choosing(&self) -> bool {
        self.picker.is_some()
    }

    /// Abre «Elegir» con la primera serie que quedó en duda.
    pub fn choose_pending(&mut self, ctx: &Context) {
        if let Some(pending) = self.store.pending.iter().find(|pending| pending.asked) {
            let key = (pending.server.clone(), pending.manga_id);
            let title = pending.title.clone();
            self.open_picker(ctx, key, title);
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
                            self.failed_sends.clear();
                            self.failed_searches.clear();
                            self.paused_until = None;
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
                    if let Some(picker) = &mut self.picker
                        && picker.query == query
                    {
                        picker.loading = false;
                        match result {
                            Ok(results) => picker.results = Some(results),
                            Err(failure) => picker.problem = Some(failure.message()),
                        }
                    }
                }
                Event::Auto { key, result } => {
                    self.busy = false;
                    self.auto_link(key, result);
                }
                Event::Sent {
                    media_id,
                    progress,
                    result,
                } => {
                    self.busy = false;
                    match result {
                        Ok(()) => {
                            self.offline_tries = 0;
                            for link in &mut self.store.links {
                                if link.media_id == media_id {
                                    link.sent = link.sent.max(progress);
                                }
                            }
                            self.save();
                        }
                        Err(failure) => {
                            let Some(error) = self.back_off(failure) else {
                                continue;
                            };
                            // Token vencido o revocado: AniList no da refresh
                            // token, así que hay que volver a autorizar.
                            if rejected_token(&error) {
                                self.store.token.clear();
                                self.store.user.clear();
                                self.save();
                                self.problem = Some(error.clone());
                            } else {
                                // Se reintenta con el próximo capítulo o al reabrir.
                                self.failed_sends.insert(media_id);
                            }
                            self.errors.push(error);
                        }
                    }
                }
            }
        }
        self.next_job(ctx);
        std::mem::take(&mut self.errors)
    }

    /// Manda o busca una sola cosa pendiente; sin nada pendiente no hace nada.
    fn next_job(&mut self, ctx: &Context) {
        if self.busy || self.store.token.is_empty() {
            return;
        }
        let send = self
            .store
            .links
            .iter()
            .find(|link| link.read > link.sent && !self.failed_sends.contains(&link.media_id))
            .map(|link| (link.media_id, link.read));
        let search = self
            .store
            .pending
            .iter()
            .find(|pending| {
                !pending.asked
                    && !self
                        .failed_searches
                        .contains(&(pending.server.clone(), pending.manga_id))
            })
            .map(|pending| {
                let key = (pending.server.clone(), pending.manga_id);
                (key, pending.title.clone())
            });
        if send.is_none() && search.is_none() {
            return;
        }
        if let Some(until) = self.paused_until {
            let left = until.saturating_duration_since(Instant::now());
            if !left.is_zero() {
                ctx.request_repaint_after(left);
                return;
            }
            self.paused_until = None;
        }
        self.busy = true;
        let api = self.api.clone();
        if let Some((media_id, progress)) = send {
            let token = self.store.token.clone();
            self.spawn(ctx, move || Event::Sent {
                media_id,
                progress,
                result: send_progress(&api, &token, media_id, progress),
            });
        } else if let Some((key, title)) = search {
            self.spawn(ctx, move || Event::Auto {
                result: search_title(&api, &title),
                key,
            });
        }
    }

    /// Frena los pedidos si AniList no se pudo alcanzar o pidió una pausa.
    /// Devuelve el error cuando reintentar no sirve.
    fn back_off(&mut self, failure: Failure) -> Option<String> {
        let wait = match failure {
            Failure::Offline => {
                let wait = Duration::from_secs(30 << self.offline_tries.min(6));
                self.offline_tries += 1;
                wait.min(RETRY_MAX)
            }
            Failure::Busy(wait) => wait,
            Failure::Error(message) => return Some(message),
        };
        self.paused_until = Some(Instant::now() + wait);
        None
    }

    fn auto_link(&mut self, key: (String, i64), result: Result<Vec<Media>, Failure>) {
        let results = match result {
            Ok(results) => results,
            Err(failure) => {
                if let Some(error) = self.back_off(failure) {
                    self.errors.push(error);
                    self.failed_searches.insert(key);
                }
                return;
            }
        };
        self.offline_tries = 0;
        let Some(pending) = self
            .store
            .pending
            .iter_mut()
            .find(|pending| pending.server == key.0 && pending.manga_id == key.1)
        else {
            return;
        };
        match choose(&pending.title, pending.author.as_deref(), &results) {
            Some(media) => {
                let (media_id, title) = (media.id, media.title.clone());
                self.set_link(key, media_id, title);
            }
            None => {
                pending.asked = true;
                self.notify = !std::mem::replace(&mut self.notified, true);
                self.save();
            }
        }
    }

    fn set_link(&mut self, key: (String, i64), media_id: i64, title: String) {
        let (server, manga_id) = key;
        let read = self
            .store
            .pending
            .iter()
            .find(|pending| pending.server == server && pending.manga_id == manga_id)
            .map_or(0, |pending| pending.read);
        self.forget(&server, manga_id);
        self.failed_sends.remove(&media_id);
        self.store.links.push(Link {
            server,
            manga_id,
            media_id,
            title,
            read,
            sent: 0,
        });
        self.save();
    }

    /// Saca la serie de los vínculos, de lo pendiente y de lo ignorado.
    fn forget(&mut self, server: &str, manga_id: i64) {
        let other = |s: &str, id: i64| s != server || id != manga_id;
        self.store.links.retain(|l| other(&l.server, l.manga_id));
        self.store.pending.retain(|p| other(&p.server, p.manga_id));
        self.store.unlinked.retain(|key| other(&key.0, key.1));
    }

    /// No volver a vincular ni preguntar por esta serie.
    fn ignore(&mut self, server: &str, manga_id: i64) {
        self.forget(server, manga_id);
        self.store.unlinked.push((server.to_owned(), manga_id));
        self.save();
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
        let api = self.api.clone();
        self.spawn(ctx, move || Event::Connected {
            user: viewer(&api, &token),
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
            "Anota en tu lista de AniList hasta qué capítulo leíste las series de Suwayomi. Si no hay duda de qué obra es, se vinculan solas; si la hay, Koma pregunta. Los archivos locales no se anotan.",
            "Records on your AniList list how far you have read Suwayomi series. They link by themselves when there is no doubt which work it is; otherwise Koma asks. Local files are not recorded.",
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
            self.show_pending(ui, palette, lang);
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

    fn show_pending(&mut self, ui: &mut Ui, palette: &Palette, lang: Language) {
        if self.store.pending.is_empty() {
            return;
        }
        ui.label(lang.pick("Series sin vincular", "Series not linked"));
        let (mut pick, mut skip) = (None, None);
        for pending in &self.store.pending {
            ui.horizontal(|ui| {
                ui.label(format!(
                    "{} ({} {})",
                    pending.title,
                    lang.pick("capítulo", "chapter"),
                    pending.read
                ));
                let choose = lang.pick("Elegir", "Choose");
                if ui.add(secondary_button(choose, palette)).clicked() {
                    let key = (pending.server.clone(), pending.manga_id);
                    pick = Some((key, pending.title.clone()));
                }
                let never = lang.pick("No vincular", "Do not link");
                if ui.add(quiet_button(never, palette)).clicked() {
                    skip = Some((pending.server.clone(), pending.manga_id));
                }
            });
        }
        if let Some((key, title)) = pick {
            self.open_picker(ui.ctx(), key, title);
        }
        if let Some((server, manga_id)) = skip {
            self.ignore(&server, manga_id);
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
        let Some(link) = self.link(server, manga_id) else {
            let label = lang.pick("Vincular con AniList", "Link to AniList");
            if ui.add(secondary_button(label, palette)).clicked() {
                let key = (server.to_owned(), manga_id);
                self.open_picker(ui.ctx(), key, title.to_owned());
            }
            return;
        };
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
                self.ignore(server, manga_id);
            }
        });
    }

    fn open_picker(&mut self, ctx: &Context, key: (String, i64), title: String) {
        self.picker = Some(Picker {
            key,
            query: title.clone(),
            title,
            loading: false,
            results: None,
            problem: None,
        });
        self.run_search(ctx);
    }

    /// Ventana «Elegir»; las portadas se piden solo mientras está abierta.
    pub fn show_picker(
        &mut self,
        ctx: &Context,
        covers: &mut RemoteImageCache,
        palette: &Palette,
        lang: Language,
    ) {
        let Some(picker) = &mut self.picker else {
            return;
        };
        let mut open = true;
        let mut search_again = false;
        let mut chosen = None;
        Window::new(format!("AniList: {}", picker.title))
            .id(eframe::egui::Id::unique("koma_anilist_picker"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .show(ctx, |ui| {
                ui.set_width(440.0);
                ui.horizontal(|ui| {
                    let hint = lang.pick("Título, enlace o ID", "Title, link or ID");
                    let field = ui.add(text_input(&mut picker.query, hint).desired_width(300.0));
                    let entered = field.lost_focus()
                        && ui.input(|input| input.key_pressed(eframe::egui::Key::Enter));
                    let find = lang.pick("Buscar", "Search");
                    search_again = ui.add(secondary_button(find, palette)).clicked() || entered;
                    if picker.loading {
                        ui.spinner();
                    }
                });
                if let Some(problem) = &picker.problem {
                    ui.colored_label(palette.error, problem);
                }
                let Some(results) = &picker.results else {
                    return;
                };
                if results.is_empty() {
                    ui.label(lang.pick(
                        "Sin resultados. Probá con otro título o pegá el enlace de AniList.",
                        "No results. Try another title or paste the AniList link.",
                    ));
                }
                ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
                    for media in results {
                        ui.horizontal(|ui| {
                            // La portada ya es absoluta: la base no se usa.
                            let (_, cover) = remote_cover(
                                ui,
                                covers,
                                API,
                                media.cover.as_deref(),
                                vec2(46.0, 69.0),
                                100,
                                palette,
                                lang,
                                &media.title,
                                Sense::click(),
                            );
                            let mut clicked = cover.clicked();
                            ui.vertical(|ui| {
                                clicked |= ui.add(quiet_button(&media.title, palette)).clicked();
                                let detail = describe(media, lang);
                                ui.label(RichText::new(detail).color(palette.muted));
                            });
                            if clicked {
                                chosen = Some((media.id, media.title.clone()));
                            }
                        });
                    }
                });
            });
        if let Some((media_id, title)) = chosen {
            let key = picker.key.clone();
            self.picker = None;
            self.set_link(key, media_id, title);
        } else if !open {
            self.picker = None;
        } else if search_again {
            self.run_search(ctx);
        }
    }

    fn run_search(&mut self, ctx: &Context) {
        let Some(picker) = &mut self.picker else {
            return;
        };
        picker.loading = true;
        picker.results = None;
        picker.problem = None;
        let query = picker.query.clone();
        let api = self.api.clone();
        self.spawn(ctx, move || Event::Found {
            result: lookup(&api, &query),
            query,
        });
    }
}

/// Año, autores y capítulos de una candidata.
fn describe(media: &Media, lang: Language) -> String {
    let mut parts = Vec::new();
    parts.extend(media.year.map(|year| year.to_string()));
    if !media.authors.is_empty() {
        parts.push(media.authors.join(" y "));
    }
    parts.extend(
        media
            .chapters
            .map(|count| format!("{count} {}", lang.pick("capítulos", "chapters"))),
    );
    parts.join(", ")
}

/// El título sin paréntesis, corchetes ni coletillas como «Digital Colored».
/// El booleano dice si todo lo quitado es inocuo: si no, «(Doujinshi)» o
/// «(2020)» podrían ser otra obra y no alcanza para vincular sola.
fn cleaned(title: &str) -> (String, bool) {
    let harmless = |word: &str| HARMLESS.contains(&plain(word).as_str());
    let (mut kept, mut inside) = (String::new(), String::new());
    let mut depth = 0u32;
    for c in title.chars() {
        match c {
            '(' | '[' | '{' => {
                depth += 1;
                inside.push(' ');
            }
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            c if depth > 0 => inside.push(c),
            c => kept.push(c),
        }
    }
    let mut words: Vec<&str> = kept.split_whitespace().collect();
    let mut tail = words.len();
    while tail > 1 && (harmless(words[tail - 1]) || plain(words[tail - 1]).is_empty()) {
        tail -= 1;
    }
    let colored =
        |word: &&str| ["color", "colored", "coloured", "digital"].contains(&plain(word).as_str());
    if words[tail..].iter().any(colored) {
        words.truncate(tail);
    }
    let safe = inside
        .split(|c: char| !c.is_alphanumeric())
        .all(|word| word.is_empty() || harmless(word));
    let words = words.join(" ");
    (words.trim_end_matches(['-', ':', ' ']).to_owned(), safe)
}

/// Palabras del nombre ordenadas: «Oda Eiichirou» y «Eiichirou Oda» coinciden.
fn name_words(name: &str) -> Vec<String> {
    let mut words: Vec<String> = name.split_whitespace().map(plain).collect();
    words.retain(|word| !word.is_empty());
    words.sort();
    words
}

/// La obra a vincular sola, o `None` si queda alguna duda: anotar en la
/// equivocada tocaría la lista pública de quien lee.
fn choose<'a>(title: &str, author: Option<&str>, results: &'a [Media]) -> Option<&'a Media> {
    let (short, safe) = cleaned(title);
    let mut names = vec![plain(title)];
    if safe {
        names.push(plain(&short));
    }
    let mut same: Vec<&Media> = names
        .iter()
        .filter(|name| !name.is_empty())
        .map(|name| {
            results
                .iter()
                .filter(|m| !m.novel && m.names.iter().any(|other| plain(other) == *name))
                .collect::<Vec<_>>()
        })
        .find(|found| !found.is_empty())?;
    if same.len() > 1 && same.iter().any(|media| !media.one_shot) {
        same.retain(|media| !media.one_shot);
    }
    if same.len() > 1
        && let Some(author) = author
    {
        let wanted: Vec<Vec<String>> = author
            .split([',', ';', '&', '/'])
            .map(name_words)
            .filter(|words| !words.is_empty())
            .collect();
        let by_author: Vec<&Media> = same
            .iter()
            .copied()
            .filter(|m| m.authors.iter().any(|a| wanted.contains(&name_words(a))))
            .collect();
        if !by_author.is_empty() {
            same = by_author;
        }
    }
    same.sort_by_key(|media| std::cmp::Reverse(media.popularity));
    match same[..] {
        [only] => Some(only),
        [first, second, ..]
            if first.popularity >= second.popularity.max(1).saturating_mul(POPULARITY_LEAD) =>
        {
            Some(first)
        }
        _ => None,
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

fn graphql(
    api: &str,
    token: Option<&str>,
    query: &str,
    variables: Value,
) -> Result<Value, Failure> {
    let error = |message: String| Failure::Error(format!("AniList: {message}"));
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|cause| error(cause.to_string()))?;
    let mut request = client
        .post(api)
        .json(&json!({ "query": query, "variables": variables }));
    if let Some(token) = token {
        request = request.bearer_auth(token);
    }
    let response = request.send().map_err(|_| Failure::Offline)?;
    let status = response.status();
    if status.as_u16() == 429 {
        let seconds = response
            .headers()
            .get("retry-after")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse().ok())
            .unwrap_or(60);
        return Err(Failure::Busy(Duration::from_secs(seconds)));
    }
    if status.is_server_error() {
        return Err(Failure::Offline);
    }
    let body: Value = response
        .json()
        .map_err(|_| error(format!("HTTP {status}")))?;
    if let Some(message) = body["errors"][0]["message"].as_str() {
        return Err(error(message.to_owned()));
    }
    if !status.is_success() {
        return Err(error(format!("HTTP {status}")));
    }
    Ok(body["data"].clone())
}

fn viewer(api: &str, token: &str) -> Result<String, String> {
    let data = graphql(api, Some(token), "query { Viewer { name } }", json!({}))
        .map_err(Failure::message)?;
    data["Viewer"]["name"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| "AniList: respuesta sin usuario".to_owned())
}

fn search_manga(api: &str, search: &str) -> Result<Vec<Media>, Failure> {
    let query = format!(
        "query ($s: String) {{ Page(perPage: 20) \
         {{ media(search: $s, type: MANGA, sort: SEARCH_MATCH) {{ {FIELDS} }} }} }}"
    );
    let data = graphql(api, None, &query, json!({ "s": search }))?;
    Ok(parse_media(&data))
}

/// Busca con el título tal cual y, si cambia, también con el limpio.
fn search_title(api: &str, title: &str) -> Result<Vec<Media>, Failure> {
    let mut results = search_manga(api, title)?;
    let (short, _) = cleaned(title);
    if !short.is_empty() && short != title {
        for media in search_manga(api, &short)? {
            if results.iter().all(|known| known.id != media.id) {
                results.push(media);
            }
        }
    }
    Ok(results)
}

/// El número de obra, si lo escrito es un ID o un enlace de AniList.
fn id_in(text: &str) -> Option<i64> {
    let text = text.trim();
    match text.split_once("anilist.co/manga/") {
        Some((_, rest)) => rest.split(['/', '?', '#']).next()?.parse().ok(),
        None => text.parse().ok(),
    }
}

/// Lo que se escribe en «Elegir»: un título, un enlace o un ID.
fn lookup(api: &str, text: &str) -> Result<Vec<Media>, Failure> {
    let Some(id) = id_in(text) else {
        return search_manga(api, text);
    };
    let query = format!(
        "query ($i: Int) {{ Page(perPage: 1) {{ media(id: $i, type: MANGA) {{ {FIELDS} }} }} }}"
    );
    let data = graphql(api, None, &query, json!({ "i": id }))?;
    Ok(parse_media(&data))
}

fn parse_media(data: &Value) -> Vec<Media> {
    let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
    list(&data["Page"]["media"])
        .iter()
        .filter_map(|media| {
            let title = media["title"]["romaji"]
                .as_str()
                .or_else(|| media["title"]["english"].as_str())?;
            let names = ["romaji", "english", "native"]
                .iter()
                .filter_map(|kind| media["title"][kind].as_str().map(str::to_owned))
                .chain(
                    list(&media["synonyms"])
                        .iter()
                        .filter_map(|name| name.as_str().map(str::to_owned)),
                )
                .collect();
            let authors = list(&media["staff"]["edges"])
                .iter()
                .filter(|edge| {
                    let role = edge["role"].as_str().unwrap_or_default();
                    ["Story", "Art", "Original"]
                        .iter()
                        .any(|kind| role.starts_with(kind))
                })
                .filter_map(|edge| edge["node"]["name"]["full"].as_str().map(str::to_owned))
                .collect();
            let chapters = media["chapters"].as_u64();
            Some(Media {
                id: media["id"].as_i64()?,
                title: title.to_owned(),
                year: media["startDate"]["year"].as_i64(),
                names,
                authors,
                popularity: media["popularity"].as_u64().unwrap_or(0),
                chapters,
                cover: media["coverImage"]["medium"].as_str().map(str::to_owned),
                novel: media["format"] == "NOVEL",
                one_shot: media["format"] == "ONE_SHOT" || chapters == Some(1),
            })
        })
        .collect()
}

/// Sube el progreso solo si supera lo que ya figura en tu lista.
fn send_progress(api: &str, token: &str, media_id: i64, progress: u32) -> Result<(), Failure> {
    let data = graphql(
        api,
        Some(token),
        "query ($m: Int) { Media(id: $m) { chapters mediaListEntry { progress status } } }",
        json!({ "m": media_id }),
    )?;
    let entry = &data["Media"]["mediaListEntry"];
    if entry["progress"].as_u64().unwrap_or(0) >= u64::from(progress) {
        return Ok(());
    }
    let mut variables = json!({ "m": media_id, "p": progress });
    // AniList solo da el total de las obras terminadas.
    let last = data["Media"]["chapters"]
        .as_u64()
        .is_some_and(|total| total > 0 && u64::from(progress) >= total);
    // «Completado» y «releyendo» se respetan.
    if matches!(
        entry["status"].as_str(),
        None | Some("PLANNING" | "PAUSED" | "DROPPED" | "CURRENT")
    ) {
        if last {
            variables["s"] = json!("COMPLETED");
        } else if entry["status"] != "CURRENT" {
            variables["s"] = json!("CURRENT");
        }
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
                    // Una respuesta que empieza con «HTTP/» va tal cual.
                    if reply.starts_with("HTTP/") {
                        reader.get_mut().write_all(reply.as_bytes()).unwrap();
                    } else {
                        write!(
                            reader.get_mut(),
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\
                             Connection: close\r\nContent-Length: {}\r\n\r\n{reply}",
                            reply.len()
                        )
                        .unwrap();
                    }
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
        assert_eq!(error.message(), "AniList: Invalid token");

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
                result: Err(Failure::Error("AniList: Invalid token".into())),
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

    fn media(id: i64, name: &str, author: &str, popularity: u64) -> Media {
        Media {
            id,
            title: name.to_owned(),
            names: vec![name.to_owned()],
            authors: vec![author.to_owned()],
            popularity,
            ..Media::default()
        }
    }

    #[test]
    fn the_main_work_wins_and_doubt_asks() {
        let chosen =
            |title, author, results: &[Media]| choose(title, author, results).map(|m| m.id);
        let mut one_shot = media(2, "One Piece", "Quzilax", 226);
        one_shot.one_shot = true;
        let mut novel = media(3, "One Piece", "Otra", 900_000);
        novel.novel = true;
        let piece = [
            one_shot,
            media(1, "ONE PIECE", "Eiichirou Oda", 240_000),
            novel,
        ];
        assert_eq!(chosen("One Piece", None, &piece), Some(1));
        assert_eq!(chosen("One Piece (Color)", None, &piece), Some(1));
        assert_eq!(
            chosen("One Piece - Digital Colored Comics", None, &piece),
            Some(1)
        );
        assert_eq!(chosen("One Piece (Doujinshi)", None, &piece), None);

        let twins = [
            media(1, "Twin", "Ana Ruiz", 500),
            media(2, "Twin", "Leo Paz", 400),
        ];
        assert_eq!(chosen("Twin", None, &twins), None);
        assert_eq!(chosen("Twin", Some("Paz Leo"), &twins), Some(2));
        let famous = [media(1, "Twin", "A", 5000), media(2, "Twin", "B", 400)];
        assert_eq!(chosen("Twin", None, &famous), Some(1));

        assert_eq!(
            id_in("https://anilist.co/manga/30013/ONE-PIECE/"),
            Some(30013)
        );
        assert_eq!(id_in(" 30013 "), Some(30013));
        assert_eq!(id_in("One Piece"), None);
    }

    #[test]
    fn a_doubt_is_saved_and_asked_about_once() {
        let dir = std::env::temp_dir().join(format!("koma-anilist-auto-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut anilist = AniList::new(&dir);
        anilist.store.token = "a.b.c".into();
        anilist.reached("s", 1, "Solo Leveling", None, 12.0);
        anilist.reached("s", 2, "Twin", None, 3.0);
        anilist.auto_link(
            ("s".into(), 1),
            Ok(vec![media(7, "SOLO LEVELING!", "A", 10)]),
        );
        let twins = || vec![media(1, "Twin", "A", 2), media(2, "Twin", "B", 2)];
        anilist.auto_link(("s".into(), 2), Ok(twins()));
        assert!(anilist.take_notice() && !anilist.take_notice());
        let link = anilist.link("s", 1).unwrap();
        assert_eq!((link.media_id, link.read), (7, 12));

        let saved = AniList::new(&dir);
        let pending = &saved.store.pending;
        assert_eq!(pending.len(), 1);
        assert!(pending[0].asked && pending[0].read == 3);
        anilist.set_link(("s".into(), 2), 2, "Twin".into());
        assert_eq!(anilist.link("s", 2).unwrap().read, 3);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_chapter_waits_for_the_connection_and_the_rate_limit() {
        let dir = std::env::temp_dir().join(format!("koma-anilist-wait-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut anilist = AniList::new(&dir);
        anilist.store.token = "a.b.c".into();
        anilist.set_link(("s".into(), 1), 7, "T".into());
        anilist.reached("s", 1, "T", None, 5.0);
        let ctx = Context::default();
        // Avanza hasta que termine el pedido en vuelo.
        let settle = |anilist: &mut AniList| {
            let mut errors = anilist.tick(&ctx);
            while anilist.busy {
                thread::sleep(Duration::from_millis(5));
                errors.extend(anilist.tick(&ctx));
            }
            assert!(errors.is_empty(), "{errors:?}");
        };

        anilist.api = "http://127.0.0.1:1".into();
        settle(&mut anilist);
        assert!(anilist.paused_until.is_some());

        let (api, server) = serve(vec![
            "HTTP/1.1 429 Too Many Requests\r\nRetry-After: 40\r\n\
             Connection: close\r\nContent-Length: 0\r\n\r\n",
            r#"{"data":{"Media":{"chapters":5,"mediaListEntry":{"progress":4,"status":"CURRENT"}}}}"#,
            r#"{"data":{"SaveMediaListEntry":{"progress":5}}}"#,
        ]);
        anilist.api = api;
        anilist.paused_until = None;
        settle(&mut anilist);
        let wait = anilist.paused_until.unwrap() - Instant::now();
        assert!(wait > Duration::from_secs(30) && wait <= Duration::from_secs(40));

        anilist.paused_until = None;
        settle(&mut anilist);
        assert_eq!(anilist.link("s", 1).unwrap().sent, 5);
        let bodies = server.join().unwrap();
        assert_eq!(bodies[2]["variables"]["s"], "COMPLETED");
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
        anilist.reached("s", 1, "T", None, 45.5);
        anilist.reached("s", 1, "T", None, 3.0);
        anilist.reached("s", 2, "T", None, 90.0);
        assert_eq!(AniList::new(&dir).link("s", 1).unwrap().read, 45);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
