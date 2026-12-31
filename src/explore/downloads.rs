//! Descargas de Suwayomi: estado compartido y la pestaña «Descargas».

use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use eframe::egui::{self, Align, Context, Layout, RichText, ScrollArea, Sense, Ui};

use crate::core::settings::Language;
use crate::core::workers::BgPool;
use crate::repos::images::RemoteImageCache;
use crate::repos::suwayomi::{
    Chapter, DownloadAction, DownloadSnapshot, DownloadState, MangaSummary, SuwayomiClient,
};
use crate::ui::Palette;
use crate::ui::text::bold_font;
use crate::ui::theme::RADIUS_CARD;
use crate::ui::widgets::{
    compact_button, cover_size, empty_state, progress_bar, quiet_button, remote_cover,
};

/// Estado de descarga de un capítulo.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ChapterDownload {
    Missing,
    Queued,
    Downloading(f32),
    Failed,
    Done,
}

struct Reply {
    server: String,
    action: Result<(), String>,
    snapshot: Result<DownloadSnapshot, String>,
    /// El `snapshot` trae solo la cola: los descargados no cambiaron.
    queue_only: bool,
}

pub struct Downloads {
    /// Un solo hilo: las órdenes llegan a Suwayomi en el orden pedido.
    pool: BgPool,
    tx: Sender<Reply>,
    rx: Receiver<Reply>,
    server: String,
    snapshot: Option<DownloadSnapshot>,
    pending: usize,
    last_reply: Instant,
    error: Option<String>,
    /// Serie cuyo borrado completo espera confirmación.
    confirm_delete: Option<i64>,
}

/// Serie con capítulos descargados.
struct DownloadedSeries<'a> {
    manga: &'a MangaSummary,
    ids: Vec<i64>,
}

fn series(snapshot: &DownloadSnapshot) -> Vec<DownloadedSeries<'_>> {
    let mut series: Vec<DownloadedSeries<'_>> = Vec::new();
    for chapter in &snapshot.chapters {
        match series.iter_mut().find(|s| s.manga.id == chapter.manga.id) {
            Some(entry) => entry.ids.push(chapter.id),
            None => series.push(DownloadedSeries {
                manga: &chapter.manga,
                ids: vec![chapter.id],
            }),
        }
    }
    series.sort_by_key(|entry| entry.manga.title.to_lowercase());
    series
}

impl Downloads {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            pool: BgPool::new(1, "downloads"),
            tx,
            rx,
            server: String::new(),
            snapshot: None,
            pending: 0,
            last_reply: Instant::now(),
            error: None,
            confirm_delete: None,
        }
    }

    /// Envía una orden (o ninguna) y vuelve a leer el estado.
    pub fn request(&mut self, ctx: &Context, action: Option<DownloadAction>) {
        self.send(ctx, action, None);
    }

    /// `watched`: capítulos en cola. Mientras sigan ahí se pide solo la cola.
    fn send(&mut self, ctx: &Context, action: Option<DownloadAction>, watched: Option<Vec<i64>>) {
        if self.server.is_empty() {
            return;
        }
        self.pending += 1;
        let server = self.server.clone();
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        self.pool.spawn(move || {
            let client = SuwayomiClient::for_api(&server).map_err(|error| error.to_string());
            let action = match (&client, &action) {
                (Ok(client), Some(action)) => client
                    .download_action(action)
                    .map_err(|error| error.to_string()),
                _ => Ok(()),
            };
            let mut queue_only = false;
            let snapshot = client.and_then(|client| {
                if let Some(watched) = watched {
                    let status = client.download_queue().map_err(|error| error.to_string())?;
                    let left = |id: &i64| !status.queue.iter().any(|item| item.chapter.id == *id);
                    if !watched.iter().any(left) {
                        queue_only = true;
                        return Ok(status);
                    }
                }
                client.downloads().map_err(|error| error.to_string())
            });
            let _ = tx.send(Reply {
                server,
                action,
                snapshot,
                queue_only,
            });
            ctx.request_repaint();
        });
    }

    /// Recibe respuestas y, mientras haya cola, la vuelve a consultar.
    /// Devuelve las órdenes que fallaron.
    pub fn tick(&mut self, ctx: &Context, server: &str) -> Vec<String> {
        if self.server != server {
            self.server = server.to_owned();
            self.snapshot = None;
            self.error = None;
            self.request(ctx, None);
        }
        let mut failed = Vec::new();
        while let Ok(reply) = self.rx.try_recv() {
            self.pending = self.pending.saturating_sub(1);
            if reply.server != self.server {
                continue;
            }
            self.last_reply = Instant::now();
            failed.extend(reply.action.err());
            match reply.snapshot {
                Ok(mut snapshot) => {
                    if reply.queue_only
                        && let Some(old) = self.snapshot.take()
                    {
                        snapshot.chapters = old.chapters;
                    }
                    self.snapshot = Some(snapshot);
                    self.error = None;
                }
                Err(error) => self.error = Some(error),
            }
        }
        if let Some(wait) = self.poll_interval() {
            if self.pending == 0 && self.last_reply.elapsed() >= wait {
                let watched = self
                    .snapshot
                    .iter()
                    .flat_map(|snapshot| &snapshot.queue)
                    .map(|item| item.chapter.id)
                    .collect();
                self.send(ctx, None, Some(watched));
            }
            ctx.request_repaint_after(wait);
        }
        failed
    }

    fn poll_interval(&self) -> Option<Duration> {
        let snapshot = self.snapshot.as_ref()?;
        snapshot
            .queue
            .iter()
            .any(|item| item.state != DownloadState::Error)
            .then(|| Duration::from_secs(if snapshot.stopped { 5 } else { 1 }))
    }

    /// Hay una orden sin responder o algo bajándose.
    pub fn active(&self) -> bool {
        self.pending > 0
            || self
                .snapshot
                .as_ref()
                .is_some_and(|snapshot| !snapshot.stopped)
                && self.poll_interval().is_some()
    }

    pub fn state(&self, chapter: &Chapter) -> ChapterDownload {
        let Some(snapshot) = &self.snapshot else {
            return if chapter.is_downloaded {
                ChapterDownload::Done
            } else {
                ChapterDownload::Missing
            };
        };
        if let Some(item) = snapshot.queue.iter().find(|i| i.chapter.id == chapter.id) {
            return match item.state {
                DownloadState::Queued => ChapterDownload::Queued,
                DownloadState::Downloading => ChapterDownload::Downloading(item.progress),
                DownloadState::Error => ChapterDownload::Failed,
                DownloadState::Finished => ChapterDownload::Done,
            };
        }
        if snapshot.chapters.iter().any(|c| c.id == chapter.id) {
            ChapterDownload::Done
        } else {
            ChapterDownload::Missing
        }
    }

    pub fn downloaded_count(&self) -> usize {
        self.snapshot.as_ref().map_or(0, |s| s.chapters.len())
    }

    /// Dibuja la pestaña. Devuelve la serie que se quiso abrir.
    pub fn show_tab(
        &mut self,
        ui: &mut Ui,
        covers: &mut RemoteImageCache,
        palette: &Palette,
        lang: Language,
    ) -> Option<MangaSummary> {
        let ctx = ui.ctx().clone();
        let mut open = None;
        let mut action = None;
        let mut confirm = self.confirm_delete;
        let mut retry = false;

        if let Some(error) = &self.error {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(error).color(palette.error));
                retry = ui
                    .add(compact_button(lang.pick("Reintentar", "Retry"), palette))
                    .clicked();
            });
        }
        let Some(snapshot) = &self.snapshot else {
            if self.error.is_none() {
                ui.spinner();
            }
            if retry {
                self.request(&ctx, None);
            }
            return None;
        };

        let series = series(snapshot);
        if snapshot.queue.is_empty() && series.is_empty() {
            empty_state(
                ui,
                palette,
                lang.pick("Todavía no descargaste nada", "Nothing downloaded yet"),
                lang.pick(
                    "Tocá «Descargar» en un capítulo y vas a poder leerlo sin internet.",
                    "Press “Download” on a chapter to read it without internet.",
                ),
                None,
            );
        }
        ScrollArea::vertical()
            .id_salt("koma_downloads")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if !snapshot.queue.is_empty() {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!(
                                "{} ({})",
                                lang.pick("En cola", "Queue"),
                                snapshot.queue.len()
                            ))
                            .font(bold_font(13.5))
                            .color(palette.text),
                        );
                        if snapshot.stopped
                            && ui
                                .add(compact_button(lang.pick("Reanudar", "Resume"), palette))
                                .clicked()
                        {
                            action = Some(DownloadAction::Resume);
                        }
                    });
                    for item in &snapshot.queue {
                        ui.horizontal(|ui| {
                            let failed = item.state == DownloadState::Error;
                            if ui
                                .add(quiet_button(lang.pick("Quitar", "Remove"), palette))
                                .clicked()
                            {
                                action = Some(DownloadAction::Dequeue(vec![item.chapter.id]));
                            }
                            if failed {
                                if ui
                                    .add(compact_button(lang.pick("Reintentar", "Retry"), palette))
                                    .clicked()
                                {
                                    action = Some(DownloadAction::Enqueue(vec![item.chapter.id]));
                                }
                                ui.label(
                                    RichText::new(lang.pick("Falló", "Failed"))
                                        .color(palette.error),
                                );
                            } else {
                                progress_bar(ui, item.progress.clamp(0.0, 1.0), 120.0, palette);
                            }
                            let title = format!("{} · {}", item.manga.title, item.chapter.name);
                            ui.add(egui::Label::new(title).truncate());
                        });
                    }
                    ui.add_space(14.0);
                }

                let cover = cover_size(56.0);
                for entry in &series {
                    // La fila entera abre la serie; los botones, dibujados
                    // encima, se quedan con su propio clic.
                    let rect = egui::Rect::from_min_size(
                        ui.cursor().min,
                        egui::vec2(ui.available_width(), cover.y),
                    );
                    let row = ui
                        .interact(
                            rect,
                            ui.make_persistent_id(("download_series", entry.manga.id)),
                            Sense::click(),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    if row.hovered() {
                        ui.painter()
                            .rect_filled(rect.expand(4.0), RADIUS_CARD, palette.card_hover);
                    }
                    if row.clicked() {
                        open = Some(entry.manga.clone());
                    }
                    ui.horizontal(|ui| {
                        remote_cover(
                            ui,
                            covers,
                            &self.server,
                            entry.manga.thumbnail_url.as_deref(),
                            cover,
                            260,
                            palette,
                            lang,
                            &entry.manga.title,
                            Sense::hover(),
                        );
                        ui.vertical(|ui| {
                            let title = RichText::new(&entry.manga.title)
                                .font(bold_font(13.5))
                                .color(palette.text);
                            ui.add(egui::Label::new(title).truncate().selectable(false));
                            let count = entry.ids.len();
                            let text = match lang {
                                Language::Es => format!("Capítulos descargados: {count}"),
                                Language::En => format!("Downloaded chapters: {count}"),
                            };
                            let text = RichText::new(text).size(11.5).color(palette.muted);
                            ui.add(egui::Label::new(text).selectable(false));
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                if confirm == Some(entry.manga.id) {
                                    let yes = lang.pick("Sí, borrar", "Yes, delete");
                                    if ui.add(compact_button(yes, palette)).clicked() {
                                        action = Some(DownloadAction::Delete(entry.ids.clone()));
                                        confirm = None;
                                    }
                                    let no = lang.pick("Cancelar", "Cancel");
                                    if ui.add(quiet_button(no, palette)).clicked() {
                                        confirm = None;
                                    }
                                } else {
                                    let label = lang.pick("Borrar descargas", "Delete downloads");
                                    if ui.add(quiet_button(label, palette)).clicked() {
                                        confirm = Some(entry.manga.id);
                                    }
                                }
                            });
                        });
                    });
                    ui.add_space(10.0);
                }
            });

        drop(series);
        self.confirm_delete = confirm;
        if action.is_some() || retry {
            self.request(&ctx, action);
        }
        open
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chapter(id: i64, is_downloaded: bool) -> Chapter {
        Chapter {
            id,
            name: String::new(),
            chapter_number: None,
            scanlator: None,
            page_count: 0,
            source_order: 0,
            is_downloaded,
            upload_date: None,
        }
    }

    #[test]
    fn queue_and_disk_decide_each_chapter_state() {
        let mut downloads = Downloads::new();
        assert_eq!(downloads.state(&chapter(1, true)), ChapterDownload::Done);

        let json = r#"{
            "stopped": false,
            "queue": [
                {"state": "DOWNLOADING", "progress": 0.5,
                 "chapter": {"id": 2}, "manga": {"title": "B"}},
                {"state": "ERROR", "chapter": {"id": 3}, "manga": {"title": "B"}}
            ]
        }"#;
        let value: serde_json::Value = serde_json::from_str(json).unwrap();
        let manga: MangaSummary = serde_json::from_str(r#"{"id": 9, "title": "B"}"#).unwrap();
        downloads.snapshot = Some(DownloadSnapshot {
            stopped: false,
            queue: serde_json::from_value(value["queue"].clone()).unwrap(),
            chapters: [4, 5]
                .into_iter()
                .map(|id| crate::repos::suwayomi::DownloadedChapter {
                    id,
                    manga: manga.clone(),
                })
                .collect(),
        });
        // La lista vieja de la serie ya no manda una vez leído el disco.
        assert_eq!(downloads.state(&chapter(1, true)), ChapterDownload::Missing);
        assert_eq!(
            downloads.state(&chapter(2, false)),
            ChapterDownload::Downloading(0.5)
        );
        assert_eq!(downloads.state(&chapter(3, false)), ChapterDownload::Failed);
        assert_eq!(downloads.state(&chapter(4, false)), ChapterDownload::Done);
        assert_eq!(downloads.poll_interval(), Some(Duration::from_secs(1)));

        let series = series(downloads.snapshot.as_ref().unwrap());
        assert_eq!(series.len(), 1);
        assert_eq!(series[0].ids, [4, 5]);
    }
}
