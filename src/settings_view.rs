//! Pantalla de Ajustes: una pestaña por tema y solo se dibuja la abierta.

use super::*;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum SettingsTab {
    #[default]
    Style,
    Reading,
    Library,
    Sources,
    Connections,
}

impl SettingsTab {
    const ALL: [Self; 5] = [
        Self::Style,
        Self::Reading,
        Self::Library,
        Self::Sources,
        Self::Connections,
    ];

    fn label(self, lang: Language) -> &'static str {
        match self {
            Self::Style => lang.pick("Estilo", "Style"),
            Self::Reading => lang.pick("Lectura", "Reading"),
            Self::Library => lang.pick("Biblioteca", "Library"),
            Self::Sources => lang.pick("Fuentes", "Sources"),
            Self::Connections => lang.pick("Conexiones", "Connections"),
        }
    }
}

impl KomaApp {
    pub(super) fn show_settings(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let palette = self.palette;
        let lang = self.settings.language;
        ScrollArea::vertical()
            .id_salt("koma_settings_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // Una columna centrada: en pantallas anchas no queda todo a un costado.
                let width = ui.available_width().min(760.0);
                let side = ((ui.available_width() - width) / 2.0).floor();
                ui.horizontal_top(|ui| {
                    ui.add_space(side);
                    ui.vertical(|ui| {
                        ui.set_width(width);
                        page_title(ui, lang.pick("Ajustes", "Settings"), &palette);
                        ui.add_space(18.0);

                        segmented(
                            ui,
                            SettingsTab::ALL.map(|tab| (tab, tab.label(lang))),
                            &mut self.settings_tab,
                            &palette,
                        );
                        ui.add_space(12.0);

                        match self.settings_tab {
                            SettingsTab::Style => {
                                section(ui, &palette, |ui| {
                                    section_title(ui, lang.pick("Idioma", "Language"), &palette);
                                    segmented(
                                        ui,
                                        [Language::Es, Language::En]
                                            .map(|language| (language, language.native_name())),
                                        &mut self.settings.language,
                                        &palette,
                                    );
                                });

                                section(ui, &palette, |ui| {
                                    let title = lang.pick("Apariencia", "Looks");
                                    section_title(ui, title, &palette);
                                    segmented(
                                        ui,
                                        [
                                            ThemePreference::Light,
                                            ThemePreference::Dark,
                                            ThemePreference::System,
                                        ]
                                        .map(|theme| (theme, theme.label(lang))),
                                        &mut self.settings.theme,
                                        &palette,
                                    );
                                    if let Some(accent) =
                                        accent_picker(ui, self.settings.accent, &palette, lang)
                                    {
                                        self.settings.accent = accent;
                                    }
                                });

                                section(ui, &palette, |ui| {
                                    section_title(
                                        ui,
                                        lang.pick("Asistente inicial", "First-run wizard"),
                                        &palette,
                                    );
                                    ui.horizontal(|ui| {
                                        if ui
                                            .add(secondary_button(
                                                lang.pick(
                                                    "Volver a mostrar el asistente",
                                                    "Show the wizard again",
                                                ),
                                                &palette,
                                            ))
                                            .clicked()
                                        {
                                            self.settings.onboarding_done = false;
                                            self.onboarding.restart(reduced_motion());
                                        }
                                    });
                                });
                            }
                            SettingsTab::Reading => {
                                section(ui, &palette, |ui| {
                                    section_title(ui, lang.pick("Lector", "Reader"), &palette);
                                    ui.horizontal(|ui| {
                                        let saved = lang.pick("Zoom guardado", "Saved zoom");
                                        ui.label(RichText::new(saved).color(palette.muted));
                                        let percent =
                                            (self.settings.reader_page_zoom * 100.0).round();
                                        ui.label(
                                            RichText::new(format!("{percent}%"))
                                                .font(bold_font(14.0))
                                                .color(palette.text),
                                        );
                                        ui.add_space(32.0);
                                        if ui
                                            .add(secondary_button(
                                                &format!(
                                                    "{} {}%",
                                                    lang.pick("Restablecer a", "Reset to"),
                                                    (DEFAULT_READER_ZOOM * 100.0).round() as i32
                                                ),
                                                &palette,
                                            ))
                                            .clicked()
                                        {
                                            self.settings.reader_page_zoom = DEFAULT_READER_ZOOM;
                                        }
                                    });
                                    egui::Grid::new("reader_steps")
                                        .num_columns(2)
                                        .show(ui, |ui| {
                                            {
                                                let mut percent = (self.settings.reader_scroll_step
                                                    * 100.0)
                                                    .round()
                                                    as i32;
                                                ui.label(
                                                    RichText::new(
                                                        lang.pick("Paso de scroll", "Scroll step"),
                                                    )
                                                    .color(palette.muted),
                                                );
                                                let slider =
                                                    egui::Slider::new(&mut percent, 25..=100)
                                                        .step_by(5.0)
                                                        .suffix("%");
                                                if ui
                                            .add(slider)
                                            .on_hover_text(lang.pick(
                                                "Cuánto avanzan las teclas de bajar y subir.",
                                                "How far the down and up keys move.",
                                            ))
                                            .changed()
                                        {
                                            self.settings.reader_scroll_step =
                                                percent as f32 / 100.0;
                                        }
                                                ui.end_row();
                                            }
                                            {
                                                let mut percent = (self.settings.reader_wheel_step
                                                    * 100.0)
                                                    .round()
                                                    as i32;
                                                ui.label(
                                                    RichText::new(lang.pick(
                                                        "Velocidad de la rueda",
                                                        "Wheel speed",
                                                    ))
                                                    .color(palette.muted),
                                                );
                                                let slider =
                                                    egui::Slider::new(&mut percent, 5..=50)
                                                        .step_by(5.0)
                                                        .suffix("%");
                                                if ui
                                .add(slider)
                                .on_hover_text(lang.pick(
                                    "Parte de la ventana que avanza cada muesca de la rueda.",
                                    "Share of the window each wheel notch moves.",
                                ))
                                .changed()
                            {
                                self.settings.reader_wheel_step = percent as f32 / 100.0;
                            }
                                                ui.end_row();
                                            }
                                        });
                                });

                                section(ui, &palette, |ui| {
                                    section_title(
                                        ui,
                                        lang.pick("Lectura visual", "Reading looks"),
                                        &palette,
                                    );
                                    let view = &mut self.settings.reader_view;
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(
                                                lang.pick("Filtro nocturno", "Night filter"),
                                            )
                                            .color(palette.muted),
                                        );
                                        segmented(
                                            ui,
                                            PageFilter::ALL
                                                .map(|filter| (filter, filter.label(lang))),
                                            &mut view.filter,
                                            &palette,
                                        );
                                    });
                                    if view.filter != PageFilter::Off {
                                        let filter = view.filter;
                                        strength_slider(
                                            ui,
                                            &mut view.filter_strength,
                                            filter,
                                            lang,
                                            &palette,
                                        );
                                    }
                                    ui.checkbox(
                                        &mut view.solid_bars,
                                        lang.pick(
                                            "Barras del lector opacas (sin transparencia)",
                                            "Opaque reader bars (no transparency)",
                                        ),
                                    );
                                });

                                section(ui, &palette, |ui| {
                                    section_title(
                                        ui,
                                        lang.pick("Atajos de teclado", "Keyboard shortcuts"),
                                        &palette,
                                    );
                                    if ui
                                        .add(secondary_button(
                                            lang.pick(
                                                "Ver y cambiar atajos",
                                                "View and change shortcuts",
                                            ),
                                            &palette,
                                        ))
                                        .clicked()
                                    {
                                        self.help.open = true;
                                    }
                                });
                            }
                            SettingsTab::Library => {
                                section(ui, &palette, |ui| self.show_folders(ui));
                                section(ui, &palette, |ui| self.show_backup(ui));
                                section(ui, &palette, |ui| self.show_sync(ui));
                            }
                            SettingsTab::Sources => {
                                self.repo_settings.show(
                                    ui,
                                    &ctx,
                                    &mut self.repos_store,
                                    &mut self.suwayomi,
                                    &mut self.settings.show_adult,
                                    &mut self.settings.pending_repository,
                                    &palette,
                                    lang,
                                    &mut self.toasts,
                                );
                            }
                            SettingsTab::Connections => {
                                section(ui, &palette, |ui| {
                                    self.anilist.show_settings(ui, &palette, lang)
                                });
                            }
                        }
                    });
                });
            });
    }

    fn show_folders(&mut self, ui: &mut Ui) {
        let palette = self.palette;
        let lang = self.settings.language;
        section_title(ui, lang.pick("Carpetas", "Folders"), &palette);
        ui.label(
            RichText::new(lang.pick(
                "Koma suma a la biblioteca lo que encuentra adentro, sin mover los archivos.",
                "Koma adds what it finds inside to the library, without moving the files.",
            ))
            .color(palette.muted),
        );
        let choose = lang.pick("Elegir carpeta…", "Choose folder…");
        if ui.add(secondary_button(choose, &palette)).clicked() {
            self.pick_and_scan(ui.ctx());
        }
    }

    fn show_sync(&mut self, ui: &mut Ui) {
        let palette = self.palette;
        let lang = self.settings.language;
        section_title(
            ui,
            lang.pick("Sincronizar entre computadoras", "Sync between computers"),
            &palette,
        );
        ui.label(
            RichText::new(lang.pick(
                "Elegí una carpeta que se copie sola entre tus equipos (Syncthing, Dropbox…). Viajan el progreso y los marcadores de tu biblioteca local, no los archivos ni las series de Suwayomi. Cada cómic se reconoce por su nombre y el de la carpeta que lo contiene.",
                "Pick a folder that is copied between your computers (Syncthing, Dropbox…). Progress and bookmarks of your local library travel, not the files or Suwayomi series. Each comic is matched by its name and its parent folder's name.",
            ))
            .color(palette.muted),
        );
        if let Some(dir) = &self.settings.sync_dir {
            ui.label(RichText::new(dir).color(palette.text));
        }
        ui.horizontal(|ui| {
            let choose = lang.pick("Elegir carpeta…", "Choose folder…");
            if ui.add(secondary_button(choose, &palette)).clicked()
                && let Some(dir) = rfd::FileDialog::new().pick_folder()
            {
                self.settings.sync_dir = Some(dir.to_string_lossy().into_owned());
                self.sync_folder(true);
            }
            if self.settings.sync_dir.is_none() {
                return;
            }
            let now = lang.pick("Sincronizar ahora", "Sync now");
            if ui.add(secondary_button(now, &palette)).clicked() {
                self.sync_folder(true);
            }
            let stop = lang.pick("Dejar de sincronizar", "Stop syncing");
            if ui.add(quiet_button(stop, &palette)).clicked() {
                self.settings.sync_dir = None;
            }
        });
    }

    fn show_backup(&mut self, ui: &mut Ui) {
        let palette = self.palette;
        let lang = self.settings.language;
        section_title(ui, lang.pick("Copia de seguridad", "Backup"), &palette);
        ui.label(
            RichText::new(lang.pick(
                "Guarda biblioteca, series seguidas, categorías, progreso y ajustes. No incluye tus archivos ni las descargas.",
                "Saves library, followed series, categories, progress and settings. Not your files or downloads.",
            ))
            .color(palette.muted),
        );
        ui.horizontal(|ui| {
            let save = lang.pick("Guardar copia…", "Save backup…");
            if ui.add(secondary_button(save, &palette)).clicked() {
                self.save_backup();
            }
            let restore = lang.pick("Restaurar copia…", "Restore backup…");
            if ui.add(secondary_button(restore, &palette)).clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("Koma", &["json"])
                    .pick_file()
            {
                match read_backup(&path) {
                    Ok(backup) => self.pending_restore = Some(Box::new(backup)),
                    Err(error) => self.toasts.error(format!(
                        "{}: {error}",
                        lang.pick("No es una copia de Koma", "Not a Koma backup")
                    )),
                }
            }
        });
        let Some(backup) = &self.pending_restore else {
            return;
        };
        let (books, series) = (
            backup.library.items.len(),
            backup.library.remote_bookmarks.len(),
        );
        let mut restore = false;
        let mut cancel = false;
        ui.label(if lang == Language::Es {
            format!(
                "La copia tiene {books} libros y {series} series seguidas. Reemplaza tu biblioteca y ajustes actuales; antes se guarda una copia de ellos."
            )
        } else {
            format!(
                "The backup has {books} books and {series} followed series. It replaces your current library and settings; a copy of them is saved first."
            )
        });
        ui.horizontal(|ui| {
            let yes = lang.pick("Sí, restaurar", "Yes, restore");
            restore = ui.add(compact_button(yes, &palette)).clicked();
            let no = lang.pick("Cancelar", "Cancel");
            cancel = ui.add(quiet_button(no, &palette)).clicked();
        });
        if restore && let Some(backup) = self.pending_restore.take() {
            self.restore_backup(ui.ctx(), *backup);
        } else if cancel {
            self.pending_restore = None;
        }
    }
}
