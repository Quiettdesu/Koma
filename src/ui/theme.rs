//! Paletas claro/oscuro, tema del sistema y estilos base de egui.

use std::process::Command;

use eframe::egui::{
    self, Color32, Context, CornerRadius, FontFamily, FontId, Shadow, Stroke, TextStyle, Theme,
    Visuals,
};

use crate::core::settings::{AccentColor, Background, ThemePreference};

/// Radios del estilo «editorial oscuro»: portadas casi rectas, controles 8.
pub const RADIUS_CARD: u8 = 10;
pub const RADIUS_TRACK: u8 = 9;
pub const RADIUS_CONTROL: u8 = 8;
pub const RADIUS_CHIP: u8 = 6;
pub const RADIUS_COVER: u8 = 4;
/// Alto de botones, campos y pestañas.
pub const CONTROL_HEIGHT: f32 = 34.0;

/// Duración de las transiciones de estado (hover, selección, aparición).
pub const MOTION: f32 = 0.16;

/// El lector es siempre oscuro, sea cual sea el tema de la interfaz.
pub const READER_BG: Color32 = Color32::from_rgb(14, 12, 10);
pub const READER_PAGE_PLACEHOLDER: Color32 = Color32::from_rgb(29, 25, 22);
pub const READER_ERROR_PLACEHOLDER: Color32 = Color32::from_rgb(38, 33, 29);
pub const READER_TEXT: Color32 = Color32::from_rgb(198, 187, 171);
pub const READER_MUTED: Color32 = Color32::from_rgb(156, 146, 132);
pub const READER_RULE: Color32 = Color32::from_rgb(47, 41, 36);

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
    /// Texto secundario, entre `text` y `muted`.
    pub text_soft: Color32,
    pub muted: Color32,
    /// Fondo del menú lateral.
    pub rail: Color32,
    /// Relleno de la opción elegida de un selector. No lleva texto `muted`.
    pub selected: Color32,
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
        let rgb = Color32::from_rgb;
        let tint = Color32::from_rgba_unmultiplied;
        if dark {
            // Negro cálido escalonado: lienzo, superficie, elevada y menú.
            Self {
                dark: true,
                panel_bg: rgb(21, 18, 16),
                card_bg: rgb(29, 25, 22),
                card_hover: rgb(38, 33, 29),
                elevated: rgb(47, 41, 36),
                border: tint(241, 233, 220, 26),
                border_strong: tint(241, 233, 220, 56),
                input_bg: rgb(29, 25, 22),
                text: rgb(241, 233, 220),
                text_soft: rgb(198, 187, 171),
                muted: rgb(156, 146, 132),
                rail: rgb(16, 14, 12),
                selected: rgb(58, 50, 43),
                accent: rgb(232, 163, 61),
                on_accent: rgb(28, 20, 6),
                error: rgb(242, 135, 122),
                ok: rgb(143, 199, 164),
                warn: rgb(234, 188, 108),
                chip_bg: rgb(38, 33, 29),
                glass: tint(29, 25, 22, 150),
                glass_solid: tint(29, 25, 22, 245),
                glass_edge: tint(241, 233, 220, 16),
            }
        } else {
            // La misma escala en papel.
            Self {
                dark: false,
                panel_bg: rgb(244, 238, 227),
                card_bg: rgb(251, 247, 239),
                card_hover: rgb(235, 227, 213),
                elevated: rgb(255, 252, 246),
                border: tint(35, 29, 23, 30),
                border_strong: tint(35, 29, 23, 72),
                input_bg: rgb(251, 247, 239),
                text: rgb(35, 29, 23),
                text_soft: rgb(79, 70, 59),
                muted: rgb(101, 90, 76),
                rail: rgb(235, 227, 213),
                selected: rgb(224, 213, 195),
                accent: rgb(136, 78, 8),
                on_accent: rgb(255, 255, 255),
                error: rgb(176, 40, 46),
                ok: rgb(29, 111, 68),
                warn: rgb(136, 80, 8),
                chip_bg: rgb(235, 227, 213),
                glass: tint(251, 247, 239, 178),
                glass_solid: tint(251, 247, 239, 238),
                glass_edge: tint(255, 255, 255, 235),
            }
        }
    }

    /// Reemplaza el acento por el tono de `accent` verificado para este modo.
    pub fn with_accent(mut self, accent: AccentColor) -> Self {
        let (dark, light) = match accent {
            AccentColor::Amber => ((232, 163, 61), (136, 78, 8)),
            AccentColor::Orange => ((242, 140, 75), (144, 68, 12)),
            AccentColor::Sand => ((216, 186, 115), (108, 86, 24)),
            AccentColor::Indigo => ((140, 158, 255), (70, 60, 214)),
            AccentColor::Blue => ((104, 178, 255), (0, 86, 182)),
            AccentColor::Teal => ((84, 206, 206), (0, 100, 106)),
            AccentColor::Green => ((120, 212, 144), (16, 100, 54)),
            AccentColor::Pink => ((255, 150, 188), (172, 20, 86)),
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
        Color32::from_rgba_unmultiplied(r, g, b, 245)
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

/// Si el escritorio pide menos movimiento: la primera apertura no anima.
pub fn reduced_motion() -> bool {
    #[cfg(target_os = "linux")]
    {
        Command::new("gsettings")
            .args(["get", "org.gnome.desktop.interface", "enable-animations"])
            .output()
            .is_ok_and(|output| {
                output.status.success() && String::from_utf8_lossy(&output.stdout).contains("false")
            })
    }
    // «Efectos de animación» de Windows. El `MinAnimate` del registro es otra
    // cosa: solo la animación de minimizar y maximizar ventanas.
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW,
        };
        let mut on: windows_sys::core::BOOL = 1;
        // SAFETY: esta consulta escribe un `BOOL` en el puntero recibido.
        let read = unsafe {
            SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut on).cast(), 0)
        };
        read != 0 && on == 0
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        false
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
    let mut command = Command::new("reg");
    crate::core::hide_console(&mut command);
    let output = command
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
            .insert(TextStyle::Heading, crate::ui::text::title_font(20.0));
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
                for surface in [palette.panel_bg, palette.card_bg, palette.selected] {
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

    /// Cambia «Efectos de animación» solo en esta sesión de Windows y lo deja
    /// como estaba.
    #[cfg(windows)]
    #[test]
    fn reduced_motion_follows_the_animation_effects_setting() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            SPI_SETCLIENTAREAANIMATION, SystemParametersInfoW,
        };
        let set = |on: bool| {
            // SAFETY: esta acción recibe el valor en el lugar del puntero.
            unsafe {
                SystemParametersInfoW(
                    SPI_SETCLIENTAREAANIMATION,
                    0,
                    std::ptr::without_provenance_mut(usize::from(on)),
                    0,
                )
            }
        };
        let was_reduced = super::reduced_motion();
        let seen = [true, false].map(|on| (set(on), super::reduced_motion()));
        set(!was_reduced);
        assert!(seen.iter().all(|(done, _)| *done != 0));
        assert_eq!(seen.map(|(_, reduced)| reduced), [false, true]);
    }
}
