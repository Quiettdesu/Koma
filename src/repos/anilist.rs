//! AniList: anota en tu lista hasta qué capítulo leíste las series vinculadas.
//! El acceso y los vínculos viven en `anilist.json`, fuera de la copia de
//! seguridad y de la carpeta de sincronización, porque incluyen el token.
//!
//! shortcut: solo series de Suwayomi (los archivos locales no tienen número de
//! capítulo); sumar vínculo por ítem local si hace falta.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use eframe::egui::{Context, RichText, TextEdit, Ui};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::core::settings::Language;
use crate::core::storage::{load_json, save_json};
use crate::core::workers::BgPool;
use crate::ui::text::bold_font;
use crate::ui::theme::Palette;
use crate::ui::widgets::{quiet_button, secondary_button};

const API: &str = "https://graphql.anilist.co";
const DEVELOPER_PAGE: &str = "https://anilist.co/settings/developer";
const PIN_REDIRECT: &str = "https://anilist.co/api/v2/oauth/pin";

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Store {
    client_id: String,
    token: String,
    user: String,
    links: Vec<Link>,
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
    Found {
        query: String,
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
    search: Option<Search>,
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
            search: None,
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

    /// Se terminó de leer el capítulo `number`. Nunca baja lo ya anotado.
    pub fn reached(&mut self, server: &str, manga_id: i64, number: f32) {
        // AniList cuenta capítulos enteros: el 45.5 no completa el 46.
        let number = number.max(0.0) as u32;
        let Some(link) = self
            .store
            .links
            .iter_mut()
            .find(|link| link.server == server && link.manga_id == manga_id)
        else {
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
                            self.dirty = true;
                            self.save();
                        }
                        Err(error) => self.errors.push(error),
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
                        // Se reintenta con el próximo capítulo o al reabrir Koma.
                        Err(error) => self.errors.push(error),
                    }
                }
            }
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

    fn spawn(&self, ctx: &Context, job: impl FnOnce() -> Event + Send + 'static) {
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        self.pool.spawn(move || {
            let _ = tx.send(job());
            ctx.request_repaint();
        });
    }

    /// Tarjeta de Ajustes.
    pub fn show_settings(&mut self, ui: &mut Ui, palette: &Palette, lang: Language) {
        let muted = |text: &str| RichText::new(text).color(palette.muted);
        ui.label(
            RichText::new("AniList")
                .font(bold_font(14.0))
                .color(palette.text),
        );
        ui.label(muted(lang.pick(
            "Anota en tu lista de AniList hasta qué capítulo leíste las series de Suwayomi que vincules.",
            "Records on your AniList list how far you have read the Suwayomi series you link.",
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
            ui.label(PIN_REDIRECT);
            let copy = lang.pick("Copiar", "Copy");
            if ui.add(quiet_button(copy, palette)).clicked() {
                ui.ctx().copy_text(PIN_REDIRECT.to_owned());
            }
            let open = lang.pick("Abrir la página", "Open the page");
            if ui.add(secondary_button(open, palette)).clicked() {
                self.open(DEVELOPER_PAGE);
            }
        });
        ui.label(muted(lang.pick(
            "2. Pegá el número de Client ID y autorizá a Koma.",
            "2. Paste the Client ID number and authorize Koma.",
        )));
        ui.horizontal(|ui| {
            ui.add(
                TextEdit::singleline(&mut self.store.client_id)
                    .hint_text("Client ID")
                    .desired_width(140.0),
            );
            let id = self.store.client_id.trim().to_owned();
            let valid = !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit());
            let authorize = lang.pick("Autorizar en el navegador", "Authorize in the browser");
            if ui
                .add_enabled(valid, secondary_button(authorize, palette))
                .clicked()
            {
                self.save();
                self.open(&format!(
                    "https://anilist.co/api/v2/oauth/authorize?client_id={id}&response_type=token"
                ));
            }
        });
        ui.label(muted(lang.pick(
            "3. Pegá acá el token que te muestra AniList.",
            "3. Paste here the token AniList shows you.",
        )));
        ui.horizontal(|ui| {
            ui.add(
                TextEdit::singleline(&mut self.token_input)
                    .password(true)
                    .hint_text("Token")
                    .desired_width(320.0),
            );
            let token = self.token_input.trim().to_owned();
            let ready = !token.is_empty() && !self.connecting;
            let connect = lang.pick("Conectar", "Connect");
            if ui
                .add_enabled(ready, secondary_button(connect, palette))
                .clicked()
            {
                self.connecting = true;
                let ctx = ui.ctx().clone();
                self.spawn(&ctx, move || Event::Connected {
                    user: viewer(API, &token),
                    token,
                });
            }
            if self.connecting {
                ui.spinner();
            }
        });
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
                std::thread::spawn(move || child.wait());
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
                ui.add(TextEdit::singleline(&mut search.query).desired_width(320.0));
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
         { id title { romaji english } startDate { year } } } }",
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
        anilist.reached("s", 1, 45.5);
        anilist.reached("s", 1, 3.0);
        anilist.reached("s", 2, 90.0);
        assert_eq!(AniList::new(&dir).link("s", 1).unwrap().read, 45);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
