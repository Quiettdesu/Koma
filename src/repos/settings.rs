//! Pestaña «Fuentes» de Ajustes: configuración de
//! Suwayomi, inicio/detención del proceso administrado, tiendas de extensiones
//! del servidor, catálogos de libros OPDS y URLs Koma heredadas de v0.1.

use eframe::egui::{self, Align, Context, Layout, RichText, Stroke, Ui};

use crate::core::settings::Language;
use crate::repos::opds::QUICK_CATALOGS;
use crate::repos::store::ReposStore;
use crate::repos::suwayomi::{ConnectionStatus, SuwayomiConfig, SuwayomiController};
use crate::ui::Palette;
use crate::ui::text::bold_font;
use crate::ui::toast::Toasts;
use crate::ui::widgets::{
    chip, compact_button, primary_button, secondary_button, section, section_title, status_dot,
    text_input,
};

/// Estado efímero de los borradores de configuración de repositorios.
pub struct RepoSettings {
    url_draft: String,
    enabled_draft: bool,
    auto_start_draft: bool,
    executable_draft: String,
    repo_url_draft: String,
    catalog_name_draft: String,
    catalog_url_draft: String,
    legacy_url_draft: String,
    /// Abrir «Avanzado» al llegar desde un enlace al servidor.
    pub reveal_server: bool,
}

impl RepoSettings {
    pub fn new(config: &SuwayomiConfig) -> Self {
        Self {
            url_draft: config.url.clone(),
            enabled_draft: config.enabled,
            auto_start_draft: config.auto_start,
            executable_draft: config.executable.clone(),
            repo_url_draft: String::new(),
            catalog_name_draft: String::new(),
            catalog_url_draft: String::new(),
            legacy_url_draft: String::new(),
            reveal_server: false,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ui: &mut Ui,
        ctx: &Context,
        store: &mut ReposStore,
        suwayomi: &mut SuwayomiController,
        show_adult: &mut bool,
        pending: &mut Option<String>,
        palette: &Palette,
        lang: Language,
        toasts: &mut Toasts,
    ) {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(lang.pick("Fuentes", "Sources"))
                    .font(bold_font(17.0))
                    .color(palette.text),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let (label, color) = status_badge(&suwayomi.status, lang, palette);
                status_dot(ui, color, label, palette);
            });
        });
        ui.add_space(4.0);
        ui.add(
            egui::Label::new(
                RichText::new(lang.pick(
                    "De dónde salen las series y los libros. Las extensiones se instalan en la pestaña Extensiones.",
                    "Where series and books come from. Extensions are installed in the Extensions tab.",
                ))
                .size(12.0)
                .color(palette.muted),
            )
            .wrap(),
        );

        let mut persist = false;
        let mut probe = false;
        let mut start_server = false;
        let mut stop_server = false;
        let mut refresh_catalog = false;
        let mut add_store = false;
        let mut add_legacy = false;
        let mut remove_legacy: Option<usize> = None;
        let mut remove_store: Option<String> = None;

        let saved_config = store.suwayomi_config();
        let dirty = self.enabled_draft != saved_config.enabled
            || self.url_draft.trim() != saved_config.url
            || self.auto_start_draft != saved_config.auto_start
            || self.executable_draft.trim() != saved_config.executable;

        // --- Tiendas del servidor -------------------------------------------
        section(ui, palette, |ui| {
            ui.horizontal(|ui| {
                section_title(
                    ui,
                    lang.pick("Repositorios del servidor", "Server repositories"),
                    palette,
                );
                if suwayomi.catalog_loading || suwayomi.store_busy {
                    ui.spinner();
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add_enabled(
                            suwayomi.status.is_connected()
                                && !suwayomi.catalog_loading
                                && !suwayomi.store_busy,
                            secondary_button(
                                lang.pick("Actualizar catálogo", "Refresh catalog"),
                                palette,
                            ),
                        )
                        .clicked()
                    {
                        refresh_catalog = true;
                    }
                });
            });

            if let Some(url) = pending.clone() {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(format!("{}: {url}", lang.pick("Pendiente", "Pending")))
                            .color(palette.warn),
                    );
                    if ui
                        .add(compact_button(lang.pick("Quitar", "Remove"), palette))
                        .clicked()
                    {
                        *pending = None;
                    }
                });
            }

            if !suwayomi.status.is_connected() {
                ui.label(
                    RichText::new(lang.pick(
                        "Opcional, para leer series en línea. La primera vez Koma descarga lo que falte, hasta 240 MB. Para pegar un repositorio, iniciá Suwayomi.",
                        "Optional, for reading series online. The first time, Koma downloads what is missing, up to 240 MB. Start Suwayomi to paste a repository.",
                    ))
                    .color(palette.muted),
                );
                let starting = matches!(suwayomi.status, ConnectionStatus::Starting);
                if starting {
                    ui.spinner();
                } else if suwayomi.can_start_locally()
                    && ui
                        .add(secondary_button(
                            lang.pick("Iniciar Suwayomi", "Start Suwayomi"),
                            palette,
                        ))
                        .clicked()
                {
                    start_server = true;
                }
                return;
            }

            ui.horizontal(|ui| {
                let button_width = 104.0;
                let input_width = (ui.available_width() - button_width - 8.0).max(160.0);
                let input = ui.add_enabled(
                    !suwayomi.store_busy,
                    text_input(&mut self.repo_url_draft, "https://…/index.pb")
                        .desired_width(input_width),
                );
                let enter =
                    input.lost_focus() && ui.input(|state| state.key_pressed(egui::Key::Enter));
                if ui
                    .add_enabled(
                        !suwayomi.store_busy,
                        secondary_button(lang.pick("Agregar", "Add"), palette),
                    )
                    .clicked()
                    || enter
                {
                    add_store = true;
                }
            });
            ui.label(
                RichText::new(lang.pick(
                    "La URL se envía a Suwayomi; Koma no descarga índices Mihon.",
                    "The URL is sent to Suwayomi; Koma does not download Mihon indexes.",
                ))
                .size(11.5)
                .color(palette.muted),
            );

            if let Some(error) = &suwayomi.catalog_error {
                ui.label(RichText::new(error).size(11.5).color(palette.error));
            }

            ui.add_space(2.0);
            if suwayomi.stores.is_empty() {
                ui.label(
                    RichText::new(lang.pick(
                        "No hay repositorios configurados. Pegá la dirección de uno para ver extensiones.",
                        "No repositories configured. Paste the address of one to see extensions.",
                    ))
                    .color(palette.muted),
                );
            } else {
                for store in &suwayomi.stores {
                    let row_width = ui.available_width();
                    let row_left = ui.cursor().min.x;
                    let row_top = ui.cursor().min.y;
                    ui.allocate_ui_with_layout(
                        egui::vec2(row_width, 40.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 10.0;
                            let name = if store.name.trim().is_empty() {
                                store.index_url.as_str()
                            } else {
                                store.name.as_str()
                            };
                            ui.allocate_ui_with_layout(
                                egui::vec2(180.0, 22.0),
                                Layout::top_down(Align::LEFT),
                                |ui| {
                                    ui.set_width(180.0);
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(name)
                                                .font(bold_font(12.5))
                                                .color(palette.text),
                                        )
                                        .truncate(),
                                    )
                                    .on_hover_text(name);
                                },
                            );
                            if !store.badge_label.trim().is_empty() {
                                chip(ui, &store.badge_label, palette);
                            }
                            let remove_width = 84.0;
                            let url_width = (ui.available_width() - remove_width - 10.0).max(40.0);
                            ui.allocate_ui_with_layout(
                                egui::vec2(url_width, 22.0),
                                Layout::top_down(Align::LEFT),
                                |ui| {
                                    ui.set_width(url_width);
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(&store.index_url)
                                                .size(11.5)
                                                .monospace()
                                                .color(palette.muted),
                                        )
                                        .truncate(),
                                    )
                                    .on_hover_text(&store.index_url);
                                },
                            );
                            if ui
                                .add_enabled(
                                    !suwayomi.store_busy,
                                    compact_button(lang.pick("Quitar", "Remove"), palette)
                                        .min_size(egui::vec2(remove_width, 28.0)),
                                )
                                .clicked()
                            {
                                remove_store = Some(store.index_url.clone());
                            }
                        },
                    );
                    let line_y = row_top + 39.5;
                    ui.painter().line_segment(
                        [
                            egui::pos2(row_left, line_y),
                            egui::pos2(row_left + row_width, line_y),
                        ],
                        Stroke::new(1.0, palette.border.gamma_multiply(0.6)),
                    );
                }
            }
        });

        // --- Catálogos de libros (OPDS) ------------------------------------
        let mut add_catalog: Option<(String, String)> = None;
        let mut remove_catalog: Option<usize> = None;
        section(ui, palette, |ui| {
            ui.label(
                RichText::new(lang.pick("Catálogos de libros (OPDS)", "Book catalogs (OPDS)"))
                    .font(bold_font(14.0))
                    .color(palette.text),
            );
            ui.label(
                RichText::new(lang.pick(
                    "Aparecen en Explorar, en la sección Libros. No necesitan Suwayomi.",
                    "They show up in Explore, under Books. They don't need Suwayomi.",
                ))
                .size(11.5)
                .color(palette.muted),
            );
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let name_width = 180.0;
                let url_width = (ui.available_width() - name_width - 104.0 - 16.0).max(150.0);
                let url = ui.add(
                    text_input(
                        &mut self.catalog_url_draft,
                        lang.pick("Dirección del catálogo", "Catalog address"),
                    )
                    .desired_width(url_width),
                );
                let name = ui.add(
                    text_input(
                        &mut self.catalog_name_draft,
                        lang.pick("Nombre (opcional)", "Name (optional)"),
                    )
                    .desired_width(name_width),
                );
                let enter = (url.lost_focus() || name.lost_focus())
                    && ui.input(|state| state.key_pressed(egui::Key::Enter));
                if ui
                    .add(secondary_button(lang.pick("Agregar", "Add"), palette))
                    .clicked()
                    || enter
                {
                    add_catalog = Some((
                        self.catalog_name_draft.clone(),
                        self.catalog_url_draft.clone(),
                    ));
                }
            });
            // Los sugeridos desaparecen a medida que se agregan.
            let missing: Vec<_> = QUICK_CATALOGS
                .iter()
                .filter(|(_, url)| !store.catalogs().iter().any(|saved| saved.url == *url))
                .collect();
            if !missing.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(lang.pick("Catálogos gratis:", "Free catalogs:"))
                            .size(11.5)
                            .color(palette.muted),
                    );
                    for (name, url) in missing {
                        let label = format!("{} {name}", lang.pick("Agregar", "Add"));
                        if ui.add(compact_button(&label, palette)).clicked() {
                            add_catalog = Some(((*name).to_owned(), (*url).to_owned()));
                        }
                    }
                });
            }
            for (index, catalog) in store.catalogs().iter().enumerate() {
                let row_width = ui.available_width();
                let row_left = ui.cursor().min.x;
                let row_top = ui.cursor().min.y;
                ui.allocate_ui_with_layout(
                    egui::vec2(row_width, 40.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        let remove_width = 84.0;
                        let url_width =
                            (ui.available_width() - 180.0 - remove_width - 20.0).max(40.0);
                        let name = RichText::new(&catalog.name)
                            .font(bold_font(12.5))
                            .color(palette.text);
                        let url = RichText::new(&catalog.url)
                            .size(11.5)
                            .monospace()
                            .color(palette.muted);
                        for (width, text, full) in
                            [(180.0, name, &catalog.name), (url_width, url, &catalog.url)]
                        {
                            ui.allocate_ui_with_layout(
                                egui::vec2(width, 22.0),
                                Layout::top_down(Align::LEFT),
                                |ui| {
                                    ui.set_width(width);
                                    ui.add(egui::Label::new(text).truncate())
                                        .on_hover_text(full);
                                },
                            );
                        }
                        if ui
                            .add(
                                compact_button(lang.pick("Quitar", "Remove"), palette)
                                    .min_size(egui::vec2(remove_width, 28.0)),
                            )
                            .clicked()
                        {
                            remove_catalog = Some(index);
                        }
                    },
                );
                let line_y = row_top + 39.5;
                ui.painter().line_segment(
                    [
                        egui::pos2(row_left, line_y),
                        egui::pos2(row_left + row_width, line_y),
                    ],
                    Stroke::new(1.0, palette.border.gamma_multiply(0.6)),
                );
            }
        });

        ui.checkbox(
            show_adult,
            lang.pick(
                "Incluir contenido adulto (18+) en Explorar y Extensiones",
                "Include adult content (18+) in Explore and Extensions",
            ),
        );
        ui.add_space(8.0);

        let reveal = std::mem::take(&mut self.reveal_server);
        egui::CollapsingHeader::new(
            RichText::new(lang.pick("Avanzado", "Advanced"))
                .font(bold_font(14.0))
                .color(palette.text),
        )
        .id_salt("koma_sources_advanced")
        .open(reveal.then_some(true))
        .show(ui, |ui| {
        // --- Servidor --------------------------------------------------------
        section(ui, palette, |ui| {
            section_title(
                ui,
                lang.pick("Servidor Suwayomi", "Suwayomi server"),
                palette,
            );
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                ui.checkbox(
                    &mut self.enabled_draft,
                    lang.pick("Usar servidor Suwayomi", "Use Suwayomi server"),
                );
                ui.add_enabled(
                    self.enabled_draft,
                    egui::Checkbox::new(
                        &mut self.auto_start_draft,
                        lang.pick(
                            "Iniciar y detener automáticamente",
                            "Start and stop automatically",
                        ),
                    ),
                );
                if dirty {
                    ui.label(
                        RichText::new(lang.pick("Cambios sin guardar", "Unsaved changes"))
                            .size(11.5)
                            .color(palette.warn),
                    );
                }
            });

            ui.horizontal(|ui| {
                let buttons_width = 238.0;
                let input_width = (ui.available_width() - buttons_width).max(160.0);
                ui.add(
                    text_input(&mut self.url_draft, "http://127.0.0.1:4567")
                        .desired_width(input_width),
                );
                if primary_button(ui, lang.pick("Guardar", "Save"), palette).clicked() {
                    persist = true;
                }
                if ui
                    .add(secondary_button(
                        lang.pick("Probar conexión", "Test connection"),
                        palette,
                    ))
                    .clicked()
                {
                    persist = true;
                    probe = true;
                }
            });

            if self.enabled_draft {
                ui.horizontal(|ui| {
                    let buttons_width = 196.0;
                    let input_width = (ui.available_width() - buttons_width).max(140.0);
                    ui.add(
                        text_input(
                            &mut self.executable_draft,
                            lang.pick(
                                "JAR o ejecutable (vacío = administrado)",
                                "JAR or executable (empty = managed)",
                            ),
                        )
                        .desired_width(input_width),
                    );
                    if ui
                        .add(secondary_button(lang.pick("Elegir…", "Choose…"), palette))
                        .clicked()
                        && let Some(path) = rfd::FileDialog::new()
                            .set_title(lang.pick(
                                "Elegir Suwayomi-Server.jar o ejecutable",
                                "Choose Suwayomi-Server.jar or executable",
                            ))
                            .add_filter("Suwayomi-Server", &["jar"])
                            .pick_file()
                    {
                        self.executable_draft = path.display().to_string();
                    }
                    if !self.executable_draft.trim().is_empty()
                        && ui
                            .add(secondary_button(lang.pick("Quitar", "Clear"), palette))
                            .clicked()
                    {
                        self.executable_draft.clear();
                    }
                });
                let hint = if self.executable_draft.trim().is_empty() {
                    if lang == Language::Es {
                        format!(
                            "Vacío: Koma descarga y usa Suwayomi-Server {} en su carpeta de datos.",
                            crate::repos::process::SUWAYOMI_VERSION
                        )
                    } else {
                        format!(
                            "Empty: Koma downloads and runs Suwayomi-Server {} in its data folder.",
                            crate::repos::process::SUWAYOMI_VERSION
                        )
                    }
                } else {
                    lang.pick(
                        "Se usará este JAR/ejecutable con los datos de Koma.",
                        "This JAR/executable will use Koma's data folder.",
                    )
                    .to_owned()
                };
                ui.label(RichText::new(hint).size(11.5).color(palette.muted));
            }

            match &suwayomi.status {
                ConnectionStatus::Connected { name, version } => {
                    ui.label(
                        RichText::new(if lang == Language::Es {
                            format!("Conectado a {name} {version}")
                        } else {
                            format!("Connected to {name} {version}")
                        })
                        .size(12.0)
                        .color(palette.ok),
                    );
                }
                ConnectionStatus::Starting => {
                    let detail = suwayomi
                        .startup_detail
                        .as_deref()
                        .unwrap_or(lang.pick("Preparando Suwayomi…", "Preparing Suwayomi…"));
                    ui.label(RichText::new(detail).size(12.0).color(palette.warn));
                }
                ConnectionStatus::Checking => {
                    ui.label(
                        RichText::new(lang.pick("Comprobando conexión…", "Checking connection…"))
                            .size(12.0)
                            .color(palette.muted),
                    );
                }
                ConnectionStatus::Disabled => {
                    ui.label(
                        RichText::new(lang.pick("Conexión desactivada.", "Connection disabled."))
                            .size(12.0)
                            .color(palette.muted),
                    );
                }
                ConnectionStatus::Disconnected(message) => {
                    ui.label(
                        RichText::new(format!(
                            "{}: {message}",
                            lang.pick("Desconectado", "Disconnected")
                        ))
                        .size(12.0)
                        .color(palette.warn),
                    );
                }
                ConnectionStatus::Error(message) => {
                    ui.label(
                        RichText::new(format!("Error: {message}"))
                            .size(12.0)
                            .color(palette.error),
                    );
                }
            }

            // Inicio / detención manual del proceso administrado por Koma.
            let connected = suwayomi.status.is_connected();
            let starting = matches!(suwayomi.status, ConnectionStatus::Starting);
            let managed = suwayomi.is_managed_running();
            let can_start_local = suwayomi.can_start_locally();
            ui.horizontal_wrapped(|ui| {
                if starting {
                    ui.spinner();
                    if ui
                        .add(secondary_button(lang.pick("Detener", "Stop"), palette))
                        .on_hover_text(lang.pick(
                            "Cancelar el inicio y detener Suwayomi",
                            "Cancel startup and stop Suwayomi",
                        ))
                        .clicked()
                    {
                        stop_server = true;
                    }
                    ui.label(
                        RichText::new(lang.pick(
                            "Suwayomi se está iniciando…",
                            "Suwayomi is starting…",
                        ))
                        .size(12.0)
                        .color(palette.muted),
                    );
                } else if connected {
                    if managed
                        && ui
                            .add(secondary_button(lang.pick("Detener", "Stop"), palette))
                            .on_hover_text(lang.pick(
                                "Detiene el proceso Suwayomi lanzado por Koma",
                                "Stop the Suwayomi process launched by Koma",
                            ))
                            .clicked()
                    {
                        stop_server = true;
                    }
                    if !managed {
                        ui.label(
                            RichText::new(lang.pick(
                                "Instancia externa: Koma no detiene procesos que no lanzó.",
                                "External instance: Koma does not stop processes it did not launch.",
                            ))
                            .size(11.5)
                            .color(palette.muted),
                        );
                    }
                } else if can_start_local {
                    let enabled = !dirty;
                    if ui
                        .add_enabled(
                            enabled,
                            secondary_button(lang.pick("Iniciar servidor", "Start server"), palette),
                        )
                        .on_hover_text(if enabled {
                            lang.pick(
                                "Lanza Suwayomi con la configuración guardada",
                                "Launch Suwayomi with the saved configuration",
                            )
                            .to_owned()
                        } else {
                            lang.pick(
                                "Guardá los cambios antes de iniciar el servidor",
                                "Save changes before starting the server",
                            )
                            .to_owned()
                        })
                        .clicked()
                    {
                        start_server = true;
                    }
                    ui.label(
                        RichText::new(lang.pick(
                            "Inicio manual disponible aunque el inicio automático esté desactivado.",
                            "Manual start is available even when auto-start is off.",
                        ))
                        .size(11.5)
                        .color(palette.muted),
                    );
                } else if self.enabled_draft {
                    ui.label(
                        RichText::new(lang.pick(
                            "Las URLs remotas se conectan al sondear; no las inicia ni detiene Koma.",
                            "Remote URLs are reached by probing; Koma neither starts nor stops them.",
                        ))
                        .size(11.5)
                        .color(palette.muted),
                    );
                }
            });
        });

        // --- URLs Koma locales (v0.1) --------------------------------------
        section(ui, palette, |ui| {
            egui::CollapsingHeader::new(
                RichText::new(lang.pick("URLs Koma locales (v0.1)", "Legacy Koma URLs (v0.1)"))
                    .font(bold_font(14.0))
                    .color(palette.text),
            )
            .id_salt("koma_legacy_repos")
            .default_open(false)
            .show(ui, |ui| {
                ui.add_space(6.0);
                ui.label(
                    RichText::new(lang.pick(
                        "Lista heredada de URLs JSON de Koma. No se usan para extensiones de Suwayomi.",
                        "Legacy list of Koma JSON URLs. Not used for Suwayomi extensions.",
                    ))
                    .size(11.5)
                    .color(palette.muted),
                );
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let button_width = 104.0;
                    let input_width = (ui.available_width() - button_width - 8.0).max(150.0);
                    let input = ui.add(
                        text_input(&mut self.legacy_url_draft, "https://ejemplo.org/koma/index.json")
                            .desired_width(input_width),
                    );
                    let enter =
                        input.lost_focus() && ui.input(|state| state.key_pressed(egui::Key::Enter));
                    if ui
                        .add(secondary_button(lang.pick("Agregar", "Add"), palette))
                        .clicked()
                        || enter
                    {
                        add_legacy = true;
                    }
                });
                for (index, url) in store.repos().iter().enumerate() {
                    let row_width = ui.available_width();
                    let row_left = ui.cursor().min.x;
                    let row_top = ui.cursor().min.y;
                    ui.allocate_ui_with_layout(
                        egui::vec2(row_width, 38.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 10.0;
                            let button_width = 86.0;
                            let label_width =
                                (ui.available_width() - button_width - 10.0).max(40.0);
                            ui.allocate_ui_with_layout(
                                egui::vec2(label_width, 22.0),
                                Layout::top_down(Align::LEFT),
                                |ui| {
                                    ui.set_width(label_width);
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(url)
                                                .size(11.5)
                                                .monospace()
                                                .color(palette.muted),
                                        )
                                        .truncate(),
                                    )
                                    .on_hover_text(url);
                                },
                            );
                            if ui
                                .add(
                                    compact_button(lang.pick("Eliminar", "Delete"), palette)
                                        .min_size(egui::vec2(button_width, 28.0)),
                                )
                                .clicked()
                            {
                                remove_legacy = Some(index);
                            }
                        },
                    );
                    let line_y = row_top + 37.5;
                    ui.painter().line_segment(
                        [egui::pos2(row_left, line_y), egui::pos2(row_left + row_width, line_y)],
                        Stroke::new(1.0, palette.border.gamma_multiply(0.6)),
                    );
                }
            });
        });

        });

        if persist {
            self.persist_config(ctx, store, suwayomi, lang, toasts, probe);
        }
        if start_server {
            match suwayomi.start_server(ctx) {
                Ok(()) => toasts.info(lang.pick("Iniciando Suwayomi…", "Starting Suwayomi…")),
                Err(error) => toasts.error(error),
            }
        }
        if stop_server {
            match suwayomi.stop_server(ctx) {
                Ok(()) => toasts
                    .info(lang.pick("Servidor Suwayomi detenido.", "Suwayomi server stopped.")),
                Err(error) => toasts.error(error),
            }
        }
        if refresh_catalog {
            suwayomi.refresh_catalog(ctx);
        }
        if add_store {
            match suwayomi.add_store(&self.repo_url_draft, ctx) {
                Ok(()) => self.repo_url_draft.clear(),
                Err(error) => toasts.error(error),
            }
        }
        if let Some(index_url) = remove_store
            && let Err(error) = suwayomi.remove_store(&index_url, ctx)
        {
            toasts.error(error);
        }
        if let Some((name, url)) = add_catalog {
            match store.add_catalog(&name, &url) {
                Ok(()) => {
                    // Un sugerido no borra lo que se estaba escribiendo.
                    if url == self.catalog_url_draft {
                        self.catalog_url_draft.clear();
                        self.catalog_name_draft.clear();
                    }
                }
                Err(error) => toasts.error(error),
            }
        }
        if let Some(index) = remove_catalog
            && let Err(error) = store.remove_catalog(index)
        {
            toasts.error(error);
        }
        if add_legacy {
            match store.add_url(&self.legacy_url_draft) {
                Ok(url) => {
                    self.legacy_url_draft.clear();
                    toasts.success(if lang == Language::Es {
                        format!("URL Koma local agregada: {url}")
                    } else {
                        format!("Legacy Koma URL added: {url}")
                    });
                }
                Err(error) => toasts.error(error),
            }
        }
        if let Some(index) = remove_legacy {
            match store.remove(index) {
                Ok(url) => toasts.success(if lang == Language::Es {
                    format!("URL Koma local eliminada: {url}")
                } else {
                    format!("Legacy Koma URL removed: {url}")
                }),
                Err(error) => toasts.error(error),
            }
        }
    }

    fn persist_config(
        &mut self,
        ctx: &Context,
        store: &mut ReposStore,
        suwayomi: &mut SuwayomiController,
        lang: Language,
        toasts: &mut Toasts,
        force_probe: bool,
    ) {
        let candidate = SuwayomiConfig {
            enabled: self.enabled_draft,
            url: self.url_draft.clone(),
            auto_start: self.auto_start_draft,
            executable: self.executable_draft.clone(),
        };
        match store.set_suwayomi_config(candidate) {
            Ok(normalized) => {
                self.url_draft = normalized.url.clone();
                self.enabled_draft = normalized.enabled;
                self.auto_start_draft = normalized.auto_start;
                self.executable_draft = normalized.executable.clone();
                let changed = normalized != suwayomi.config;
                if changed {
                    suwayomi.apply_config(normalized.clone());
                }
                if !normalized.enabled {
                    toasts.info(lang.pick(
                        "Configuración guardada. Conexión desactivada.",
                        "Settings saved. Connection disabled.",
                    ));
                } else if force_probe || changed {
                    if force_probe && !changed {
                        toasts.success(lang.pick("Configuración guardada.", "Settings saved."));
                    }
                    if changed && !force_probe && !normalized.auto_start {
                        toasts.info(lang.pick(
                            "Configuración guardada. Usá «Iniciar servidor» o «Probar conexión».",
                            "Settings saved. Use “Start server” or “Test connection”.",
                        ));
                    }
                    suwayomi.probe(ctx);
                } else {
                    toasts.info(lang.pick(
                        "Configuración guardada sin cambios.",
                        "Settings saved without changes.",
                    ));
                }
            }
            Err(error) => toasts.error(error),
        }
    }
}

fn status_badge(
    status: &ConnectionStatus,
    lang: Language,
    palette: &Palette,
) -> (&'static str, egui::Color32) {
    match status {
        ConnectionStatus::Disabled => (lang.pick("Desactivado", "Disabled"), palette.muted),
        ConnectionStatus::Checking => (lang.pick("Comprobando…", "Checking…"), palette.warn),
        ConnectionStatus::Starting => (lang.pick("Iniciando…", "Starting…"), palette.warn),
        ConnectionStatus::Connected { .. } => (lang.pick("Conectado", "Connected"), palette.ok),
        ConnectionStatus::Disconnected(_) => {
            (lang.pick("Desconectado", "Disconnected"), palette.warn)
        }
        ConnectionStatus::Error(_) => ("Error", palette.error),
    }
}
