//! Pestaña Extensiones: actualizaciones pendientes, instaladas y catálogo
//! disponible priorizado por idioma de interfaz e idiomas preferidos.

use eframe::egui::{
    self, Align, Color32, Context, Layout, Margin, RichText, ScrollArea, Stroke, Ui,
};

use crate::core::settings::{AppSettings, Language, language_label};
use crate::repos::images::{RemoteImageCache, RemoteImageState, remote_icon_key};
use crate::repos::suwayomi::{ConnectionStatus, Extension, SuwayomiController, resolve_image_url};
use crate::ui::Palette;
use crate::ui::i18n::is_multi_language;
use crate::ui::text::bold_font;
use crate::ui::theme::{RADIUS_CARD, lerp_color};
use crate::ui::toast::Toasts;
use crate::ui::widgets::{
    compact_button, paint_cover_fill, primary_button, quiet_button, secondary_button,
    segmented_tab, segmented_track, status_dot,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtSection {
    Updates,
    Installed,
    Available,
}

const EXT_ROW_HEIGHT: f32 = 60.0;
const ICON_SIZE: f32 = 34.0;

/// Resultado de dibujar la pestaña Extensiones.
#[derive(Debug, Default)]
pub struct ExtensionsOutcome {
    /// El usuario pidió ir a Ajustes → Repositorios y servidor.
    pub go_server_settings: bool,
}

/// Listas ya filtradas y ordenadas para cada sección.
#[derive(Debug, Default)]
struct ExtLists {
    updates: Vec<usize>,
    installed: Vec<usize>,
    available: Vec<usize>,
}

/// Estado efímero de la vista de Extensiones.
pub struct ExtensionsView {
    selected_section: Option<ExtSection>,
    extension_filter: String,
    last_filter_seen: Option<(String, ExtSection)>,
}

impl Default for ExtensionsView {
    fn default() -> Self {
        Self::new()
    }
}

impl ExtensionsView {
    pub fn new() -> Self {
        Self {
            selected_section: None,
            extension_filter: String::new(),
            last_filter_seen: None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ui: &mut Ui,
        ctx: &Context,
        suwayomi: &mut SuwayomiController,
        settings: &mut AppSettings,
        icons: &mut RemoteImageCache,
        palette: &Palette,
        lang: Language,
        toasts: &mut Toasts,
    ) -> ExtensionsOutcome {
        let mut outcome = ExtensionsOutcome::default();
        let mut refresh_catalog = false;
        let mut update_all = false;
        let mut install_action: Option<(String, bool)> = None;
        let mut uninstall_action: Option<String> = None;

        ui.horizontal(|ui| {
            ui.heading(lang.pick("Extensiones", "Extensions"));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let (label, color) = status_badge(&suwayomi.status, lang, palette);
                status_dot(ui, color, label, palette);
            });
        });
        ui.add_space(10.0);

        if !suwayomi.status.is_connected() {
            egui::Frame::new()
                .fill(palette.card_bg)
                .stroke(Stroke::new(1.0, palette.border))
                .corner_radius(RADIUS_CARD)
                .inner_margin(Margin::same(16))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new(lang.pick(
                            "Conectate a Suwayomi para ver y administrar extensiones.",
                            "Connect to Suwayomi to browse and manage extensions.",
                        ))
                        .color(palette.muted),
                    );
                    ui.add_space(10.0);
                    if ui
                        .add(secondary_button(
                            lang.pick(
                                "Ir a Repositorios y servidor",
                                "Go to Repositories & server",
                            ),
                            palette,
                        ))
                        .clicked()
                    {
                        outcome.go_server_settings = true;
                    }
                });
            return outcome;
        }

        let mut add_language: Option<String> = None;
        let mut remove_language: Option<String> = None;

        // Barra compacta: búsqueda + filtro adulto + refrescar
        ui.horizontal(|ui| {
            let search_width = (ui.available_width() * 0.42).clamp(220.0, 420.0);
            let filter_changed = ui
                .add(
                    egui::TextEdit::singleline(&mut self.extension_filter)
                        .hint_text(lang.pick(
                            "Buscar extensión o idioma…",
                            "Search extension or language…",
                        ))
                        .desired_width(search_width),
                )
                .changed();
            if ui
                .checkbox(
                    &mut settings.show_adult,
                    lang.pick(
                        "Incluir contenido adulto (18+)",
                        "Include adult content (18+)",
                    ),
                )
                .changed()
            {
                icons.cancel_pending();
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add_enabled(
                        !suwayomi.catalog_loading,
                        secondary_button(
                            lang.pick("Actualizar catálogo", "Refresh catalog"),
                            palette,
                        ),
                    )
                    .clicked()
                {
                    refresh_catalog = true;
                }
                if suwayomi.catalog_loading {
                    ui.spinner();
                }
            });
            if filter_changed {
                icons.cancel_pending();
            }
        });

        if let Some(error) = &suwayomi.catalog_error {
            ui.label(RichText::new(error).size(11.5).color(palette.error));
        }

        ui.add_space(6.0);
        // Idiomas preferidos (chips editables de 24 px)
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
            ui.label(
                RichText::new(lang.pick("Idiomas preferidos:", "Preferred languages:"))
                    .size(12.0)
                    .color(palette.muted),
            );
            let ui_chip = format!("{} ({})", lang.native_name(), lang.code());
            lang_chip(
                ui,
                &ui_chip,
                false,
                false,
                lang.pick(
                    "Idioma de la interfaz (siempre primero)",
                    "Interface language (always first)",
                ),
                palette,
            );
            for code in settings.preferred_languages.clone() {
                let label = format!("{} ×", language_label(&code, lang));
                let response = lang_chip(
                    ui,
                    &label,
                    true,
                    true,
                    lang.pick("Quitar idioma preferido", "Remove preferred language"),
                    palette,
                );
                if response.clicked() {
                    remove_language = Some(code);
                }
            }
            let available_codes: Vec<&str> = [
                "es", "en", "ja", "ko", "zh", "pt", "fr", "de", "it", "ru", "ar", "id", "th", "vi",
                "tr", "pl", "multi",
            ]
            .into_iter()
            .filter(|code| {
                *code != lang.code()
                    && !settings.preferred_languages.iter().any(|item| item == code)
                    && !(*code == "multi"
                        && settings
                            .preferred_languages
                            .iter()
                            .any(|item| item == "all"))
            })
            .collect();
            egui::ComboBox::from_id_salt("koma_add_preferred_language")
                .selected_text(lang.pick("Agregar idioma", "Add language"))
                .width(140.0)
                .show_ui(ui, |ui| {
                    for code in available_codes {
                        if ui
                            .selectable_label(false, language_label(code, lang))
                            .clicked()
                        {
                            add_language = Some(code.to_owned());
                        }
                    }
                });
        });

        if let Some(code) = add_language {
            settings.add_preferred_language(&code);
        }
        if let Some(code) = remove_language {
            settings.remove_preferred_language(&code);
        }
        ui.add_space(10.0);

        let lists = build_extension_lists(suwayomi, settings, &self.extension_filter, lang);
        let counts = (
            lists.updates.len(),
            lists.installed.len(),
            lists.available.len(),
        );

        let mut section = effective_section(self.selected_section, lists.updates.len());
        if self.selected_section == Some(ExtSection::Updates) && lists.updates.is_empty() {
            // Al quedarse sin actualizaciones (por ejemplo tras «Actualizar todo»)
            // se salta directamente a Instaladas.
            self.selected_section = Some(ExtSection::Installed);
        }

        let section_items = [
            (
                ExtSection::Updates,
                format!("{} ({})", lang.pick("Actualizaciones", "Updates"), counts.0),
            ),
            (
                ExtSection::Installed,
                format!("{} ({})", lang.pick("Instaladas", "Installed"), counts.1),
            ),
            (
                ExtSection::Available,
                format!("{} ({})", lang.pick("Disponibles", "Available"), counts.2),
            ),
        ];
        let label_refs: Vec<&str> = section_items.iter().map(|(_, l)| l.as_str()).collect();
        segmented_track(ui, &label_refs, palette, |ui| {
            for (candidate, label) in &section_items {
                let candidate = *candidate;
                if segmented_tab(ui, label, section == candidate, palette).clicked() {
                    if candidate == ExtSection::Updates && counts.0 == 0 {
                        // Salto directo a Instaladas si no hay actualizaciones.
                        self.selected_section = Some(ExtSection::Installed);
                        section = ExtSection::Installed;
                    } else {
                        self.selected_section = Some(candidate);
                        section = candidate;
                    }
                    icons.cancel_pending();
                }
            }
        });
        ui.add_space(10.0);

        let current_view = (self.extension_filter.clone(), section);
        if self.last_filter_seen.as_ref() != Some(&current_view) {
            self.last_filter_seen = Some(current_view);
            icons.cancel_pending();
        }

        match section {
            ExtSection::Updates => {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(lang.pick("Actualizaciones pendientes", "Pending updates"))
                            .font(bold_font(14.0))
                            .color(palette.text),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let any_busy = !suwayomi.busy_extensions.is_empty();
                        if ui
                            .add_enabled_ui(!any_busy, |ui| {
                                primary_button(
                                    ui,
                                    lang.pick("Actualizar todo", "Update all"),
                                    palette,
                                )
                            })
                            .inner
                            .clicked()
                        {
                            update_all = true;
                        }
                    });
                });
                ui.add_space(6.0);
                self.show_rows(
                    ui,
                    suwayomi,
                    icons,
                    &lists.updates,
                    true,
                    palette,
                    lang,
                    &mut install_action,
                    &mut uninstall_action,
                );
            }
            ExtSection::Installed => {
                ui.label(
                    RichText::new(if lists.updates.is_empty() {
                        if lang == Language::Es {
                            format!(
                                "Instaladas ({}) · No hay actualizaciones pendientes.",
                                lists.installed.len()
                            )
                        } else {
                            format!(
                                "Installed ({}) · No pending updates.",
                                lists.installed.len()
                            )
                        }
                    } else if lang == Language::Es {
                        format!(
                            "Instaladas ({}) · {} actualización(es) disponible(s) en Actualizaciones.",
                            lists.installed.len(),
                            lists.updates.len()
                        )
                    } else {
                        format!(
                            "Installed ({}) · {} update(s) available in Updates.",
                            lists.installed.len(),
                            lists.updates.len()
                        )
                    })
                    .size(12.5)
                    .color(palette.muted),
                );
                ui.add_space(6.0);
                if lists.installed.is_empty() {
                    ui.label(
                        RichText::new(lang.pick(
                            "Todavía no instalaste ninguna extensión.",
                            "You haven't installed any extensions yet.",
                        ))
                        .color(palette.muted),
                    );
                } else {
                    self.show_rows(
                        ui,
                        suwayomi,
                        icons,
                        &lists.installed,
                        true,
                        palette,
                        lang,
                        &mut install_action,
                        &mut uninstall_action,
                    );
                }
            }
            ExtSection::Available => {
                ui.label(
                    RichText::new(if lang == Language::Es {
                        format!(
                            "Disponibles ({}) · por idioma preferido y nombre (Suwayomi no informa descargas)",
                            lists.available.len()
                        )
                    } else {
                        format!(
                            "Available ({}) · by preferred language and name (Suwayomi reports no download counts)",
                            lists.available.len()
                        )
                    })
                    .size(12.5)
                    .color(palette.muted),
                );
                ui.add_space(6.0);
                if lists.available.is_empty() {
                    ui.label(
                        RichText::new(lang.pick(
                            "No hay extensiones disponibles con los filtros actuales.",
                            "No available extensions match the current filters.",
                        ))
                        .color(palette.muted),
                    );
                } else {
                    self.show_rows(
                        ui,
                        suwayomi,
                        icons,
                        &lists.available,
                        false,
                        palette,
                        lang,
                        &mut install_action,
                        &mut uninstall_action,
                    );
                }
            }
        }

        if refresh_catalog {
            suwayomi.refresh_catalog(ctx);
        }
        if update_all {
            match suwayomi.update_all_extensions(ctx) {
                Ok(0) => toasts
                    .info(lang.pick("No hay actualizaciones pendientes.", "No updates pending.")),
                Ok(count) => toasts.info(if lang == Language::Es {
                    format!("Actualizando {count} extensión(es)...")
                } else {
                    format!("Updating {count} extension(s)...")
                }),
                Err(error) => toasts.error(error),
            }
        }
        if let Some((package, update)) = install_action
            && let Err(error) = suwayomi.install_extension(&package, update, ctx)
        {
            toasts.error(error);
        }
        if let Some(package) = uninstall_action
            && let Err(error) = suwayomi.uninstall_extension(&package, ctx)
        {
            toasts.error(error);
        }
        outcome
    }

    #[allow(clippy::too_many_arguments)]
    fn show_rows(
        &mut self,
        ui: &mut Ui,
        suwayomi: &SuwayomiController,
        icons: &mut RemoteImageCache,
        indices: &[usize],
        installed_section: bool,
        palette: &Palette,
        lang: Language,
        install_action: &mut Option<(String, bool)>,
        uninstall_action: &mut Option<String>,
    ) {
        ScrollArea::vertical()
            .id_salt("koma_extensions_list")
            .auto_shrink([false, false])
            .show_rows(ui, EXT_ROW_HEIGHT, indices.len(), |ui, range| {
                for row in range {
                    let Some(&index) = indices.get(row) else {
                        continue;
                    };
                    let Some(extension) = suwayomi.extensions.get(index) else {
                        continue;
                    };
                    let row_width = ui.available_width();
                    let row_left = ui.cursor().min.x;
                    let row_top = ui.cursor().min.y;

                    ui.allocate_ui_with_layout(
                        egui::vec2(row_width, EXT_ROW_HEIGHT),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 12.0;
                            let icon_key =
                                resolve_image_url(&suwayomi.config.url, &extension.icon_url).map(
                                    |url| {
                                        let key = remote_icon_key(&url, 72);
                                        icons.ensure(&key, &url, 72);
                                        (key, url)
                                    },
                                );
                            let (icon_rect, _) = ui.allocate_exact_size(
                                egui::vec2(ICON_SIZE, ICON_SIZE),
                                egui::Sense::hover(),
                            );
                            let painter = ui.painter_at(icon_rect);
                            painter.rect_filled(icon_rect, 8.0, palette.chip_bg);
                            if let Some((key, _)) = &icon_key
                                && let Some(RemoteImageState::Ready(texture)) = icons.get(key)
                            {
                                paint_cover_fill(&painter, texture, icon_rect);
                            }

                            let remaining = ui.available_width().max(140.0);
                            let actions_width = (remaining * 0.28).clamp(180.0, 232.0);
                            let info_width = (remaining - actions_width - 12.0).max(100.0);
                            ui.allocate_ui_with_layout(
                                egui::vec2(info_width, EXT_ROW_HEIGHT - 12.0),
                                Layout::top_down(Align::LEFT),
                                |ui| {
                                    ui.set_width(info_width);
                                    ui.spacing_mut().item_spacing.y = 4.0;
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(&extension.name)
                                                .font(bold_font(13.0))
                                                .color(palette.text),
                                        )
                                        .truncate(),
                                    )
                                    .on_hover_text(&extension.pkg_name);

                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 8.0;
                                        if extension.has_update && extension.is_installed {
                                            ui.label(
                                                RichText::new(lang.pick("Actualización", "Update"))
                                                    .size(11.0)
                                                    .color(palette.warn),
                                            );
                                        }
                                        if extension.is_obsolete && extension.is_installed {
                                            ui.label(
                                                RichText::new(lang.pick("Obsoleta", "Obsolete"))
                                                    .size(11.0)
                                                    .color(palette.error),
                                            );
                                        }
                                        if extension.is_adult() {
                                            ui.label(
                                                RichText::new("18+").size(11.0).color(palette.warn),
                                            );
                                        }
                                        let mut meta = Vec::new();
                                        if !extension.lang.trim().is_empty() {
                                            meta.push(if is_multi_language(&extension.lang) {
                                                lang.pick("Multi", "Multi").to_owned()
                                            } else {
                                                extension.lang.to_lowercase()
                                            });
                                        }
                                        if !extension.version_name.trim().is_empty() {
                                            meta.push(format!("v{}", extension.version_name));
                                        }
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(meta.join(" · "))
                                                    .size(11.5)
                                                    .color(palette.muted),
                                            )
                                            .truncate(),
                                        );
                                    });
                                },
                            );

                            ui.allocate_ui_with_layout(
                                egui::vec2(actions_width, EXT_ROW_HEIGHT - 12.0),
                                Layout::right_to_left(Align::Center),
                                |ui| {
                                    ui.set_width(actions_width);
                                    ui.spacing_mut().item_spacing.x = 8.0;
                                    let busy =
                                        suwayomi.busy_extensions.contains(&extension.pkg_name);
                                    if busy {
                                        ui.spinner();
                                        return;
                                    }
                                    if installed_section && extension.is_installed {
                                        if ui
                                            .add_sized(
                                                [106.0, 28.0],
                                                quiet_button(
                                                    lang.pick("Desinstalar", "Uninstall"),
                                                    palette,
                                                ),
                                            )
                                            .clicked()
                                        {
                                            *uninstall_action = Some(extension.pkg_name.clone());
                                        }
                                        if extension.has_update
                                            && ui
                                                .add_sized(
                                                    [98.0, 28.0],
                                                    compact_button(
                                                        lang.pick("Actualizar", "Update"),
                                                        palette,
                                                    ),
                                                )
                                                .clicked()
                                        {
                                            *install_action =
                                                Some((extension.pkg_name.clone(), true));
                                        }
                                    } else if !extension.is_installed
                                        && ui
                                            .add_sized(
                                                [96.0, 28.0],
                                                compact_button(
                                                    lang.pick("Instalar", "Install"),
                                                    palette,
                                                ),
                                            )
                                            .clicked()
                                    {
                                        *install_action = Some((extension.pkg_name.clone(), false));
                                    }
                                },
                            );
                        },
                    );

                    let line_y = row_top + EXT_ROW_HEIGHT + 3.5;
                    ui.painter().line_segment(
                        [
                            egui::pos2(row_left, line_y),
                            egui::pos2(row_left + row_width, line_y),
                        ],
                        Stroke::new(1.0, palette.border.gamma_multiply(0.6)),
                    );
                }
            });
    }
}

/// Sección visible según la selección del usuario y si hay actualizaciones.
/// Sin actualizaciones se muestra Instaladas; si estaban en Actualizaciones y
/// estas desaparecen, también se salta a Instaladas.
fn effective_section(selected: Option<ExtSection>, updates: usize) -> ExtSection {
    match selected {
        Some(ExtSection::Updates) if updates == 0 => ExtSection::Installed,
        Some(section) => section,
        None if updates > 0 => ExtSection::Updates,
        None => ExtSection::Installed,
    }
}

fn build_extension_lists(
    suwayomi: &SuwayomiController,
    settings: &AppSettings,
    filter: &str,
    lang: Language,
) -> ExtLists {
    let filter = filter.trim().to_lowercase();
    let matches_filter = |extension: &Extension| -> bool {
        if filter.is_empty() {
            return true;
        }
        extension.name.to_lowercase().contains(&filter)
            || extension.pkg_name.to_lowercase().contains(&filter)
            || extension.lang.to_lowercase().contains(&filter)
            || language_label(&extension.lang, lang)
                .to_lowercase()
                .contains(&filter)
            || extension.version_name.to_lowercase().contains(&filter)
    };

    let mut updates: Vec<usize> = suwayomi
        .extensions
        .iter()
        .enumerate()
        .filter(|(_, extension)| {
            extension.is_installed && extension.has_update && matches_filter(extension)
        })
        .map(|(index, _)| index)
        .collect();
    updates.sort_by_key(|index| extension_sort_key(&suwayomi.extensions[*index]));

    let mut installed: Vec<usize> = suwayomi
        .extensions
        .iter()
        .enumerate()
        .filter(|(_, extension)| extension.is_installed && matches_filter(extension))
        .map(|(index, _)| index)
        .collect();
    installed.sort_by_key(|index| extension_sort_key(&suwayomi.extensions[*index]));

    let effective = settings.effective_languages();

    let mut available: Vec<usize> = suwayomi
        .extensions
        .iter()
        .enumerate()
        .filter(|(_, extension)| {
            !extension.is_installed
                && matches_filter(extension)
                && (settings.show_adult || !extension.is_adult())
        })
        .map(|(index, _)| index)
        .collect();
    available.sort_by_key(|index| {
        let extension = &suwayomi.extensions[*index];
        let lang_code = extension.lang.to_lowercase();
        let multi = is_multi_language(&lang_code);
        // Idioma de la UI o preferido (incluye «multi» si el usuario lo agregó
        // como preferido); luego multi/all; luego el resto. Dentro de cada
        // grupo, por nombre: Suwayomi no informa descargas ni popularidad.
        let rank = if let Some(position) = settings.language_rank(&lang_code) {
            (0_u8, position)
        } else if multi && effective.iter().any(|code| is_multi_language(code)) {
            (0_u8, effective.len())
        } else if multi {
            (1_u8, 0)
        } else {
            (2_u8, 0)
        };
        (
            rank,
            lang_code,
            extension.name.to_lowercase(),
            extension.pkg_name.clone(),
        )
    });

    ExtLists {
        updates,
        installed,
        available,
    }
}

fn extension_sort_key(extension: &Extension) -> (String, String) {
    (extension.name.to_lowercase(), extension.pkg_name.clone())
}

fn lang_chip(
    ui: &mut Ui,
    text: &str,
    accent_text: bool,
    clickable: bool,
    tooltip: &str,
    palette: &Palette,
) -> egui::Response {
    let font = egui::FontId::proportional(11.5);
    let text_width = ui
        .painter()
        .layout_no_wrap(text.to_owned(), font.clone(), palette.text)
        .size()
        .x;
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(text_width + 20.0, 24.0),
        if clickable {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    let t = ui.ctx().animate_bool_with_time(
        response.id.with("chip_hov"),
        clickable && response.hovered(),
        0.12,
    );
    let fill = lerp_color(palette.chip_bg, palette.card_hover, t);
    let fg = if accent_text {
        palette.accent
    } else {
        palette.text
    };
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 6, fill);
    painter.rect_stroke(
        rect,
        6,
        Stroke::new(1.0, palette.border),
        egui::StrokeKind::Inside,
    );
    painter.text(rect.center(), egui::Align2::CENTER_CENTER, text, font, fg);
    let response = response.on_hover_text(tooltip);
    if clickable {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

fn status_badge(
    status: &ConnectionStatus,
    lang: Language,
    palette: &Palette,
) -> (&'static str, Color32) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn extension(
        pkg: &str,
        name: &str,
        lang: &str,
        installed: bool,
        has_update: bool,
        warning: &str,
    ) -> Extension {
        Extension {
            pkg_name: pkg.into(),
            name: name.into(),
            lang: lang.into(),
            version_name: "1.0.0".into(),
            icon_url: String::new(),
            is_installed: installed,
            has_update,
            is_obsolete: false,
            store_index_url: None,
            content_warning: warning.into(),
        }
    }

    fn controller(extensions: Vec<Extension>) -> SuwayomiController {
        let mut controller = SuwayomiController::new(
            crate::repos::suwayomi::SuwayomiConfig {
                enabled: false,
                ..Default::default()
            },
            PathBuf::from("/tmp/koma-repos-view-test"),
        );
        controller.extensions = extensions;
        controller
    }

    fn available_packages(lists: &ExtLists, controller: &SuwayomiController) -> Vec<String> {
        lists
            .available
            .iter()
            .map(|index| controller.extensions[*index].pkg_name.clone())
            .collect()
    }

    #[test]
    fn updates_are_conditional_and_missing_updates_jump_to_installed() {
        let with_updates = controller(vec![
            extension("es.a", "A", "es", true, true, "SAFE"),
            extension("es.b", "B", "es", true, false, "SAFE"),
            extension("fr.c", "C", "fr", false, false, "SAFE"),
        ]);
        let settings = AppSettings::default();
        let lists = build_extension_lists(&with_updates, &settings, "", Language::Es);
        assert_eq!(lists.updates.len(), 1);
        assert_eq!(lists.installed.len(), 2);
        assert_eq!(lists.available.len(), 1);
        assert_eq!(effective_section(None, 1), ExtSection::Updates);
        assert_eq!(
            effective_section(Some(ExtSection::Installed), 1),
            ExtSection::Installed
        );

        let without_updates = controller(vec![
            extension("es.b", "B", "es", true, false, "SAFE"),
            extension("fr.c", "C", "fr", false, false, "SAFE"),
        ]);
        let lists = build_extension_lists(&without_updates, &settings, "", Language::Es);
        assert!(lists.updates.is_empty());
        assert_eq!(
            effective_section(None, 0),
            ExtSection::Installed,
            "sin actualizaciones se abre directamente Instaladas"
        );
        assert_eq!(
            effective_section(Some(ExtSection::Updates), 0),
            ExtSection::Installed,
            "al desaparecer las actualizaciones se salta a Instaladas"
        );
    }

    #[test]
    fn available_extensions_prioritize_ui_and_preferred_languages_with_multi() {
        let controller = controller(vec![
            extension("fr.c", "C", "fr", false, false, "SAFE"),
            extension("multi.m", "M", "multi", false, false, "SAFE"),
            extension("en.adult", "Adult", "en", false, false, "NSFW"),
            extension("ja.j", "J", "ja", false, false, "SAFE"),
            extension("en.e", "E", "en", false, false, "SAFE"),
            extension("es.s", "S", "es", false, false, "SAFE"),
        ]);
        // UI español + preferido francés: español (UI), francés (preferido),
        // multi, luego el resto por idioma; el adulto queda fuera.
        let mut settings = AppSettings {
            preferred_languages: vec!["fr".into()],
            ..Default::default()
        };
        let lists = build_extension_lists(&controller, &settings, "", Language::Es);
        assert_eq!(
            available_packages(&lists, &controller),
            vec!["es.s", "fr.c", "multi.m", "en.e", "ja.j"]
        );

        // UI inglés + preferido español: inglés (UI) primero.
        settings.language = Language::En;
        settings.preferred_languages = vec!["es".into()];
        let lists = build_extension_lists(&controller, &settings, "", Language::En);
        assert_eq!(
            available_packages(&lists, &controller),
            vec!["en.e", "es.s", "multi.m", "fr.c", "ja.j"]
        );

        // Con contenido adulto visible, el inglés adulto se ordena junto al inglés.
        settings.show_adult = true;
        let lists = build_extension_lists(&controller, &settings, "", Language::En);
        assert_eq!(
            available_packages(&lists, &controller),
            vec!["en.adult", "en.e", "es.s", "multi.m", "fr.c", "ja.j"]
        );

        // El filtro de búsqueda se aplica a todas las secciones, incluso por
        // nombre legible del idioma.
        let lists = build_extension_lists(&controller, &settings, "multi", Language::En);
        assert_eq!(available_packages(&lists, &controller), vec!["multi.m"]);
        assert!(lists.updates.is_empty());
        assert!(lists.installed.is_empty());
    }
}
