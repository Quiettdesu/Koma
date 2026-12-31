//! Busca capítulos nuevos de las series seguidas, sin bloquear la interfaz.

use std::collections::{BTreeSet, HashMap};
use std::sync::mpsc::{self, Receiver, Sender};

use chrono::{TimeDelta, Utc};
use eframe::egui::Context;

use super::chapters::chapter_keys;
use crate::core::models::LibraryData;
use crate::core::workers::BgPool;
use crate::repos::suwayomi::SuwayomiClient;

struct Checked {
    server: String,
    manga_id: i64,
    title: String,
    result: Result<BTreeSet<String>, String>,
}

pub struct UpdateChecker {
    pool: BgPool,
    tx: Sender<Checked>,
    rx: Receiver<Checked>,
    pending: usize,
    failed: Vec<String>,
}

impl UpdateChecker {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            pool: BgPool::new(2, "updates"),
            tx,
            rx,
            pending: 0,
            failed: Vec::new(),
        }
    }

    pub fn is_checking(&self) -> bool {
        self.pending > 0
    }

    /// Consulta las series seguidas de `server` que no se revisaron hace
    /// `max_age` (todas si es `None`). Devuelve cuántas pidió.
    pub fn start(
        &mut self,
        ctx: &Context,
        server: &str,
        library: &LibraryData,
        max_age: Option<TimeDelta>,
    ) -> usize {
        if self.is_checking() {
            return 0;
        }
        self.failed.clear();
        for bookmark in &library.remote_bookmarks {
            let recent = max_age
                .is_some_and(|age| bookmark.checked_at.is_some_and(|at| Utc::now() - at < age));
            if bookmark.server != server || recent {
                continue;
            }
            let (server, manga_id) = (bookmark.server.clone(), bookmark.manga_id);
            let title = bookmark.title.clone();
            let tx = self.tx.clone();
            let ctx = ctx.clone();
            self.pending += 1;
            self.pool.spawn(move || {
                let result = SuwayomiClient::for_api(&server)
                    .and_then(|client| client.fetch_manga_and_chapters(manga_id))
                    .map(|detail| chapter_keys(&detail.chapters))
                    .map_err(|error| error.to_string());
                let _ = tx.send(Checked {
                    server,
                    manga_id,
                    title,
                    result,
                });
                ctx.request_repaint();
            });
        }
        self.pending
    }

    /// Recibe resultados. La primera consulta de una serie solo fija su punto de
    /// partida. Devuelve si cambió la biblioteca y, al terminar, las que fallaron.
    pub fn poll(&mut self, library: &mut LibraryData) -> (bool, Vec<String>) {
        let mut changed = false;
        let mut failed = Vec::new();
        while let Ok(checked) = self.rx.try_recv() {
            self.pending = self.pending.saturating_sub(1);
            match checked.result {
                Ok(keys) => {
                    changed |= library.set_checked(&checked.server, checked.manga_id, &keys);
                }
                Err(error) => self.failed.push(format!("{}: {error}", checked.title)),
            }
            if self.pending == 0 {
                failed = std::mem::take(&mut self.failed);
            }
        }
        (changed, failed)
    }

    /// Capítulos nuevos de cada serie seguida.
    pub fn new_counts(library: &LibraryData) -> HashMap<(String, i64), usize> {
        library
            .remote_bookmarks
            .iter()
            .filter_map(|bookmark| {
                let key = (bookmark.server.clone(), bookmark.manga_id);
                let latest = bookmark.latest.as_ref()?;
                let count = latest.difference(bookmark.seen.as_ref()?).count();
                (count > 0).then_some((key, count))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::models::RemoteBookmark;

    #[test]
    fn counts_only_chapters_after_the_baseline() {
        let mut library = LibraryData::default();
        library.set_bookmark(RemoteBookmark {
            server: "s".into(),
            manga_id: 1,
            source_id: None,
            title: "Serie".into(),
            thumbnail_url: None,
            author: None,
            description: None,
            genre: Vec::new(),
            status: String::new(),
            updated_at: chrono::Utc::now(),
            seen: None,
            latest: None,
            checked_at: None,
        });
        let keys = |list: &[&str]| {
            list.iter()
                .map(|k| (*k).to_owned())
                .collect::<BTreeSet<_>>()
        };
        let mut checker = UpdateChecker::new();
        let send = |checker: &mut UpdateChecker, result| {
            checker
                .tx
                .send(Checked {
                    server: "s".into(),
                    manga_id: 1,
                    title: "Serie".into(),
                    result,
                })
                .unwrap();
            checker.pending = 1;
        };

        send(&mut checker, Ok(keys(&["n:1"])));
        assert!(checker.poll(&mut library).0);
        assert!(UpdateChecker::new_counts(&library).is_empty());

        send(&mut checker, Ok(keys(&["n:1", "n:2", "n:3"])));
        checker.poll(&mut library);
        assert_eq!(UpdateChecker::new_counts(&library)[&("s".to_owned(), 1)], 2);

        // Un fallo no borra lo que ya se sabía.
        send(&mut checker, Err("caído".into()));
        assert_eq!(checker.poll(&mut library).1, ["Serie: caído"]);
        assert_eq!(UpdateChecker::new_counts(&library).len(), 1);

        // Abrir el detalle marca todo como visto.
        assert!(library.mark_seen("s", 1, &keys(&["n:2", "n:3"])));
        assert!(UpdateChecker::new_counts(&library).is_empty());
    }
}
