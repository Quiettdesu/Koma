//! Utilidades de idioma para la interfaz.

/// Indica si una extensión es multi-idioma (`multi` / `all`).
pub fn is_multi_language(code: &str) -> bool {
    matches!(code.trim().to_lowercase().as_str(), "multi" | "all")
}
