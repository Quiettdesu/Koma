//! Modelos persistidos en `library.json`.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::core::library::{is_book_path, is_epub_path};

/// Tipo de contenido de un ítem de la biblioteca.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ItemType {
    #[default]
    Manhwa,
    Manga,
    Book,
}

/// Un título o unidad de lectura detectada por el escáner.
///
/// En v0.1 cada carpeta con imágenes o cada `.cbz` es una unidad de lectura.
/// `last_chapter` se conserva en el esquema (siempre `null`) para títulos
/// multicapítulo futuros.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryItem {
    pub id: String,
    pub title: String,
    /// Ruta normalizada con separadores `/` (ver [`crate::core::storage`]).
    pub path: String,
    #[serde(rename = "type")]
    pub item_type: ItemType,
    #[serde(default)]
    pub last_chapter: Option<String>,
    #[serde(default)]
    pub last_page: u32,
    #[serde(default = "default_total_pages")]
    pub total_pages: u32,
    pub updated_at: DateTime<Utc>,
    /// Última vez que el usuario abrió el ítem en el lector. `None` hasta la
    /// primera apertura; se omite del JSON para no alterar ítems no abiertos.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opened_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    /// Milésimas ya leídas dentro de `last_page`: del capítulo en un EPUB y,
    /// en lectura en cascada, de la página que está en el borde de arriba.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub chapter_permille: u16,
    /// Tamaño y fecha del archivo al escanearlo, para no volver a abrirlo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stamp: Option<String>,
}

fn is_zero(value: &u16) -> bool {
    *value == 0
}

fn default_total_pages() -> u32 {
    1
}

impl LibraryItem {
    /// Actualiza el progreso de lectura. Devuelve `true` si hubo cambios.
    ///
    /// `last_page` es un índice 0-based y siempre queda dentro de `0..total_pages`.
    pub fn set_progress(&mut self, page: u32, total_pages: u32) -> bool {
        let total = total_pages.max(1);
        let page = page.min(total - 1);
        let changed = self.last_page != page || self.total_pages != total;
        if changed {
            self.last_page = page;
            self.total_pages = total;
            self.updated_at = Utc::now();
        }
        changed
    }

    /// Posición exacta: página (o capítulo de EPUB) y milésimas dentro de ella.
    pub fn set_book_progress(&mut self, chapter: u32, chapters: u32, permille: u16) -> bool {
        let permille = permille.min(1000);
        let moved = self.set_progress(chapter, chapters);
        let changed = moved || self.chapter_permille != permille;
        if changed {
            self.chapter_permille = permille;
            self.updated_at = Utc::now();
        }
        changed
    }

    pub fn is_epub(&self) -> bool {
        is_epub_path(Path::new(&self.path))
    }

    /// Si ya se avanzó algo desde el principio.
    pub fn started(&self) -> bool {
        self.last_page > 0 || self.chapter_permille > 0
    }

    /// Parte leída, de 0 a 1.
    pub fn fraction(&self) -> f32 {
        let total = self.total_pages.max(1) as f32;
        if self.is_epub() {
            (self.last_page as f32 + f32::from(self.chapter_permille) / 1000.0) / total
        } else {
            self.display_page() as f32 / total
        }
    }

    /// Clave del Historial: la carpeta para una serie, el archivo para un libro.
    pub fn history_key(&self) -> &str {
        if is_book_path(Path::new(&self.path)) {
            &self.path
        } else {
            self.series_key()
        }
    }

    /// Marca el ítem como abierto recientemente para que aparezca en el
    /// historial aunque todavía no se haya pasado de la primera página.
    pub fn touch_history(&mut self) -> bool {
        let previous = self.opened_at;
        self.opened_at = Some(Utc::now());
        previous != self.opened_at
    }

    /// Carpeta padre: los ítems locales que la comparten forman una serie.
    pub fn series_key(&self) -> &str {
        self.path.rsplit_once('/').map_or("", |(parent, _)| parent)
    }

    /// Página actual en formato 1-based para mostrar al usuario.
    pub fn display_page(&self) -> u32 {
        self.last_page
            .saturating_add(1)
            .min(self.total_pages.max(1))
    }
}

/// Progreso de lectura local de un capítulo remoto de Suwayomi.
///
/// Se guarda en `library.json` para no depender del servidor para recordar la
/// última página leída. `server` es la URL normalizada de la instancia.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteProgress {
    pub server: String,
    pub chapter_id: i64,
    pub manga_id: i64,
    pub title: String,
    #[serde(default)]
    pub last_page: u32,
    #[serde(default = "default_total_pages")]
    pub total_pages: u32,
    pub updated_at: DateTime<Utc>,
    /// Milésimas de `last_page` ya pasadas en lectura en cascada.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub permille: u16,
}

impl RemoteProgress {
    /// `title` se guarda como «Serie — Capítulo».
    pub fn series_title(&self) -> &str {
        let series = self.title.split_once(" — ");
        series
            .map_or(self.title.as_str(), |(series, _)| series)
            .trim()
    }

    pub fn chapter_name(&self) -> &str {
        self.title.split_once(" — ").map_or("", |(_, c)| c).trim()
    }
}

/// Serie remota marcada como «Para leer» (bookmark local, no toca el servidor).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteBookmark {
    pub server: String,
    pub manga_id: i64,
    #[serde(default)]
    pub source_id: Option<i64>,
    pub title: String,
    #[serde(default)]
    pub thumbnail_url: Option<String>,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub genre: Vec<String>,
    #[serde(default)]
    pub status: String,
    pub updated_at: DateTime<Utc>,
    /// Capítulos ya vistos; `None` hasta la primera consulta de novedades.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen: Option<BTreeSet<String>>,
    /// Capítulos que la fuente listó en la última consulta, y cuándo fue.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest: Option<BTreeSet<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_at: Option<DateTime<Utc>>,
}

/// Capítulos leídos de una serie remota, aparte del progreso para no mover el Historial.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteRead {
    pub server: String,
    pub manga_id: i64,
    pub chapters: BTreeSet<i64>,
}

/// Contenido completo de `library.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryData {
    #[serde(default)]
    pub items: Vec<LibraryItem>,
    /// Progreso local de capítulos leídos vía Suwayomi.
    #[serde(default)]
    pub remote_progress: Vec<RemoteProgress>,
    /// Series remotas marcadas como «Para leer».
    #[serde(default)]
    pub remote_bookmarks: Vec<RemoteBookmark>,
    #[serde(default)]
    pub remote_read: Vec<RemoteRead>,
    /// Categorías del usuario y las claves (`local_key`/`remote_key`) de cada una.
    #[serde(default)]
    pub categories: BTreeMap<String, BTreeSet<String>>,
    /// Carpetas elegidas, para poder reescanearlas.
    #[serde(default)]
    pub library_roots: Vec<String>,
    /// Marcadores por id de ítem. Quedan si se quita el título, así vuelven al
    /// agregarlo de nuevo.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub marks: BTreeMap<String, Vec<Mark>>,
    /// Último cambio de los marcadores de cada ítem, para sincronizarlos.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub marks_at: BTreeMap<String, DateTime<Utc>>,
    /// Trazos del resaltador por título local o capítulo remoto. No se
    /// sincronizan entre equipos; sí van en la copia de seguridad.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub highlights: BTreeMap<String, Vec<Highlight>>,
    /// Lo mismo para el texto de los EPUB.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub text_highlights: BTreeMap<String, Vec<TextHighlight>>,
}

/// Un tramo de texto resaltado. `start` y `end` son letras dentro del bloque,
/// así no dependen del tamaño ni del ancho de la letra.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextHighlight {
    pub chapter: u32,
    pub block: u32,
    pub start: u32,
    pub end: u32,
    /// Letras del bloque al marcarlo: si cambió, el tramo no se dibuja.
    pub len: u32,
    pub color: u8,
    /// Porcentaje.
    pub opacity: u8,
}

/// Un trazo del resaltador. Posiciones en diezmilésimas de la página entera.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Highlight {
    pub page: u32,
    pub color: u8,
    /// Porcentaje.
    pub opacity: u8,
    /// Diezmilésimas del ancho de página.
    pub width: u16,
    /// Alto sobre ancho de la página al marcarla, en milésimas.
    pub aspect: u16,
    pub points: Vec<(u16, u16)>,
}

/// Un punto marcado de un título, con su nota.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mark {
    /// Página, o capítulo en un EPUB, desde 0.
    pub page: u32,
    #[serde(default)]
    pub permille: u16,
    #[serde(default)]
    pub note: String,
}

pub fn local_key(item_id: &str) -> String {
    format!("local:{item_id}")
}

pub fn remote_key(server: &str, manga_id: i64) -> String {
    format!("remote:{server}:{manga_id}")
}

impl LibraryData {
    /// Pone o saca claves de una categoría; al poner, la crea si no existe.
    /// `false` si ese punto ya estaba marcado.
    pub fn add_mark(&mut self, item_id: &str, page: u32, permille: u16) -> bool {
        let marks = self.marks.entry(item_id.to_owned()).or_default();
        if marks
            .iter()
            .any(|mark| mark.page == page && mark.permille.abs_diff(permille) <= 20)
        {
            return false;
        }
        marks.push(Mark {
            page,
            permille,
            note: String::new(),
        });
        marks.sort_by_key(|mark| (mark.page, mark.permille));
        self.marks_at.insert(item_id.to_owned(), Utc::now());
        true
    }

    #[cfg(test)]
    pub fn remove_marks(&mut self, item_id: &str) {
        self.marks.remove(item_id);
        self.marks_at.insert(item_id.to_owned(), Utc::now());
    }

    pub fn set_category(&mut self, name: &str, keys: &[String], on: bool) -> bool {
        let name = name.trim();
        if name.is_empty() {
            return false;
        }
        let mut changed = false;
        if on {
            let set = self.categories.entry(name.to_owned()).or_default();
            for key in keys {
                changed |= set.insert(key.clone());
            }
        } else if let Some(set) = self.categories.get_mut(name) {
            for key in keys {
                changed |= set.remove(key);
            }
        }
        changed
    }

    /// Borra la categoría; los libros y series siguen en la biblioteca.
    pub fn remove_category(&mut self, name: &str) -> bool {
        self.categories.remove(name).is_some()
    }

    /// Busca el progreso local de un capítulo remoto.
    pub fn remote_progress(&self, server: &str, chapter_id: i64) -> Option<&RemoteProgress> {
        self.remote_progress
            .iter()
            .find(|progress| progress.server == server && progress.chapter_id == chapter_id)
    }

    /// Progreso más reciente de una serie remota (para «Continuar leyendo»).
    pub fn latest_progress_for_manga(
        &self,
        server: &str,
        manga_id: i64,
    ) -> Option<&RemoteProgress> {
        self.remote_progress
            .iter()
            .filter(|progress| progress.server == server && progress.manga_id == manga_id)
            .max_by_key(|progress| (progress.updated_at, progress.chapter_id))
    }

    /// Historial remoto agrupado por serie: una entrada por `(server, manga_id)`
    /// con el capítulo leído más recientemente.
    pub fn remote_history(&self) -> Vec<&RemoteProgress> {
        let mut latest: Vec<&RemoteProgress> = Vec::new();
        for progress in &self.remote_progress {
            match latest.iter_mut().find(|entry| {
                entry.server == progress.server && entry.manga_id == progress.manga_id
            }) {
                Some(existing) => {
                    if (progress.updated_at, progress.chapter_id)
                        > (existing.updated_at, existing.chapter_id)
                    {
                        *existing = progress;
                    }
                }
                None => latest.push(progress),
            }
        }
        latest.sort_by_key(|progress| Reverse((progress.updated_at, progress.chapter_id)));
        latest
    }

    /// Historial local agrupado por serie: el capítulo abierto más
    /// recientemente de cada carpeta.
    pub fn local_history(&self) -> Vec<&LibraryItem> {
        let mut opened: Vec<&LibraryItem> = self
            .items
            .iter()
            .filter(|item| item.opened_at.is_some())
            .collect();
        opened.sort_by_key(|item| Reverse(item.opened_at));
        let mut seen = std::collections::HashSet::new();
        opened.retain(|item| seen.insert(item.history_key()));
        opened
    }

    /// Cantidad de filas que muestra la pestaña Historial.
    pub fn history_count(&self) -> usize {
        self.remote_history().len() + self.local_history().len()
    }

    /// Marca un capítulo remoto como recién abierto para que encabece el
    /// historial aunque la página guardada no haya cambiado.
    pub fn touch_remote_progress(&mut self, server: &str, chapter_id: i64) -> bool {
        if let Some(progress) = self
            .remote_progress
            .iter_mut()
            .find(|progress| progress.server == server && progress.chapter_id == chapter_id)
        {
            progress.updated_at = Utc::now();
            true
        } else {
            false
        }
    }

    /// Elimina del historial todos los capítulos remotos de una serie.
    /// Devuelve cuántas entradas de progreso se quitaron.
    pub fn remove_remote_history(&mut self, server: &str, manga_id: i64) -> usize {
        let before = self.remote_progress.len();
        self.remote_progress
            .retain(|progress| !(progress.server == server && progress.manga_id == manga_id));
        before - self.remote_progress.len()
    }

    /// Oculta del historial la serie local de un ítem, sin borrar nada de la
    /// biblioteca ni perder el progreso de lectura.
    pub fn remove_local_history(&mut self, item_id: &str) -> bool {
        let Some(key) = self
            .items
            .iter()
            .find(|item| item.id == item_id)
            .map(|item| item.history_key().to_owned())
        else {
            return false;
        };
        let mut changed = false;
        for item in &mut self.items {
            if item.history_key() == key {
                changed |= item.opened_at.take().is_some();
            }
        }
        changed
    }

    /// Limpia todo el historial (remoto y local). Devuelve `true` si cambió algo.
    pub fn clear_history(&mut self) -> bool {
        let had_remote = !self.remote_progress.is_empty();
        let mut changed_local = false;
        self.remote_progress.clear();
        for item in &mut self.items {
            if item.opened_at.take().is_some() {
                changed_local = true;
            }
        }
        had_remote || changed_local
    }

    /// Indica si una serie remota está marcada como «Para leer».
    pub fn is_bookmarked(&self, server: &str, manga_id: i64) -> bool {
        self.remote_bookmarks
            .iter()
            .any(|bookmark| bookmark.server == server && bookmark.manga_id == manga_id)
    }

    /// Inserta o actualiza un bookmark local. Devuelve `true` si cambió.
    pub fn set_bookmark(&mut self, mut bookmark: RemoteBookmark) -> bool {
        bookmark.updated_at = Utc::now();
        if let Some(existing) = self
            .remote_bookmarks
            .iter_mut()
            .find(|item| item.server == bookmark.server && item.manga_id == bookmark.manga_id)
        {
            let changed = existing.source_id != bookmark.source_id
                || existing.title != bookmark.title
                || existing.thumbnail_url != bookmark.thumbnail_url
                || existing.author != bookmark.author
                || existing.description != bookmark.description
                || existing.genre != bookmark.genre
                || existing.status != bookmark.status;
            if changed {
                bookmark.seen = bookmark.seen.or_else(|| existing.seen.take());
                bookmark.latest = bookmark.latest.or_else(|| existing.latest.take());
                bookmark.checked_at = bookmark.checked_at.or(existing.checked_at);
                *existing = bookmark;
            } else {
                existing.updated_at = Utc::now();
            }
            return changed;
        }
        self.remote_bookmarks.push(bookmark);
        true
    }

    /// Quita un ítem local o, con `whole_folder`, todos los de su carpeta. No
    /// toca los archivos. Devuelve cuántos quitó.
    pub fn remove_local(&mut self, id: &str, whole_folder: bool) -> usize {
        let Some(target) = self.items.iter().find(|item| item.id == id) else {
            return 0;
        };
        let folder = target.series_key().to_owned();
        let before = self.items.len();
        self.items.retain(|item| {
            if whole_folder {
                item.series_key() != folder
            } else {
                item.id != id
            }
        });
        before - self.items.len()
    }

    /// Quita un bookmark local. Devuelve `true` si existía.
    pub fn remove_bookmark(&mut self, server: &str, manga_id: i64) -> bool {
        let before = self.remote_bookmarks.len();
        self.remote_bookmarks
            .retain(|bookmark| !(bookmark.server == server && bookmark.manga_id == manga_id));
        before != self.remote_bookmarks.len()
    }

    pub fn read_chapters(&self, server: &str, manga_id: i64) -> Option<&BTreeSet<i64>> {
        self.remote_read
            .iter()
            .find(|read| read.server == server && read.manga_id == manga_id)
            .map(|read| &read.chapters)
    }

    /// Marca capítulos como leídos o no leídos. «No leído» también borra el
    /// progreso terminado de esos capítulos, que si no los daría por leídos.
    pub fn set_read(&mut self, server: &str, manga_id: i64, ids: &[i64], read: bool) -> bool {
        let index = self
            .remote_read
            .iter()
            .position(|entry| entry.server == server && entry.manga_id == manga_id);
        let mut changed = false;
        if read {
            let index = index.unwrap_or_else(|| {
                self.remote_read.push(RemoteRead {
                    server: server.to_owned(),
                    manga_id,
                    chapters: BTreeSet::new(),
                });
                self.remote_read.len() - 1
            });
            for id in ids {
                changed |= self.remote_read[index].chapters.insert(*id);
            }
        } else {
            if let Some(index) = index {
                for id in ids {
                    changed |= self.remote_read[index].chapters.remove(id);
                }
            }
            let before = self.remote_progress.len();
            self.remote_progress.retain(|progress| {
                !(progress.server == server
                    && ids.contains(&progress.chapter_id)
                    && progress.last_page.saturating_add(1) >= progress.total_pages.max(1))
            });
            changed |= before != self.remote_progress.len();
        }
        changed
    }

    /// Suma capítulos a los ya vistos de una serie seguida.
    pub fn mark_seen(&mut self, server: &str, manga_id: i64, keys: &BTreeSet<String>) -> bool {
        let Some(bookmark) = self
            .remote_bookmarks
            .iter_mut()
            .find(|item| item.server == server && item.manga_id == manga_id)
        else {
            return false;
        };
        match &mut bookmark.seen {
            Some(seen) if keys.is_subset(seen) => false,
            seen => {
                seen.get_or_insert_default().extend(keys.iter().cloned());
                true
            }
        }
    }

    /// Anota lo que la fuente lista hoy. La primera vez fija el punto de partida.
    pub fn set_checked(&mut self, server: &str, manga_id: i64, keys: &BTreeSet<String>) -> bool {
        let Some(bookmark) = self
            .remote_bookmarks
            .iter_mut()
            .find(|item| item.server == server && item.manga_id == manga_id)
        else {
            return false;
        };
        bookmark.latest = Some(keys.clone());
        bookmark.checked_at = Some(Utc::now());
        self.set_baseline(server, manga_id, keys);
        true
    }

    /// Como `mark_seen`, pero solo para una serie que nunca se consultó.
    pub fn set_baseline(&mut self, server: &str, manga_id: i64, keys: &BTreeSet<String>) -> bool {
        let new = self
            .remote_bookmarks
            .iter()
            .any(|item| item.server == server && item.manga_id == manga_id && item.seen.is_none());
        new && self.mark_seen(server, manga_id, keys)
    }

    /// Inserta o actualiza el progreso de un capítulo remoto.
    ///
    /// Devuelve `true` solo si cambió algún valor (para evitar guardados
    /// innecesarios y actualizaciones de `updated_at`).
    #[allow(clippy::too_many_arguments)]
    pub fn set_remote_progress(
        &mut self,
        server: &str,
        chapter_id: i64,
        manga_id: i64,
        title: &str,
        page: u32,
        total_pages: u32,
    ) -> bool {
        let marked = total_pages > 0
            && page.saturating_add(1) >= total_pages
            && self.set_read(server, manga_id, &[chapter_id], true);
        let total = total_pages.max(1);
        let page = page.min(total - 1);

        if let Some(existing) = self
            .remote_progress
            .iter_mut()
            .find(|progress| progress.server == server && progress.chapter_id == chapter_id)
        {
            let changed = existing.last_page != page
                || existing.total_pages != total
                || existing.manga_id != manga_id
                || existing.title != title;
            if changed {
                existing.manga_id = manga_id;
                existing.title = title.to_owned();
                existing.last_page = page;
                existing.total_pages = total;
                existing.updated_at = Utc::now();
            }
            return changed || marked;
        }

        self.remote_progress.push(RemoteProgress {
            server: server.to_owned(),
            chapter_id,
            manga_id,
            title: title.to_owned(),
            last_page: page,
            total_pages: total,
            updated_at: Utc::now(),
            permille: 0,
        });
        true
    }

    /// Altura dentro de la página de un capítulo remoto ya registrado.
    pub fn set_remote_permille(&mut self, server: &str, chapter_id: i64, permille: u16) -> bool {
        let permille = permille.min(1000);
        let Some(progress) = self
            .remote_progress
            .iter_mut()
            .find(|progress| progress.server == server && progress.chapter_id == chapter_id)
        else {
            return false;
        };
        let changed = progress.permille != permille;
        if changed {
            progress.permille = permille;
            progress.updated_at = Utc::now();
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn library_item_json_uses_expected_fields() {
        let item = LibraryItem {
            id: "abc123".into(),
            title: "Solo Leveling".into(),
            path: "C:/Libros/Solo Leveling.cbz".into(),
            item_type: ItemType::Manhwa,
            last_chapter: None,
            last_page: 3,
            total_pages: 10,
            updated_at: DateTime::from_timestamp(1_700_000_000, 0).unwrap(),
            opened_at: None,
            author: None,
            chapter_permille: 0,
            stamp: None,
        };

        let value = serde_json::to_value(&item).unwrap();
        let object = value.as_object().unwrap();

        let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            [
                "id",
                "last_chapter",
                "last_page",
                "path",
                "title",
                "total_pages",
                "type",
                "updated_at"
            ]
        );
        assert_eq!(object["type"], "manhwa");
        assert!(object["last_chapter"].is_null());

        let roundtrip: LibraryItem = serde_json::from_value(value).unwrap();
        assert_eq!(roundtrip, item);
    }

    #[test]
    fn item_type_serializes_lowercase() {
        assert_eq!(
            serde_json::to_string(&ItemType::Manhwa).unwrap(),
            "\"manhwa\""
        );
        assert_eq!(
            serde_json::to_string(&ItemType::Manga).unwrap(),
            "\"manga\""
        );
        assert_eq!(serde_json::to_string(&ItemType::Book).unwrap(), "\"book\"");
    }

    #[test]
    fn set_progress_clamps_and_updates_timestamp() {
        let mut item = LibraryItem {
            id: "id".into(),
            title: "Título".into(),
            path: "/tmp/x".into(),
            item_type: ItemType::Manga,
            last_chapter: None,
            last_page: 9,
            total_pages: 10,
            updated_at: DateTime::from_timestamp(0, 0).unwrap(),
            opened_at: None,
            author: None,
            chapter_permille: 0,
            stamp: None,
        };

        assert!(item.set_progress(50, 8));
        assert_eq!(item.last_page, 7);
        assert_eq!(item.total_pages, 8);
        assert!(item.updated_at > DateTime::from_timestamp(0, 0).unwrap());

        let timestamp = item.updated_at;
        assert!(!item.set_progress(7, 8));
        assert_eq!(item.updated_at, timestamp);
    }

    #[test]
    fn touch_history_marks_local_item_without_changing_json_shape_when_unopened() {
        let mut item = LibraryItem {
            id: "id".into(),
            title: "Título".into(),
            path: "/tmp/x".into(),
            item_type: ItemType::Manga,
            last_chapter: None,
            last_page: 0,
            total_pages: 5,
            updated_at: DateTime::from_timestamp(0, 0).unwrap(),
            opened_at: None,
            author: None,
            chapter_permille: 0,
            stamp: None,
        };
        let json = serde_json::to_value(&item).unwrap();
        assert!(json.get("opened_at").is_none());
        assert!(item.touch_history());
        assert!(item.opened_at.is_some());
        let json = serde_json::to_value(&item).unwrap();
        assert!(json.get("opened_at").is_some());
    }

    #[test]
    fn remote_progress_is_stored_clamped_and_updated() {
        let mut library = LibraryData::default();
        assert!(library.set_remote_progress(
            "http://127.0.0.1:4567",
            10,
            20,
            "Serie — Capítulo 1",
            50,
            8
        ));

        let stored = library
            .remote_progress("http://127.0.0.1:4567", 10)
            .unwrap();
        assert_eq!(stored.last_page, 7);
        assert_eq!(stored.total_pages, 8);
        assert_eq!(stored.manga_id, 20);

        let timestamp = stored.updated_at;
        assert!(!library.set_remote_progress(
            "http://127.0.0.1:4567",
            10,
            20,
            "Serie — Capítulo 1",
            7,
            8
        ));
        assert_eq!(
            library
                .remote_progress("http://127.0.0.1:4567", 10)
                .unwrap()
                .updated_at,
            timestamp
        );

        assert!(library.remote_progress("http://otro:4567", 10).is_none());

        let json = serde_json::to_value(&library).unwrap();
        assert_eq!(json["remote_progress"][0]["chapter_id"], 10);
        assert_eq!(json["remote_progress"][0]["last_page"], 7);
    }

    #[test]
    fn legacy_library_without_remote_progress_loads() {
        let legacy = r#"{"items":[]}"#;
        let library: LibraryData = serde_json::from_str(legacy).unwrap();
        assert!(library.items.is_empty());
        assert!(library.remote_progress.is_empty());
        assert!(library.remote_bookmarks.is_empty());
        assert!(library.remote_read.is_empty());
    }

    #[test]
    fn finishing_marks_read_and_unread_forgets_it() {
        let mut library = LibraryData::default();
        library.set_remote_progress("s", 10, 7, "Serie — 1", 9, 10);
        // Releerlo desde el principio no lo vuelve «no leído».
        library.set_remote_progress("s", 10, 7, "Serie — 1", 0, 10);
        assert!(library.read_chapters("s", 7).unwrap().contains(&10));
        library.set_remote_progress("s", 10, 7, "Serie — 1", 9, 10);
        assert!(library.set_read("s", 7, &[10], false));
        assert!(library.read_chapters("s", 7).unwrap().is_empty());
        assert!(library.remote_progress.is_empty());
    }

    #[test]
    fn bookmarks_and_latest_progress_are_tracked() {
        let mut library = LibraryData::default();
        assert!(!library.is_bookmarked("http://127.0.0.1:4567", 7));

        assert!(library.set_bookmark(RemoteBookmark {
            server: "http://127.0.0.1:4567".into(),
            manga_id: 7,
            source_id: Some(42),
            title: "Serie".into(),
            thumbnail_url: Some("/api/v1/manga/7/thumbnail".into()),
            author: Some("Autor".into()),
            description: None,
            genre: vec!["Action".into()],
            status: "ONGOING".into(),
            updated_at: DateTime::from_timestamp(0, 0).unwrap(),
            seen: None,
            latest: None,
            checked_at: None,
        }));
        assert!(library.is_bookmarked("http://127.0.0.1:4567", 7));
        assert!(!library.set_bookmark(RemoteBookmark {
            server: "http://127.0.0.1:4567".into(),
            manga_id: 7,
            source_id: Some(42),
            title: "Serie".into(),
            thumbnail_url: Some("/api/v1/manga/7/thumbnail".into()),
            author: Some("Autor".into()),
            description: None,
            genre: vec!["Action".into()],
            status: "ONGOING".into(),
            updated_at: DateTime::from_timestamp(0, 0).unwrap(),
            seen: None,
            latest: None,
            checked_at: None,
        }));
        assert!(library.remove_bookmark("http://127.0.0.1:4567", 7));
        assert!(!library.remove_bookmark("http://127.0.0.1:4567", 7));

        library.set_remote_progress("http://127.0.0.1:4567", 10, 7, "Serie — Capítulo 1", 0, 10);
        library.set_remote_progress("http://127.0.0.1:4567", 11, 7, "Serie — Capítulo 2", 3, 8);
        assert_eq!(
            library
                .latest_progress_for_manga("http://127.0.0.1:4567", 7)
                .unwrap()
                .chapter_id,
            11
        );
    }

    #[test]
    fn local_history_has_one_row_per_folder() {
        let item = |id: &str, path: &str, opened: i64| LibraryItem {
            id: id.into(),
            title: id.into(),
            path: path.into(),
            item_type: ItemType::Manga,
            last_chapter: None,
            last_page: 0,
            total_pages: 1,
            updated_at: Utc::now(),
            opened_at: DateTime::from_timestamp(opened, 0),
            author: None,
            chapter_permille: 0,
            stamp: None,
        };
        let mut library = LibraryData {
            library_roots: Vec::new(),
            items: vec![
                item("a1", "/m/a/1", 10),
                item("a2", "/m/a/2", 20),
                item("b1", "/m/b/1", 15),
            ],
            ..Default::default()
        };
        let ids: Vec<&str> = library
            .local_history()
            .iter()
            .map(|i| i.id.as_str())
            .collect();
        assert_eq!(ids, ["a2", "b1"]);

        // Quitar la fila quita toda la serie: no reaparece el capítulo anterior.
        assert!(library.remove_local_history("a2"));
        assert_eq!(library.history_count(), 1);
    }

    #[test]
    fn history_groups_remote_by_series_and_removes_or_clears() {
        let server = "http://127.0.0.1:4567";
        let mut library = LibraryData::default();
        library.set_remote_progress(server, 10, 7, "Serie — Capítulo 1", 2, 10);
        library.set_remote_progress(server, 11, 7, "Serie — Capítulo 2", 3, 8);
        library.set_remote_progress(server, 20, 8, "Otra — Capítulo 1", 0, 5);

        // Dos capítulos de la misma serie se muestran como una sola fila.
        let history = library.remote_history();
        assert_eq!(history.len(), 2);
        let serie = history
            .iter()
            .find(|progress| progress.manga_id == 7)
            .unwrap();
        assert_eq!(serie.chapter_id, 11);
        assert_eq!(serie.last_page, 3);

        // Reabrir un capítulo actualiza su marca de tiempo y lo prioriza.
        let touched = library.touch_remote_progress(server, 10);
        assert!(touched);
        let history = library.remote_history();
        assert_eq!(history[0].chapter_id, 10);
        assert!(!library.touch_remote_progress(server, 999));

        let item = LibraryItem {
            id: "local".into(),
            title: "Local".into(),
            path: "/tmp/local".into(),
            item_type: ItemType::Manhwa,
            last_chapter: None,
            last_page: 1,
            total_pages: 5,
            updated_at: DateTime::from_timestamp(0, 0).unwrap(),
            opened_at: Some(Utc::now()),
            author: None,
            chapter_permille: 0,
            stamp: None,
        };
        library.items.push(item);
        assert_eq!(library.history_count(), 3);

        assert_eq!(library.remove_remote_history(server, 7), 2);
        assert!(library.remote_progress(server, 10).is_none());
        assert!(library.remote_progress(server, 11).is_none());
        assert!(library.remote_progress(server, 20).is_some());
        assert_eq!(library.history_count(), 2);

        assert!(library.remove_local_history("local"));
        assert!(!library.remove_local_history("local"));
        assert_eq!(
            library.items[0].last_page, 1,
            "borrar historial no borra progreso local"
        );
        assert_eq!(library.history_count(), 1);

        library.items[0].opened_at = Some(Utc::now());
        assert!(library.clear_history());
        assert!(!library.clear_history());
        assert!(library.remote_progress.is_empty());
        assert!(library.items[0].opened_at.is_none());
        assert_eq!(library.history_count(), 0);
    }

    #[test]
    fn marks_stay_sorted_and_are_not_repeated() {
        let mut library = LibraryData::default();
        assert!(library.add_mark("a", 4, 0));
        assert!(library.add_mark("a", 1, 500));
        assert!(!library.add_mark("a", 1, 510));
        let pages: Vec<u32> = library.marks["a"].iter().map(|mark| mark.page).collect();
        assert_eq!(pages, [1, 4]);
    }
}
