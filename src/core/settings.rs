//! Preferencias de la aplicación persistidas en `settings.json`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::core::storage::{load_json, save_json};

/// Ancho de la columna de lectura al 100 %, en puntos lógicos.
pub const PAGE_BASE_WIDTH: f32 = 900.0;
pub const DEFAULT_READER_ZOOM: f32 = 0.80;
pub const MIN_READER_ZOOM: f32 = 0.50;
pub const MAX_READER_ZOOM: f32 = 2.00;
/// Pasos de zoom en porcentaje (5 %): 50 %, 55 %, …, 200 %.
pub const READER_ZOOM_STEP: f32 = 0.05;

/// Paso de desplazamiento del lector: fracción de la ventana que avanzan
/// `J`/`K`/flechas.
pub const DEFAULT_SCROLL_STEP: f32 = 0.85;
pub const MIN_SCROLL_STEP: f32 = 0.25;
pub const MAX_SCROLL_STEP: f32 = 1.00;

/// Fracción de la ventana que avanza cada muesca de la rueda del mouse.
pub const DEFAULT_WHEEL_STEP: f32 = 0.15;
pub const MIN_WHEEL_STEP: f32 = 0.05;
pub const MAX_WHEEL_STEP: f32 = 0.50;

/// Limita el zoom al rango válido y lo cuantiza a pasos de 5 % para mostrar
/// siempre un porcentaje claro (por ejemplo 80 %, nunca 58 %).
pub fn normalize_reader_zoom(zoom: f32) -> f32 {
    if !zoom.is_finite() {
        return DEFAULT_READER_ZOOM;
    }
    let clamped = zoom.clamp(MIN_READER_ZOOM, MAX_READER_ZOOM);
    let percent = ((clamped * 100.0) / 5.0).round() * 5.0;
    (percent / 100.0).clamp(MIN_READER_ZOOM, MAX_READER_ZOOM)
}

/// Ajuste de página en modo paginado.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum PageFit {
    #[default]
    Height,
    Width,
}

/// Preferencias de lectura paginada de una serie.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PagedPrefs {
    /// Derecha a izquierda (manga).
    pub rtl: bool,
    pub double: bool,
    /// En doble página, la portada también va en pareja (corre los pliegos).
    pub shift: bool,
    pub fit: PageFit,
}

impl Default for PagedPrefs {
    fn default() -> Self {
        Self {
            rtl: true,
            double: false,
            shift: false,
            fit: PageFit::Height,
        }
    }
}

impl PagedPrefs {
    /// Como abre un PDF: dos páginas, la portada sola y de izquierda a derecha.
    pub const PDF: Self = Self {
        rtl: false,
        double: true,
        shift: false,
        fit: PageFit::Height,
    };
}

/// Filtro de las páginas para leer de noche.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum PageFilter {
    Dim,
    Warm,
    Invert,
    /// También recibe valores de otra versión sin invalidar `settings.json`.
    #[default]
    #[serde(other)]
    Off,
}

impl PageFilter {
    pub const ALL: [Self; 4] = [Self::Off, Self::Dim, Self::Warm, Self::Invert];

    pub fn label(self, lang: Language) -> &'static str {
        match self {
            Self::Off => lang.pick("Sin filtro", "No filter"),
            Self::Dim => lang.pick("Atenuado", "Dimmed"),
            Self::Warm => lang.pick("Cálido", "Warm"),
            Self::Invert => lang.pick("Invertido", "Inverted"),
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Off => Self::Dim,
            Self::Dim => Self::Warm,
            Self::Warm => Self::Invert,
            Self::Invert => Self::Off,
        }
    }
}

/// Fondo de lectura: alrededor de las páginas y papel de los libros.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Background {
    Black,
    Gray,
    Sepia,
    /// Oscuro para páginas; los libros siguen el tema de la app.
    #[default]
    #[serde(other)]
    Auto,
}

impl Background {
    pub const ALL: [Self; 4] = [Self::Auto, Self::Black, Self::Gray, Self::Sepia];

    pub fn label(self, lang: Language) -> &'static str {
        match self {
            Self::Auto => lang.pick("Normal", "Default"),
            Self::Black => lang.pick("Negro", "Black"),
            Self::Gray => lang.pick("Gris", "Gray"),
            Self::Sepia => "Sepia",
        }
    }
}

/// Segundos que tarda el avance automático en recorrer una pantalla.
pub const AUTO_SECONDS: std::ops::RangeInclusive<f32> = 2.0..=60.0;

/// Opciones de vista del lector, comunes a todas las series.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReaderView {
    pub filter: PageFilter,
    pub background: Background,
    pub auto_seconds: f32,
    /// Cuánto pesa el filtro, de 0 (nada) a 1.
    pub filter_strength: f32,
    /// Barras del lector opacas, para quien no lee bien sobre vidrio.
    pub solid_bars: bool,
}

impl Default for ReaderView {
    fn default() -> Self {
        Self {
            filter: PageFilter::Off,
            background: Background::Auto,
            auto_seconds: 12.0,
            filter_strength: 1.0,
            solid_bars: false,
        }
    }
}

impl ReaderView {
    pub fn normalize(&mut self) {
        self.auto_seconds = if self.auto_seconds.is_finite() {
            self.auto_seconds
                .round()
                .clamp(*AUTO_SECONDS.start(), *AUTO_SECONDS.end())
        } else {
            Self::default().auto_seconds
        };
        self.filter_strength = if self.filter_strength.is_finite() {
            self.filter_strength.clamp(0.0, 1.0)
        } else {
            1.0
        };
    }
}

/// Orden de la biblioteca.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum LibrarySort {
    Title,
    Recent,
    /// También recibe valores de otra versión sin invalidar `settings.json`.
    #[default]
    #[serde(other)]
    Default,
}

impl LibrarySort {
    pub const ALL: [Self; 3] = [Self::Default, Self::Title, Self::Recent];

    pub fn label(self, lang: Language) -> &'static str {
        match self {
            Self::Default => lang.pick("Predeterminado", "Default"),
            Self::Title => lang.pick("Título", "Title"),
            Self::Recent => lang.pick("Leídos hace poco", "Recently read"),
        }
    }
}

/// Idioma de la interfaz.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    Es,
    En,
}

impl Language {
    pub fn code(self) -> &'static str {
        match self {
            Self::Es => "es",
            Self::En => "en",
        }
    }

    /// Nombre del idioma en su propia lengua (siempre legible en el wizard).
    pub fn native_name(self) -> &'static str {
        match self {
            Self::Es => "Español",
            Self::En => "English",
        }
    }

    /// Elige el texto según el idioma activo.
    pub fn pick<'a>(self, es: &'a str, en: &'a str) -> &'a str {
        match self {
            Self::Es => es,
            Self::En => en,
        }
    }
}

/// Preferencia de tema visual.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ThemePreference {
    Light,
    Dark,
    #[default]
    System,
}

impl ThemePreference {
    pub fn label(self, lang: Language) -> &'static str {
        match (self, lang) {
            (Self::Light, Language::Es) => "Claro",
            (Self::Light, Language::En) => "Light",
            (Self::Dark, Language::Es) => "Oscuro",
            (Self::Dark, Language::En) => "Dark",
            (Self::System, Language::Es) => "Sistema",
            (Self::System, Language::En) => "System",
        }
    }
}

/// Color de acento de la interfaz. Los tonos de cada tema viven en `ui::theme`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum AccentColor {
    Blue,
    Teal,
    Green,
    /// El ámbar del diseño. Antes el acento por defecto se guardaba como
    /// «orange» y era este mismo tono.
    #[default]
    #[serde(alias = "orange")]
    Amber,
    #[serde(rename = "tangerine")]
    Orange,
    Sand,
    Pink,
    /// También recibe los nombres desconocidos: un acento de otra versión no
    /// debe invalidar todo `settings.json`.
    #[serde(other)]
    Indigo,
}

impl AccentColor {
    pub const ALL: [Self; 8] = [
        Self::Amber,
        Self::Orange,
        Self::Sand,
        Self::Indigo,
        Self::Blue,
        Self::Teal,
        Self::Green,
        Self::Pink,
    ];

    pub fn label(self, lang: Language) -> &'static str {
        match self {
            Self::Amber => lang.pick("Ámbar", "Amber"),
            Self::Sand => lang.pick("Arena", "Sand"),
            Self::Indigo => lang.pick("Índigo", "Indigo"),
            Self::Blue => lang.pick("Azul", "Blue"),
            Self::Teal => lang.pick("Turquesa", "Teal"),
            Self::Green => lang.pick("Verde", "Green"),
            Self::Orange => lang.pick("Naranja", "Orange"),
            Self::Pink => lang.pick("Rosa", "Pink"),
        }
    }
}

pub const BOOK_FONT_SIZES: std::ops::RangeInclusive<f32> = 13.0..=34.0;
pub const BOOK_LINE_SPACINGS: std::ops::RangeInclusive<f32> = 1.2..=2.2;
/// Ancho de la columna en letras «m»; a menos ancho, más margen.
pub const BOOK_WIDTHS: std::ops::RangeInclusive<f32> = 22.0..=62.0;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BookFont {
    Serif,
    Mono,
    #[default]
    #[serde(other)]
    Sans,
}

impl BookFont {
    pub const ALL: [Self; 3] = [Self::Sans, Self::Serif, Self::Mono];

    pub fn label(self, lang: Language) -> &'static str {
        match self {
            Self::Sans => "Sans",
            Self::Serif => "Serif",
            Self::Mono => lang.pick("Fija", "Mono"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BookStyle {
    pub font_size: f32,
    pub line_spacing: f32,
    pub width: f32,
    pub font: BookFont,
}

impl Default for BookStyle {
    fn default() -> Self {
        Self {
            font_size: 19.0,
            line_spacing: 1.6,
            // Unos 65–70 caracteres por renglón.
            width: 34.0,
            font: BookFont::Sans,
        }
    }
}

impl BookStyle {
    /// Pasos enteros de letra y de una décima de interlineado, en rango.
    pub fn normalize(&mut self) {
        let default = Self::default();
        let clean = |value: f32, fallback: f32| if value.is_finite() { value } else { fallback };
        self.font_size = clean(self.font_size, default.font_size)
            .round()
            .clamp(*BOOK_FONT_SIZES.start(), *BOOK_FONT_SIZES.end());
        self.line_spacing = ((clean(self.line_spacing, default.line_spacing) * 10.0).round()
            / 10.0)
            .clamp(*BOOK_LINE_SPACINGS.start(), *BOOK_LINE_SPACINGS.end());
        self.width = clean(self.width, default.width)
            .round()
            .clamp(*BOOK_WIDTHS.start(), *BOOK_WIDTHS.end());
    }
}

/// Configuración de la interfaz y preferencias de catálogo del usuario.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub language: Language,
    pub theme: ThemePreference,
    pub accent: AccentColor,
    /// `false` en el primer arranque: muestra el asistente inicial.
    pub onboarding_done: bool,
    /// Idiomas adicionales preferidos (códigos BCP 47 cortos: `en`, `es`, `ja`...).
    pub preferred_languages: Vec<String>,
    /// Permite mostrar extensiones/fuentes marcadas como NSFW o mixtas.
    pub show_adult: bool,
    /// Explorar: `true` = grilla (por defecto), `false` = lista.
    pub explore_grid: bool,
    /// Explorar: `true` = Libros (OPDS), `false` = Manga (Suwayomi).
    pub explore_books: bool,
    /// Zoom del lector sobre `PAGE_BASE_WIDTH` (0.50..=2.00; 0.80 por defecto).
    /// El antiguo `reader_zoom` (porcentaje de la ventana) se ignora.
    pub reader_page_zoom: f32,
    /// Paso de scroll del lector (0.25..=1.00; 0.85 por defecto).
    pub reader_scroll_step: f32,
    /// Avance de la rueda (0.05..=0.50; 0.15 por defecto).
    pub reader_wheel_step: f32,
    /// Series que se leen paginadas; las demás usan lectura continua.
    pub paged_series: BTreeMap<String, PagedPrefs>,
    /// Grupo de traducción elegido por serie remota (`servidor|id`).
    pub chapter_groups: BTreeMap<String, String>,
    pub library_sort: LibrarySort,
    /// Letra e interlineado de los libros EPUB.
    pub book_style: BookStyle,
    pub reader_view: ReaderView,
    /// Atajos del lector cambiados: acción → nombre de la tecla.
    pub shortcuts: BTreeMap<String, String>,
    /// Carpeta compartida donde se sincronizan progreso y marcadores.
    pub sync_dir: Option<String>,
    /// Repositorio de extensiones elegido que todavía no se pudo agregar.
    pub pending_repository: Option<String>,
    /// Series en las que se eligió lectura continua a mano (mismas claves).
    pub continuous_series: BTreeSet<String>,
    /// Series que se leen con los bordes recortados (claves de `paged_series`).
    pub cropped_series: BTreeSet<String>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            language: Language::Es,
            theme: ThemePreference::System,
            accent: AccentColor::Amber,
            onboarding_done: false,
            preferred_languages: Vec::new(),
            show_adult: false,
            explore_grid: true,
            explore_books: false,
            reader_page_zoom: DEFAULT_READER_ZOOM,
            reader_scroll_step: DEFAULT_SCROLL_STEP,
            reader_wheel_step: DEFAULT_WHEEL_STEP,
            paged_series: BTreeMap::new(),
            chapter_groups: BTreeMap::new(),
            library_sort: LibrarySort::Default,
            book_style: BookStyle::default(),
            reader_view: ReaderView::default(),
            shortcuts: BTreeMap::new(),
            sync_dir: None,
            pending_repository: None,
            continuous_series: BTreeSet::new(),
            cropped_series: BTreeSet::new(),
        }
    }
}

impl AppSettings {
    /// Modo con el que abre una serie: lo elegido a mano; si nunca se eligió,
    /// paginado para un manga y continuo para el resto.
    pub fn reading_mode(&self, key: &str, manga: bool) -> Option<PagedPrefs> {
        if let Some(prefs) = self.paged_series.get(key) {
            Some(*prefs)
        } else if self.continuous_series.contains(key) {
            None
        } else {
            manga.then(PagedPrefs::default)
        }
    }

    /// Como `reading_mode`, para un PDF: sin elección a mano, doble página.
    pub fn pdf_reading_mode(&self, key: &str) -> Option<PagedPrefs> {
        if self.paged_series.contains_key(key) || self.continuous_series.contains(key) {
            self.reading_mode(key, false)
        } else {
            Some(PagedPrefs::PDF)
        }
    }

    pub fn choose_reading_mode(&mut self, key: String, mode: Option<PagedPrefs>) {
        match mode {
            Some(prefs) => {
                self.continuous_series.remove(&key);
                self.paged_series.insert(key, prefs);
            }
            None => {
                self.paged_series.remove(&key);
                self.continuous_series.insert(key);
            }
        }
    }

    /// Normaliza códigos de idioma, duplicados y zoom.
    pub fn normalize(&mut self) {
        let mut languages = Vec::new();
        for raw in &self.preferred_languages {
            let code = raw.trim().to_lowercase();
            if code.is_empty()
                || code.len() > 16
                || !code.chars().all(|character| {
                    character.is_ascii_alphanumeric() || character == '-' || character == '_'
                })
            {
                continue;
            }
            if code != self.language.code() && !languages.contains(&code) {
                languages.push(code);
            }
        }
        self.preferred_languages = languages;
        self.book_style.normalize();
        self.reader_view.normalize();
        self.reader_page_zoom = normalize_reader_zoom(self.reader_page_zoom);
        self.reader_wheel_step = if self.reader_wheel_step.is_finite() {
            self.reader_wheel_step.clamp(MIN_WHEEL_STEP, MAX_WHEEL_STEP)
        } else {
            DEFAULT_WHEEL_STEP
        };
        self.reader_scroll_step = if self.reader_scroll_step.is_finite() {
            self.reader_scroll_step
                .clamp(MIN_SCROLL_STEP, MAX_SCROLL_STEP)
        } else {
            DEFAULT_SCROLL_STEP
        };
    }

    /// Idioma de la interfaz primero y luego los idiomas preferidos.
    pub fn effective_languages(&self) -> Vec<String> {
        let mut languages = vec![self.language.code().to_owned()];
        for language in &self.preferred_languages {
            let code = language.to_lowercase();
            if !languages.contains(&code) {
                languages.push(code);
            }
        }
        languages
    }

    /// Posición de un idioma entre los preferidos. Uno regional (`pt-BR`)
    /// cuenta como su idioma base si no se eligió la variante exacta.
    pub fn language_rank(&self, code: &str) -> Option<usize> {
        let code = code.to_lowercase();
        let languages = self.effective_languages();
        let position = |code: &str| languages.iter().position(|language| language == code);
        position(&code).or_else(|| position(code.split('-').next()?))
    }

    pub fn add_preferred_language(&mut self, raw: &str) -> bool {
        let code = raw.trim().to_lowercase();
        if code.is_empty()
            || code == self.language.code()
            || self.preferred_languages.contains(&code)
        {
            return false;
        }
        self.preferred_languages.push(code);
        self.normalize();
        true
    }

    pub fn remove_preferred_language(&mut self, code: &str) -> bool {
        let before = self.preferred_languages.len();
        self.preferred_languages.retain(|item| item != code);
        before != self.preferred_languages.len()
    }
}

/// Carga `settings.json`. Si no existe o está corrupto devuelve los valores por
/// defecto (y el error en el segundo caso) para no bloquear el arranque.
pub fn load_settings(path: &Path) -> (AppSettings, Option<String>) {
    let mut settings = match load_json::<AppSettings>(path) {
        Ok(Some(settings)) => settings,
        Ok(None) => AppSettings::default(),
        Err(error) => return (AppSettings::default(), Some(error)),
    };
    settings.normalize();
    (settings, None)
}

pub fn save_settings(path: &Path, settings: &AppSettings) -> Result<(), String> {
    save_json(path, settings)
}

/// Nombre legible de un código de idioma (para chips y filtros).
pub fn language_label(code: &str, lang: Language) -> String {
    match code.to_lowercase().as_str() {
        "es" => "Español".to_owned(),
        "en" => "English".to_owned(),
        "ja" => lang.pick("Japonés", "Japanese").to_owned(),
        "ko" => lang.pick("Coreano", "Korean").to_owned(),
        "zh" => lang.pick("Chino", "Chinese").to_owned(),
        "pt" => lang.pick("Portugués", "Portuguese").to_owned(),
        "fr" => lang.pick("Francés", "French").to_owned(),
        "de" => lang.pick("Alemán", "German").to_owned(),
        "it" => lang.pick("Italiano", "Italian").to_owned(),
        "ru" => lang.pick("Ruso", "Russian").to_owned(),
        "ar" => lang.pick("Árabe", "Arabic").to_owned(),
        "id" => lang.pick("Indonesio", "Indonesian").to_owned(),
        "th" => lang.pick("Tailandés", "Thai").to_owned(),
        "vi" => lang.pick("Vietnamita", "Vietnamese").to_owned(),
        "tr" => lang.pick("Turco", "Turkish").to_owned(),
        "pl" => lang.pick("Polaco", "Polish").to_owned(),
        "multi" | "all" => lang.pick("Multi", "Multi").to_owned(),
        other => other.to_uppercase(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_path(name: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "koma-settings-{name}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir.join("settings.json")
    }

    #[test]
    fn defaults_target_spanish_system_and_grid() {
        let settings = AppSettings::default();
        assert_eq!(settings.language, Language::Es);
        assert_eq!(settings.theme, ThemePreference::System);
        assert!(!settings.onboarding_done);
        assert!(settings.explore_grid);
        assert!(!settings.show_adult);
        assert!((settings.reader_page_zoom - 0.80).abs() < f32::EPSILON);
        assert_eq!(settings.effective_languages(), vec!["es"]);
    }

    #[test]
    fn preferred_languages_are_normalized_and_ordered() {
        let mut settings = AppSettings {
            language: Language::En,
            preferred_languages: vec![" ES ".into(), "es".into(), "ja".into(), "bad code!".into()],
            reader_page_zoom: 5.0,
            book_style: BookStyle {
                font_size: 99.0,
                line_spacing: f32::NAN,
                ..BookStyle::default()
            },
            reader_view: ReaderView {
                auto_seconds: f32::NAN,
                ..Default::default()
            },
            ..Default::default()
        };
        settings.normalize();
        assert_eq!(settings.preferred_languages, vec!["es", "ja"]);
        assert_eq!(settings.effective_languages(), vec!["en", "es", "ja"]);
        assert_eq!(settings.reader_page_zoom, 2.0);
        assert_eq!(settings.book_style.font_size, 34.0);
        assert_eq!(settings.book_style.line_spacing, 1.6);
        assert_eq!(settings.reader_view, ReaderView::default());
        assert!(!settings.add_preferred_language("en"));
        assert!(settings.add_preferred_language("PT"));
        assert!(settings.remove_preferred_language("pt"));

        // Porcentajes siempre en pasos de 5 %.
        assert_eq!(normalize_reader_zoom(0.58), 0.60);
        assert_eq!(normalize_reader_zoom(0.80), 0.80);
        assert_eq!(normalize_reader_zoom(0.01), 0.50);
        assert_eq!(normalize_reader_zoom(9.0), 2.00);
        assert_eq!(normalize_reader_zoom(f32::NAN), DEFAULT_READER_ZOOM);

        settings.reader_scroll_step = 9.0;
        settings.normalize();
        assert_eq!(settings.reader_scroll_step, MAX_SCROLL_STEP);
    }

    #[test]
    fn settings_roundtrip_is_atomic_and_legacy_json_loads() {
        let path = temp_path("roundtrip");
        let mut settings = AppSettings {
            language: Language::En,
            theme: ThemePreference::Light,
            accent: AccentColor::Teal,
            onboarding_done: true,
            preferred_languages: vec!["es".into()],
            show_adult: true,
            explore_grid: false,
            explore_books: true,
            reader_page_zoom: 0.65,
            reader_scroll_step: 0.50,
            reader_wheel_step: 0.25,
            paged_series: BTreeMap::from([("local:/x".into(), PagedPrefs::default())]),
            chapter_groups: BTreeMap::from([("s|1".into(), "Grupo".into())]),
            library_sort: LibrarySort::Title,
            book_style: BookStyle {
                font_size: 24.0,
                line_spacing: 1.8,
                ..BookStyle::default()
            },
            reader_view: ReaderView {
                filter: PageFilter::Invert,
                auto_seconds: 20.0,
                ..ReaderView::default()
            },
            shortcuts: BTreeMap::from([("down".into(), "S".into())]),
            sync_dir: Some("/nube/koma".into()),
            pending_repository: Some("https://ejemplo.invalid/index.pb".into()),
            continuous_series: BTreeSet::from(["local:/y".into()]),
            cropped_series: BTreeSet::from(["local:/x".into()]),
        };
        settings.normalize();
        save_settings(&path, &settings).unwrap();
        assert!(!path.with_file_name(".settings.json.tmp").exists());
        let (loaded, error) = load_settings(&path);
        assert!(error.is_none());
        assert_eq!(loaded, settings);

        fs::write(
            &path,
            r#"{"language":"en","accent":"ultravioleta","reader_view":{"filter":"sepia"}}"#,
        )
        .unwrap();
        let (unknown_accent, error) = load_settings(&path);
        assert!(error.is_none());
        assert_eq!(unknown_accent.language, Language::En);
        assert_eq!(unknown_accent.accent, AccentColor::Indigo);
        assert_eq!(unknown_accent.reader_view, ReaderView::default());

        fs::write(&path, r#"{"language":"en","reader_zoom":0.5}"#).unwrap();
        let (legacy, error) = load_settings(&path);
        assert!(error.is_none());
        assert_eq!(legacy.language, Language::En);
        assert_eq!(legacy.theme, ThemePreference::System);
        assert!(!legacy.onboarding_done);
        // El zoom antiguo era relativo a la ventana: no se reinterpreta.
        assert_eq!(legacy.reader_page_zoom, DEFAULT_READER_ZOOM);

        fs::write(&path, "{ roto").unwrap();
        let (fallback, error) = load_settings(&path);
        assert!(error.is_some());
        assert_eq!(fallback, AppSettings::default());
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_chosen_reading_mode_beats_the_automatic_one() {
        let mut settings = AppSettings::default();
        assert_eq!(
            settings.reading_mode("a", true),
            Some(PagedPrefs::default())
        );
        assert_eq!(settings.reading_mode("a", false), None);
        settings.choose_reading_mode("a".into(), None);
        assert_eq!(settings.reading_mode("a", true), None);
        let double = PagedPrefs {
            double: true,
            ..PagedPrefs::default()
        };
        settings.choose_reading_mode("a".into(), Some(double));
        assert_eq!(settings.reading_mode("a", false), Some(double));
        // Un PDF abre en doble página, salvo que se haya elegido otra cosa.
        assert_eq!(
            settings.pdf_reading_mode("nuevo.pdf"),
            Some(PagedPrefs::PDF)
        );
        settings.choose_reading_mode("nuevo.pdf".into(), None);
        assert_eq!(settings.pdf_reading_mode("nuevo.pdf"), None);
    }
}
