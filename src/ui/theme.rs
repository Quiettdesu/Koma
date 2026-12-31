//! Paletas claro/oscuro, tema del sistema y estilos base de egui.

use std::process::Command;

use eframe::egui::{
    self, Color32, Context, CornerRadius, FontFamily, FontId, Shadow, Stroke, TextStyle, Theme,
    Visuals,
};

use crate::core::settings::{AccentColor, Background, ThemePreference};

/// Radios entre 8 y 12: superficies 12, controles 8.
pub const RADIUS_CARD: u8 = 12;
pub const RADIUS_TRACK: u8 = 10;
pub const RADIUS_CONTROL: u8 = 8;
pub const RADIUS_CHIP: u8 = 6;
pub const RADIUS_COVER: u8 = 8;
/// Alto de botones, campos y pestañas.
pub const CONTROL_HEIGHT: f32 = 32.0;

/// Duración de las transiciones de estado (hover, selección, aparición).
pub const MOTION: f32 = 0.16;

/// El lector es siempre oscuro, sea cual sea el tema de la interfaz.
pub const READER_BG: Color32 = Color32::from_rgb(7, 7, 9);
pub const READER_PAGE_PLACEHOLDER: Color32 = Color32::from_rgb(18, 18, 22);
pub const READER_ERROR_PLACEHOLDER: Color32 = Color32::from_rgb(24, 25, 32);
pub const READER_TEXT: Color32 = Color32::from_rgb(205, 207, 215);
pub const READER_MUTED: Color32 = Color32::from_rgb(135, 140, 156);
pub const READER_RULE: Color32 = Color32::from_rgb(38, 40, 50);

/// Fondo y tintas de un fondo de lectura elegido.
#[derive(Debug, Clone, Copy)]
pub struct Paper {
    pub bg: Color32,
    pub text: Color32,
    pub muted: Color32,
}

/// `None` en «Normal»: cada lector usa sus colores de siempre.
pub fn paper(background: Background) -> Option<Paper> {
    let rgb = |[r, g, b]: [u8; 3]| Color32::from_rgb(r, g, b);
    let (bg, text, muted) = match background {
        Background::Auto => return None,
        Background::Black => ([0, 0, 0], [205, 207, 215], [135, 140, 156]),
        Background::Gray => ([44, 44, 48], [218, 219, 223], [168, 170, 180]),
        Background::Sepia => ([238, 226, 201], [58, 46, 34], [108, 90, 66]),
    };
    Some(Paper {
        bg: rgb(bg),
        text: rgb(text),
        muted: rgb(muted),
    })
}

/// Interpola dos colores (`t` en 0..=1). Para `t <= 0` devuelve `a` exacto.
pub fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    if t <= 0.0 {
        return a;
    }
    if t >= 1.0 {
        return b;
    }
    let mix = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_unmultiplied(
        mix(a.r(), b.r()),
        mix(a.g(), b.g()),
        mix(a.b(), b.b()),
        mix(a.a(), b.a()),
    )
}

/// Colores semánticos compartidos por todas las vistas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    pub dark: bool,
    pub panel_bg: Color32,
    pub card_bg: Color32,
    pub card_hover: Color32,
    pub elevated: Color32,
    pub border: Color32,
    pub border_strong: Color32,
    pub input_bg: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub accent: Color32,
    pub on_accent: Color32,
    pub error: Color32,
    pub ok: Color32,
    pub warn: Color32,
    pub chip_bg: Color32,
    /// Tinte de vidrio para superficies sobre el fondo liso de la app.
    pub glass: Color32,
    /// Variante casi opaca para lo que flota sobre portadas, páginas o texto:
    /// egui no puede desenfocar lo de atrás, así que el contraste lo da el tinte.
    pub glass_solid: Color32,
    /// Brillo del borde superior del vidrio.
    pub glass_edge: Color32,
}

impl Palette {
    pub fn for_mode(dark: bool) -> Self {
        if dark {
            // Superficies escalonadas: lienzo, superficie y elevada.
            Self {
                dark: true,
                panel_bg: Color32::from_rgb(11, 13, 16),
                card_bg: Color32::from_rgb(18, 22, 28),
                card_hover: Color32::from_rgb(29, 35, 45),
                elevated: Color32::from_rgb(24, 29, 38),
                border: Color32::from_rgba_unmultiplied(255, 255, 255, 20),
                border_strong: Color32::from_rgba_unmultiplied(255, 255, 255, 46),
                input_bg: Color32::from_rgb(18, 22, 28),
                text: Color32::from_rgb(234, 237, 243),
                muted: Color32::from_rgb(154, 163, 178),
                accent: Color32::from_rgb(245, 158, 11),
                on_accent: Color32::from_rgb(20, 14, 4),
                error: Color32::from_rgb(244, 132, 132),
                ok: Color32::from_rgb(124, 206, 160),
                warn: Color32::from_rgb(234, 188, 108),
                chip_bg: Color32::from_rgb(24, 29, 38),
                glass: Color32::from_rgba_unmultiplied(24, 29, 38, 150),
                glass_solid: Color32::from_rgba_unmultiplied(24, 29, 38, 242),
                glass_edge: Color32::from_rgba_unmultiplied(255, 255, 255, 12),
            }
        } else {
            Self {
                dark: false,
                panel_bg: Color32::from_rgb(244, 245, 250),
                card_bg: Color32::from_rgb(255, 255, 255),
                card_hover: Color32::from_rgb(232, 235, 246),
                elevated: Color32::from_rgb(255, 255, 255),
                border: Color32::from_rgb(224, 227, 238),
                border_strong: Color32::from_rgb(194, 200, 220),
                input_bg: Color32::from_rgb(248, 249, 252),
                text: Color32::from_rgb(23, 26, 38),
                muted: Color32::from_rgb(92, 99, 118),
                accent: Color32::from_rgb(164, 70, 0),
                on_accent: Color32::from_rgb(255, 255, 255),
                error: Color32::from_rgb(196, 43, 56),
                ok: Color32::from_rgb(25, 122, 76),
                warn: Color32::from_rgb(154, 91, 11),
                chip_bg: Color32::from_rgb(237, 239, 247),
                glass: Color32::from_rgba_unmultiplied(255, 255, 255, 178),
                glass_solid: Color32::from_rgba_unmultiplied(255, 255, 255, 236),
                glass_edge: Color32::from_rgba_unmultiplied(255, 255, 255, 235),
            }
        }
    }

    /// Reemplaza el acento por el tono de `accent` verificado para este modo.
    pub fn with_accent(mut self, accent: AccentColor) -> Self {
        let (dark, light) = match accent {
            AccentColor::Indigo => ((140, 158, 255), (79, 70, 229)),
            AccentColor::Blue => ((104, 178, 255), (0, 94, 196)),
            AccentColor::Teal => ((84, 206, 206), (0, 108, 114)),
            AccentColor::Green => ((120, 212, 144), (20, 112, 62)),
            AccentColor::Orange => ((245, 158, 11), (164, 70, 0)),
            AccentColor::Pink => ((255, 150, 188), (186, 24, 94)),
        };
        let (r, g, b) = if self.dark { dark } else { light };
        self.accent = Color32::from_rgb(r, g, b);
        self
    }

    /// Relleno de las barras: el vidrio ya compuesto sobre el fondo. Es opaco
    /// porque detrás de una barra no hay contenido que dejar ver.
    pub fn bar_bg(&self) -> Color32 {
        self.panel_bg.blend(self.glass)
    }

    /// Barra flotante del lector: deja ver la página de atrás. El tinte es lo
    /// bastante denso para que el texto se lea sobre una página blanca o negra;
    /// `solid` la vuelve opaca.
    pub fn reader_bar(&self, solid: bool) -> Color32 {
        if solid {
            return self.bar_bg();
        }
        let [r, g, b, _] = self.bar_bg().to_srgba_unmultiplied();
        Color32::from_rgba_unmultiplied(r, g, b, 232)
    }

    /// Relleno de lo seleccionado: superficie teñida con el acento.
    pub fn selected_bg(&self) -> Color32 {
        lerp_color(
            self.card_bg,
            self.accent,
            if self.dark { 0.18 } else { 0.11 },
        )
    }

    /// Sombra en dos capas: contacto fijo y ambiente que crece con `lift` (0..=1).
    pub fn shadows(&self, lift: f32) -> [Shadow; 2] {
        let lift = lift.clamp(0.0, 1.0);
        let (color, contact, ambient) = if self.dark {
            (Color32::BLACK, 0.32, 0.42)
        } else {
            (Color32::from_rgb(24, 30, 58), 0.07, 0.13)
        };
        [
            Shadow {
                offset: [0, 8],
                blur: 24,
                spread: 0,
                color: color.gamma_multiply(ambient * lift),
            },
            Shadow {
                offset: [0, 1],
                blur: 4,
                spread: 0,
                color: color.gamma_multiply(contact),
            },
        ]
    }
}

/// Resuelve si el tema efectivo es oscuro.
pub fn resolve_dark(preference: ThemePreference) -> bool {
    match preference {
        ThemePreference::Light => false,
        ThemePreference::Dark => true,
        ThemePreference::System => detect_system_dark(),
    }
}

/// Detecta la preferencia del sistema operativo. Ante cualquier duda usa
/// oscuro como fallback limpio (la app fue diseñada primero en oscuro).
pub fn detect_system_dark() -> bool {
    #[cfg(windows)]
    {
        if let Some(dark) = windows_system_dark() {
            return dark;
        }
    }
    #[cfg(target_os = "linux")]
    {
        if let Some(dark) = linux_system_dark() {
            return dark;
        }
    }
    true
}

#[cfg(target_os = "linux")]
fn linux_system_dark() -> Option<bool> {
    if let Ok(output) = Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "color-scheme"])
        .output()
        && output.status.success()
    {
        let text = String::from_utf8_lossy(&output.stdout).to_lowercase();
        if text.contains("prefer-dark") {
            return Some(true);
        }
        if text.contains("prefer-light") {
            return Some(false);
        }
    }
    if let Ok(output) = Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "gtk-theme"])
        .output()
        && output.status.success()
    {
        let text = String::from_utf8_lossy(&output.stdout).to_lowercase();
        if text.contains("dark") {
            return Some(true);
        }
        if !text.trim().is_empty() && text.contains("light") {
            return Some(false);
        }
    }
    if let Some(home) = std::env::var_os("HOME") {
        let home = std::path::PathBuf::from(home);
        for relative in [
            ".config/gtk-3.0/settings.ini",
            ".config/gtk-4.0/settings.ini",
        ] {
            if let Ok(text) = std::fs::read_to_string(home.join(relative)) {
                let lower = text.to_lowercase();
                if lower.contains("gtk-application-prefer-dark-theme=1")
                    || lower.lines().any(|line| {
                        line.contains("gtk-theme-name") && line.to_lowercase().contains("dark")
                    })
                {
                    return Some(true);
                }
                if lower.contains("gtk-application-prefer-dark-theme=0") {
                    return Some(false);
                }
            }
        }
    }
    None
}

#[cfg(windows)]
fn windows_system_dark() -> Option<bool> {
    let output = Command::new("reg")
        .args([
            "query",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
            "/v",
            "AppsUseLightTheme",
        ])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout).to_lowercase();
    if text.contains("0x0") {
        Some(true)
    } else if text.contains("0x1") {
        Some(false)
    } else {
        None
    }
}

fn build_visuals(palette: &Palette) -> Visuals {
    let mut visuals = if palette.dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };
    visuals.dark_mode = palette.dark;
    visuals.override_text_color = Some(palette.text);
    visuals.weak_text_color = Some(palette.muted);
    visuals.panel_fill = palette.panel_bg;
    // Menús y tooltips flotan sobre portadas y texto.
    visuals.window_fill = palette.elevated;
    visuals.menu_corner_radius = CornerRadius::same(RADIUS_TRACK);
    visuals.window_corner_radius = CornerRadius::same(RADIUS_CARD);
    visuals.popup_shadow = palette.shadows(1.0)[0];
    visuals.window_shadow = palette.shadows(1.0)[0];
    visuals.window_stroke = Stroke::new(1.0, palette.border);
    visuals.extreme_bg_color = palette.input_bg;
    visuals.faint_bg_color = palette.card_bg;
    visuals.selection.bg_fill =
        palette
            .accent
            .gamma_multiply(if palette.dark { 0.20 } else { 0.12 });
    visuals.selection.stroke = Stroke::new(1.0, palette.accent);
    visuals.hyperlink_color = palette.accent;

    let radius = CornerRadius::same(RADIUS_CONTROL);
    let widgets = &mut visuals.widgets;
    widgets.noninteractive.bg_fill = palette.panel_bg;
    widgets.noninteractive.weak_bg_fill = palette.panel_bg;
    widgets.noninteractive.bg_stroke = Stroke::new(1.0, palette.border);
    widgets.noninteractive.fg_stroke = Stroke::new(1.0, palette.text);
    widgets.noninteractive.corner_radius = radius;
    widgets.noninteractive.expansion = 0.0;

    // Riel de sliders y casillas: necesitan verse sin estar activos.
    widgets.inactive.bg_fill = palette.border_strong;
    widgets.inactive.weak_bg_fill = palette.chip_bg;
    widgets.inactive.bg_stroke = Stroke::new(1.0, palette.border);
    widgets.inactive.fg_stroke = Stroke::new(1.0, palette.text);
    widgets.inactive.corner_radius = radius;
    widgets.inactive.expansion = 0.0;

    widgets.hovered.bg_fill = palette.card_hover;
    widgets.hovered.weak_bg_fill = palette.card_hover;
    widgets.hovered.bg_stroke = Stroke::new(1.0, palette.border_strong);
    widgets.hovered.fg_stroke = Stroke::new(1.0, palette.text);
    widgets.hovered.corner_radius = radius;
    widgets.hovered.expansion = 0.0;

    let active_fill = if palette.dark { 0.28 } else { 0.18 };
    widgets.active.bg_fill = palette.accent.gamma_multiply(active_fill);
    widgets.active.weak_bg_fill = palette.accent.gamma_multiply(active_fill);
    widgets.active.bg_stroke = Stroke::new(1.0, palette.accent);
    // `strong_text_color()` de egui toma el color de `widgets.active`; debe ser
    // el color de texto principal para que las negritas sigan siendo legibles.
    widgets.active.fg_stroke = Stroke::new(1.0, palette.text);
    widgets.active.corner_radius = radius;
    widgets.active.expansion = 0.0;

    widgets.open.bg_fill = palette.card_hover;
    widgets.open.weak_bg_fill = palette.card_hover;
    widgets.open.bg_stroke = Stroke::new(1.0, palette.border_strong);
    widgets.open.fg_stroke = Stroke::new(1.0, palette.text);
    widgets.open.corner_radius = radius;
    widgets.open.expansion = 0.0;

    visuals
}

/// Aplica paleta, estilos y tema a egui. Devuelve el modo oscuro resuelto.
pub fn apply_theme(ctx: &Context, preference: ThemePreference, accent: AccentColor) -> bool {
    let dark = resolve_dark(preference);
    let dark_palette = Palette::for_mode(true).with_accent(accent);
    let light_palette = Palette::for_mode(false).with_accent(accent);
    ctx.set_visuals_of(Theme::Dark, build_visuals(&dark_palette));
    ctx.set_visuals_of(Theme::Light, build_visuals(&light_palette));
    ctx.set_theme(if dark { Theme::Dark } else { Theme::Light });

    let bold_family = FontFamily::Name(crate::ui::text::BOLD_FAMILY.into());
    ctx.all_styles_mut(|style| {
        style.spacing.item_spacing = egui::vec2(8.0, 8.0);
        style.spacing.button_padding = egui::vec2(11.0, 5.0);
        style.spacing.interact_size.y = CONTROL_HEIGHT;
        style.spacing.slider_rail_height = 4.0;
        style.spacing.window_margin = egui::Margin::same(14);

        // Scrollbar flotante y discreto: nunca empuja el contenido lateralmente.
        style.spacing.scroll.floating = true;
        style.spacing.scroll.bar_width = 8.0;
        style.spacing.scroll.floating_width = 4.0;
        style.spacing.scroll.floating_allocated_width = 0.0;
        style.spacing.scroll.bar_inner_margin = 2.0;
        style.spacing.scroll.dormant_handle_opacity = 0.28;
        style.spacing.scroll.dormant_background_opacity = 0.0;
        style.spacing.scroll.active_background_opacity = 0.05;
        style.spacing.scroll.interact_background_opacity = 0.10;
        style.spacing.scroll.foreground_color = false;

        style
            .text_styles
            .insert(TextStyle::Heading, FontId::new(20.0, bold_family.clone()));
        style
            .text_styles
            .insert(TextStyle::Body, FontId::new(13.5, FontFamily::Proportional));
        style.text_styles.insert(
            TextStyle::Button,
            FontId::new(13.0, FontFamily::Proportional),
        );
        style.text_styles.insert(
            TextStyle::Small,
            FontId::new(11.5, FontFamily::Proportional),
        );
        style.text_styles.insert(
            TextStyle::Monospace,
            FontId::new(12.0, FontFamily::Monospace),
        );
    });
    dark
}

/// Ratio de contraste WCAG 2.x entre dos colores opacos.
#[cfg(test)]
pub fn contrast_ratio(a: Color32, b: Color32) -> f32 {
    fn channel(value: u8) -> f32 {
        let c = value as f32 / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    }
    let luminance = |color: Color32| {
        0.2126 * channel(color.r()) + 0.7152 * channel(color.g()) + 0.0722 * channel(color.b())
    };
    let l1 = luminance(a).max(luminance(b));
    let l2 = luminance(a).min(luminance(b));
    (l1 + 0.05) / (l2 + 0.05)
}

#[cfg(test)]
mod tests {
    #[test]
    fn translucent_reader_bars_stay_legible_over_white_and_black_pages() {
        let channel = |value: u8| {
            let value = f32::from(value) / 255.0;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        let luminance = |color: Color32| {
            0.2126 * channel(color.r()) + 0.7152 * channel(color.g()) + 0.0722 * channel(color.b())
        };
        for dark in [true, false] {
            let palette = Palette::for_mode(dark);
            for page in [Color32::WHITE, Color32::BLACK] {
                let behind = luminance(page.blend(palette.reader_bar(false)));
                for text in [palette.text, palette.muted] {
                    let (a, b) = (luminance(text), behind);
                    let contrast = (a.max(b) + 0.05) / (a.min(b) + 0.05);
                    assert!(contrast >= 4.5, "dark={dark} {page:?} {contrast}");
                }
            }
        }
    }

    use super::*;

    #[test]
    fn palettes_have_distinct_backgrounds_and_modes() {
        let dark = Palette::for_mode(true);
        let light = Palette::for_mode(false);
        assert!(dark.dark);
        assert!(!light.dark);
        assert_ne!(dark.panel_bg, light.panel_bg);
        assert_ne!(dark.text, light.text);
        assert_ne!(dark.glass_solid, light.glass_solid);
    }

    #[test]
    fn text_tokens_meet_wcag_aa_contrast_in_both_modes() {
        for dark in [true, false] {
            let palette = Palette::for_mode(dark);
            for surface in [palette.panel_bg, palette.card_bg, palette.card_hover] {
                assert!(
                    contrast_ratio(palette.text, surface) >= 4.5,
                    "texto principal sin contraste AA (dark={dark})"
                );
                assert!(
                    contrast_ratio(palette.muted, surface) >= 4.5,
                    "texto muted sin contraste AA (dark={dark}): {}",
                    contrast_ratio(palette.muted, surface)
                );
            }
        }
    }

    #[test]
    fn every_accent_meets_wcag_aa_contrast_in_both_modes() {
        for dark in [true, false] {
            for accent in AccentColor::ALL {
                let palette = Palette::for_mode(dark).with_accent(accent);
                for surface in [palette.panel_bg, palette.card_bg, palette.selected_bg()] {
                    let ratio = contrast_ratio(palette.accent, surface);
                    assert!(ratio >= 4.5, "{accent:?} dark={dark}: {ratio}");
                }
                let ratio = contrast_ratio(palette.on_accent, palette.accent);
                assert!(ratio >= 4.5, "botón {accent:?} dark={dark}: {ratio}");
            }
        }
    }

    #[test]
    fn solid_glass_stays_readable_over_any_page() {
        for dark in [true, false] {
            let palette = Palette::for_mode(dark);
            // El peor fondo posible es una página toda blanca o toda negra.
            for behind in [Color32::WHITE, Color32::BLACK] {
                let surface = behind.blend(palette.glass_solid);
                for text in [palette.text, palette.muted] {
                    let ratio = contrast_ratio(text, surface);
                    assert!(ratio >= 4.5, "dark={dark} sobre {behind:?}: {ratio}");
                }
            }
        }
    }
}
