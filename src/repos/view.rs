//! Pestaña Extensiones: actualizaciones pendientes, instaladas y catálogo
//! disponible priorizado por idioma de interfaz e idiomas preferidos.

use eframe::egui::{self, Align, Color32, Context, Layout, RichText, ScrollArea, Stroke, Ui};

use crate::core::settings::{AppSettings, Language, language_label};
use crate::repos::images::{RemoteImageCache, RemoteImageState, remote_icon_key};
use crate::repos::suwayomi::{ConnectionStatus, Extension, SuwayomiController, resolve_image_url};
use crate::ui::Palette;
use crate::ui::i18n::is_multi_language;
use crate::ui::text::{bold_font, title_font};
use crate::ui::theme::{RADIUS_CONTROL, lerp_color};
use crate::ui::toast::Toasts;
use crate::ui::widgets::{
    chip, chip_colored, initials, page_title, paint_cover_fill, primary_button, secondary_button,
    segmented, status_dot, text_input,
};
use crate::ui::window::{Icon, icon_button, paint_icon};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtSection {
    Updates,
    Installed,
    Available,
}

const EXT_ROW_HEIGHT: f32 = 68.0;
const ICON_SIZE: f32 = 36.0;

/// Resultado de dibujar la pestaña Extensiones.
#[derive(Debug, Default)]
pub struct ExtensionsOutcome {
    /// El usuario pidió ir a Ajustes → Fuentes.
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
            page_title(ui, lang.pick("Extensiones", "Extensions"), palette);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let checking = matches!(
                    suwayomi.status,
                    ConnectionStatus::Checking | ConnectionStatus::Starting
                );
                let check =
                    secondary_button(lang.pick("Comprobar conexión", "Check connection"), palette);
                if ui.add_enabled(!checking, check).clicked() {
                    suwayomi.probe(ctx);
                }
                let (label, color) = status_badge(&suwayomi.status, lang, palette);
                status_dot(ui, color, label, palette);
            });
        });
        ui.label(
            RichText::new(lang.pick(
                "El idioma de fuente es el de los capítulos. El de la app se cambia en Ajustes.",
                "Source language is the chapters' one. The app's language is set in Settings.",
            ))
            .size(13.0)
            .color(palette.muted),
        );
        ui.add_space(16.0);

        if !suwayomi.status.is_connected() {
            ui.label(if suwayomi.in_use() {
                lang.pick(
                    "Conectate a Suwayomi para ver y administrar extensiones.",
                    "Connect to Suwayomi to browse and manage extensions.",
                )
            } else {
                lang.pick(
                    "Para leer series en línea, sumá un repositorio de extensiones en Fuentes.",
                    "To read series online, add an extension repository in Sources.",
                )
            });
            ui.add_space(8.0);
            let go = lang.pick("Ir a Fuentes", "Go to Sources");
            if ui.add(secondary_button(go, palette)).clicked() {
                outcome.go_server_settings = true;
            }
            return outcome;
        }

        let mut add_language: Option<String> = None;
        let mut remove_language: Option<String> = None;

        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(12.0, 8.0);
            let hint = lang.pick(
                "Buscar extensión o idioma…",
                "Search extension or language…",
            );
            let search = text_input(&mut self.extension_filter, hint).desired_width(260.0);
            let filter_changed = ui.add(search).changed();
            let mut hide_adult = !settings.show_adult;
            let adult = lang.pick("Ocultar contenido 18+", "Hide 18+ content");
            if ui.checkbox(&mut hide_adult, adult).changed() {
                settings.show_adult = !hide_adult;
                icons.cancel_pending();
            }
            let reload = lang.pick("Actualizar catálogo", "Refresh catalog");
            let reload = secondary_button(reload, palette);
            if ui.add_enabled(!suwayomi.catalog_loading, reload).clicked() {
                refresh_catalog = true;
            }
            if suwayomi.catalog_loading {
                ui.spinner();
            }
            if filter_changed {
                icons.cancel_pending();
            }
        });

        if let Some(error) = &suwayomi.catalog_error {
            ui.label(RichText::new(error).size(11.5).color(palette.error));
        }

        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
            ui.label(
                RichText::new(lang.pick("Idioma de fuente", "Source language"))
                    .size(13.0)
                    .color(palette.muted),
            );
            let ui_chip = lang.native_name().to_owned();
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
        ui.add_space(16.0);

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

        let updates = format!("{} ({})", lang.pick("Actualizaciones", "Updates"), counts.0);
        let installed = format!("{} ({})", lang.pick("Instaladas", "Installed"), counts.1);
        let available = format!("{} ({})", lang.pick("Disponibles", "Available"), counts.2);
        ui.horizontal(|ui| {
            let options = [
                (ExtSection::Updates, updates.as_str()),
                (ExtSection::Installed, installed.as_str()),
                (ExtSection::Available, available.as_str()),
            ];
            if segmented(ui, options, &mut section, palette) {
                if section == ExtSection::Updates && counts.0 == 0 {
                    // Salto directo a Instaladas si no hay actualizaciones.
                    section = ExtSection::Installed;
                }
                self.selected_section = Some(section);
                icons.cancel_pending();
            }
            if section == ExtSection::Updates {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let all = lang.pick("Actualizar todo", "Update all");
                    let idle = suwayomi.busy_extensions.is_empty();
                    if ui
                        .add_enabled(idle, secondary_button(all, palette))
                        .clicked()
                    {
                        update_all = true;
                    }
                });
            }
        });
        ui.add_space(12.0);

        let current_view = (self.extension_filter.clone(), section);
        if self.last_filter_seen.as_ref() != Some(&current_view) {
            self.last_filter_seen = Some(current_view);
            icons.cancel_pending();
        }

        let (indices, empty) = match section {
            ExtSection::Updates => (
                &lists.updates,
                lang.pick("No hay actualizaciones pendientes.", "No updates pending."),
            ),
            ExtSection::Installed => (
                &lists.installed,
                lang.pick(
                    "Todavía no instalaste ninguna extensión.",
                    "You haven't installed any extensions yet.",
                ),
            ),
            ExtSection::Available => (
                &lists.available,
                lang.pick(
                    "No hay extensiones disponibles con los filtros actuales.",
                    "No available extensions match the current filters.",
                ),
            ),
        };
        if indices.is_empty() {
            ui.label(RichText::new(empty).color(palette.muted));
        } else {
            self.show_rows(
                ui,
                suwayomi,
                icons,
                indices,
                palette,
                lang,
                &mut install_action,
                &mut uninstall_action,
            );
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
                    let size = egui::vec2(ui.available_width(), EXT_ROW_HEIGHT);
                    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                    ui.painter().hline(
                        rect.x_range(),
                        rect.bottom() - 0.5,
                        Stroke::new(1.0, palette.border),
                    );
                    let mut row_ui = ui.new_child(
                        egui::UiBuilder::new()
                            .id_salt(("extension", &extension.pkg_name))
                            .max_rect(rect)
                            .layout(Layout::left_to_right(Align::Center)),
                    );
                    let ui = &mut row_ui;
                    ui.spacing_mut().item_spacing.x = 12.0;

                    let (tile, _) = ui.allocate_exact_size(
                        egui::vec2(ICON_SIZE, ICON_SIZE),
                        egui::Sense::hover(),
                    );
                    let painter = ui.painter_at(tile);
                    painter.rect_filled(tile, RADIUS_CONTROL, palette.chip_bg);
                    let texture = resolve_image_url(&suwayomi.config.url, &extension.icon_url)
                        .and_then(|url| {
                            let key = remote_icon_key(&url, 72);
                            icons.ensure(&key, &url, 72);
                            match icons.get(&key) {
                                Some(RemoteImageState::Ready(texture)) => Some(texture),
                                _ => None,
                            }
                        });
                    if let Some(texture) = texture {
                        paint_cover_fill(&painter, texture, tile);
                    } else {
                        painter.text(
                            tile.center(),
                            egui::Align2::CENTER_CENTER,
                            initials(&extension.name),
                            bold_font(13.0),
                            palette.text,
                        );
                    }

                    let actions_width = 150.0;
                    let info_width = (ui.available_width() - actions_width - 12.0).max(100.0);
                    ui.allocate_ui_with_layout(
                        egui::vec2(info_width, 44.0),
                        Layout::top_down(Align::LEFT),
                        |ui| {
                            ui.set_width(info_width);
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&extension.name)
                                        .font(title_font(15.0))
                                        .color(palette.text),
                                )
                                .truncate(),
                            )
                            .on_hover_text(&extension.pkg_name);

                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                let (icon, status, color) =
                                    extension_status(extension, lang, palette);
                                if let Some(icon) = icon {
                                    let (mark, _) = ui.allocate_exact_size(
                                        egui::vec2(14.0, 14.0),
                                        egui::Sense::hover(),
                                    );
                                    paint_icon(ui.painter(), icon, mark.center(), 6.0, color);
                                }
                                ui.label(RichText::new(status).size(12.0).color(color));
                                if !extension.lang.trim().is_empty() {
                                    let code = if is_multi_language(&extension.lang) {
                                        "Multi".to_owned()
                                    } else {
                                        extension.lang.to_uppercase()
                                    };
                                    chip(ui, &code, palette);
                                }
                                if extension.is_adult() {
                                    let fill = lerp_color(palette.card_bg, palette.warn, 0.2);
                                    chip_colored(ui, "18+", fill, palette.warn, palette);
                                }
                                if !extension.version_name.trim().is_empty() {
                                    let version = format!("v{}", extension.version_name);
                                    ui.label(
                                        RichText::new(version).size(12.0).color(palette.muted),
                                    );
                                }
                            });
                        },
                    );

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        if suwayomi.busy_extensions.contains(&extension.pkg_name) {
                            ui.spinner();
                        } else if extension.is_installed {
                            let label = lang.pick("Más acciones", "More actions");
                            let more = icon_button(ui, Icon::More, label, true, palette);
                            egui::Popup::menu(&more).show(|ui| {
                                let uninstall = lang.pick("Desinstalar", "Uninstall");
                                if ui.button(uninstall).clicked() {
                                    *uninstall_action = Some(extension.pkg_name.clone());
                                    ui.close();
                                }
                            });
                            let update = lang.pick("Actualizar", "Update");
                            if extension.has_update && primary_button(ui, update, palette).clicked()
                            {
                                *install_action = Some((extension.pkg_name.clone(), true));
                            }
                        } else {
                            let install = lang.pick("Instalar", "Install");
                            if ui.add(secondary_button(install, palette)).clicked() {
                                *install_action = Some((extension.pkg_name.clone(), false));
                            }
                        }
                    });
                }
            });
    }
}

/// Lo que hay que saber de una extensión, con su icono y su color.
fn extension_status(
    extension: &Extension,
    lang: Language,
    palette: &Palette,
) -> (Option<Icon>, &'static str, Color32) {
    if !extension.is_installed {
        (None, lang.pick("Disponible", "Available"), palette.muted)
    } else if extension.has_update {
        let text = lang.pick("Actualización disponible", "Update available");
        (Some(Icon::Download), text, palette.accent)
    } else if extension.is_obsolete {
        (None, lang.pick("Obsoleta", "Obsolete"), palette.error)
    } else {
        (
            Some(Icon::Check),
            lang.pick("Instalada", "Installed"),
            palette.ok,
        )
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
    painter.rect_filled(rect, 12, fill);
    painter.rect_stroke(
        rect,
        12,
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
