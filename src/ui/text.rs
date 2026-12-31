//! Utilidades de texto: fuentes de respaldo para glifos, limpieza de emojis
//! problemáticos, parser Markdown ligero y renderizado con egui.

use std::sync::Arc;

use crate::core::settings::BookFont;
use eframe::egui::text::LayoutJob;
use eframe::egui::{
    self, Color32, Context, FontData, FontDefinitions, FontFamily, FontId, RichText, TextFormat, Ui,
};

use crate::ui::theme::Palette;

/// Familia personalizada para negritas (se apoya en una fuente bold del
/// sistema si existe; si no, usa la proporcional normal como fallback).
pub const BOLD_FAMILY: &str = "koma_bold";

const SERIF_FAMILY: &str = "koma_serif";
const SERIF_BOLD_FAMILY: &str = "koma_serif_bold";

/// Letra del texto de un libro.
pub fn book_font(font: BookFont, size: f32, bold: bool) -> FontId {
    match font {
        BookFont::Sans if bold => bold_font(size),
        BookFont::Sans => FontId::proportional(size),
        BookFont::Mono => FontId::monospace(size),
        BookFont::Serif => {
            let family = if bold {
                SERIF_BOLD_FAMILY
            } else {
                SERIF_FAMILY
            };
            FontId::new(size, FontFamily::Name(family.into()))
        }
    }
}

pub fn bold_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(BOLD_FAMILY.into()))
}

fn font_candidates() -> Vec<(&'static str, &'static str)> {
    #[cfg(target_os = "linux")]
    {
        vec![
            (
                "koma_fallback_dejavu",
                "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            ),
            (
                "koma_fallback_dejavu2",
                "/usr/share/fonts/TTF/DejaVuSans.ttf",
            ),
            (
                "koma_fallback_symbols2",
                "/usr/share/fonts/noto/NotoSansSymbols2-Regular.ttf",
            ),
            (
                "koma_fallback_symbols",
                "/usr/share/fonts/noto/NotoSansSymbols-Regular.ttf",
            ),
            (
                "koma_fallback_symbols3",
                "/usr/share/fonts/truetype/noto/NotoSansSymbols2-Regular.ttf",
            ),
            (
                "koma_fallback_symbols4",
                "/usr/share/fonts/opentype/noto/NotoSansSymbols2-Regular.ttf",
            ),
            (
                "koma_fallback_emoji",
                "/usr/share/fonts/truetype/noto/NotoEmoji-Regular.ttf",
            ),
            (
                "koma_fallback_emoji2",
                "/usr/share/fonts/noto/NotoEmoji-Regular.ttf",
            ),
        ]
    }
    #[cfg(windows)]
    {
        vec![
            ("koma_fallback_symbols", r"C:\Windows\Fonts\seguisym.ttf"),
            ("koma_fallback_segoe", r"C:\Windows\Fonts\segoeui.ttf"),
            ("koma_fallback_arial", r"C:\Windows\Fonts\arial.ttf"),
        ]
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        Vec::new()
    }
}

/// Primera serif instalada, para el texto de los libros: normal y negrita.
fn serif_candidates() -> Vec<(&'static str, &'static str)> {
    if cfg!(windows) {
        vec![(
            r"C:\Windows\Fonts\georgia.ttf",
            r"C:\Windows\Fonts\georgiab.ttf",
        )]
    } else {
        vec![
            (
                "/usr/share/fonts/liberation/LiberationSerif-Regular.ttf",
                "/usr/share/fonts/liberation/LiberationSerif-Bold.ttf",
            ),
            (
                "/usr/share/fonts/truetype/liberation/LiberationSerif-Regular.ttf",
                "/usr/share/fonts/truetype/liberation/LiberationSerif-Bold.ttf",
            ),
            (
                "/usr/share/fonts/TTF/DejaVuSerif.ttf",
                "/usr/share/fonts/TTF/DejaVuSerif-Bold.ttf",
            ),
            (
                "/usr/share/fonts/truetype/dejavu/DejaVuSerif.ttf",
                "/usr/share/fonts/truetype/dejavu/DejaVuSerif-Bold.ttf",
            ),
            (
                "/usr/share/fonts/noto/NotoSerif-Regular.ttf",
                "/usr/share/fonts/noto/NotoSerif-Bold.ttf",
            ),
        ]
    }
}

fn bold_candidates() -> Vec<(&'static str, &'static str)> {
    #[cfg(target_os = "linux")]
    {
        vec![
            (
                "koma_bold_dejavu",
                "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
            ),
            (
                "koma_bold_dejavu2",
                "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
            ),
            ("koma_bold_noto", "/usr/share/fonts/noto/NotoSans-Bold.ttf"),
            (
                "koma_bold_liberation",
                "/usr/share/fonts/liberation/LiberationSans-Bold.ttf",
            ),
        ]
    }
    #[cfg(windows)]
    {
        vec![
            ("koma_bold_segoe", r"C:\Windows\Fonts\segoeuib.ttf"),
            ("koma_bold_arial", r"C:\Windows\Fonts\arialbd.ttf"),
        ]
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        Vec::new()
    }
}

/// Registra fuentes de respaldo del sistema para evitar glifos faltantes
/// (cuadritos) en símbolos, estrellas y textos con emojis de las fuentes.
pub fn configure_fonts(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    let default_proportional = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    let mut fallback_keys = Vec::new();
    for (key, path) in font_candidates() {
        if fonts.font_data.contains_key(key) {
            continue;
        }
        if let Ok(bytes) = std::fs::read(path) {
            fonts
                .font_data
                .insert(key.to_owned(), Arc::new(FontData::from_owned(bytes)));
            fallback_keys.push(key.to_owned());
        }
    }

    let mut bold_family = Vec::new();
    for (key, path) in bold_candidates() {
        if let Ok(bytes) = std::fs::read(path) {
            fonts
                .font_data
                .insert(key.to_owned(), Arc::new(FontData::from_owned(bytes)));
            bold_family.push(key.to_owned());
            break;
        }
    }
    bold_family.extend(default_proportional.iter().cloned());
    bold_family.extend(fallback_keys.iter().cloned());

    if let Some(proportional) = fonts.families.get_mut(&FontFamily::Proportional) {
        for key in &fallback_keys {
            if !proportional.contains(key) {
                proportional.push(key.clone());
            }
        }
    }
    if let Some(monospace) = fonts.families.get_mut(&FontFamily::Monospace) {
        for key in &fallback_keys {
            if !monospace.contains(key) {
                monospace.push(key.clone());
            }
        }
    }
    let serif = serif_candidates().into_iter().find_map(|(regular, bold)| {
        Some((std::fs::read(regular).ok()?, std::fs::read(bold).ok()?))
    });
    // Sin serif instalada, «Serif» se ve como la de siempre.
    let (mut regular, mut bold) = (default_proportional.clone(), bold_family.clone());
    if let Some((regular_bytes, bold_bytes)) = serif {
        for (family, key, bytes) in [
            (&mut regular, "koma_serif", regular_bytes),
            (&mut bold, "koma_serif_bold", bold_bytes),
        ] {
            fonts
                .font_data
                .insert(key.to_owned(), Arc::new(FontData::from_owned(bytes)));
            family.insert(0, key.to_owned());
        }
    }
    regular.extend(fallback_keys.iter().cloned());
    fonts
        .families
        .insert(FontFamily::Name(SERIF_FAMILY.into()), regular);
    fonts
        .families
        .insert(FontFamily::Name(SERIF_BOLD_FAMILY.into()), bold);
    fonts.families.insert(
        FontFamily::Name(BOLD_FAMILY.into()),
        if bold_family.is_empty() {
            default_proportional
        } else {
            bold_family
        },
    );
    ctx.set_fonts(fonts);
}

fn strip_html_tags(raw: &str) -> String {
    let mut output = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(character) = chars.next() {
        if character != '<' {
            output.push(character);
            continue;
        }
        let mut tag = String::new();
        let mut closed = false;
        for next in chars.by_ref() {
            if next == '>' {
                closed = true;
                break;
            }
            tag.push(next);
        }
        if !closed {
            output.push('<');
            output.push_str(&tag);
            continue;
        }
        let name = tag
            .trim()
            .trim_start_matches('/')
            .split_whitespace()
            .next()
            .unwrap_or("")
            .to_lowercase();
        match name.as_str() {
            "br" => output.push('\n'),
            "li" => output.push_str("\n- "),
            "p" | "div" | "h1" | "h2" | "h3" | "hr" | "tr" => output.push('\n'),
            _ => {}
        }
    }
    output
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
}

/// Limpia entradas de fuentes: quita selectores de variación y emojis que las
/// fuentes de egui no pueden dibujar, y traduce los habituales a texto legible.
pub fn sanitize_text(raw: &str) -> String {
    let mut output = String::with_capacity(raw.len());
    for character in raw.chars() {
        match character {
            '\u{fe0f}' | '\u{fe0e}' | '\u{200d}' | '\u{200b}' | '\u{feff}' | '\r' => {}
            '\u{1f51e}' => output.push_str("18+"),
            '👁' => output.push_str("Vistas"),
            '⭐' | '🌟' => output.push('★'),
            '🔥' => output.push_str("Popular"),
            '📖' | '📚' => output.push_str("Capítulos"),
            '✅' => output.push_str("OK"),
            '❌' => output.push_str("No"),
            '❤' => output.push('♥'),
            '➡' => output.push('→'),
            '⬅' => output.push('←'),
            '@'..='~' => output.push(character),
            _ if is_unsupported_symbol(character) => {}
            _ if character.is_control() && character != '\n' && character != '\t' => {}
            other => output.push(other),
        }
    }
    output
}

fn is_unsupported_symbol(character: char) -> bool {
    let code = character as u32;
    (0x1F000..=0x1FAFF).contains(&code)
        || (0x1F1E6..=0x1F1FF).contains(&code)
        || (0xE000..=0xF8FF).contains(&code)
        || (0x2190..=0x21FF).contains(&code) && matches!(character, '↔' | '↕')
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpanStyle {
    Normal,
    Bold,
    Italic,
    BoldItalic,
    Code,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MdSpan {
    pub text: String,
    pub style: SpanStyle,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MdBlock {
    Heading(Vec<MdSpan>),
    Paragraph(Vec<MdSpan>),
    Bullet(Vec<MdSpan>),
    Space,
}

/// Parser Markdown mínimo para descripciones de series: encabezados `#`,
/// listas `-`/`*`, párrafos, negritas `**`/`__`, cursivas `*`/`_`, código
/// inline, enlaces `[texto](url)` y `<br>` HTML.
pub fn parse_markdown(raw: &str) -> Vec<MdBlock> {
    let cleaned = sanitize_text(&strip_html_tags(raw));
    let mut blocks = Vec::new();
    let mut in_code_fence = false;

    for line in cleaned.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            in_code_fence = !in_code_fence;
            continue;
        }
        if in_code_fence {
            if !trimmed.is_empty() {
                blocks.push(MdBlock::Paragraph(parse_inline(trimmed)));
            }
            continue;
        }
        if trimmed.is_empty() {
            if !matches!(blocks.last(), Some(MdBlock::Space) | None) {
                blocks.push(MdBlock::Space);
            }
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix('#') {
            let rest = rest.trim_start_matches('#').trim();
            blocks.push(MdBlock::Heading(parse_inline(rest)));
            continue;
        }
        if let Some(rest) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
            .or_else(|| trimmed.strip_prefix("• "))
            .or_else(|| trimmed.strip_prefix("– "))
        {
            blocks.push(MdBlock::Bullet(parse_inline(rest.trim())));
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("> ") {
            blocks.push(MdBlock::Paragraph(parse_inline(rest.trim())));
            continue;
        }
        // Ignorar separadores markdown sueltos (---, ***).
        if trimmed
            .chars()
            .all(|character| character == '-' || character == '*')
            && trimmed.len() >= 3
        {
            continue;
        }
        blocks.push(MdBlock::Paragraph(parse_inline(trimmed)));
    }
    while matches!(blocks.last(), Some(MdBlock::Space)) {
        blocks.pop();
    }
    blocks
}

fn push_span(spans: &mut Vec<MdSpan>, buffer: &mut String, style: SpanStyle) {
    if buffer.is_empty() {
        return;
    }
    spans.push(MdSpan {
        text: std::mem::take(buffer),
        style,
    });
}

fn parse_inline(text: &str) -> Vec<MdSpan> {
    let chars: Vec<char> = text.chars().collect();
    let mut spans = Vec::new();
    let mut buffer = String::new();
    let mut bold = false;
    let mut italic = false;
    let mut index = 0;

    while index < chars.len() {
        let character = chars[index];
        let next = chars.get(index + 1).copied();

        if character == '`'
            && let Some(end) = chars[index + 1..].iter().position(|item| *item == '`')
        {
            push_span(&mut spans, &mut buffer, inline_style(bold, italic));
            let code: String = chars[index + 1..index + 1 + end].iter().collect();
            spans.push(MdSpan {
                text: code,
                style: SpanStyle::Code,
            });
            index += end + 2;
            continue;
        }

        if character == '['
            && let Some(bracket_rel) = chars[index + 1..].iter().position(|item| *item == ']')
        {
            let close_bracket = index + 1 + bracket_rel;
            if chars.get(close_bracket + 1) == Some(&'(')
                && let Some(paren_rel) = chars[close_bracket + 2..]
                    .iter()
                    .position(|item| *item == ')')
            {
                let close_paren = close_bracket + 2 + paren_rel;
                let label: String = chars[index + 1..close_bracket].iter().collect();
                push_span(&mut spans, &mut buffer, inline_style(bold, italic));
                spans.extend(parse_inline(&label));
                index = close_paren + 1;
                continue;
            }
        }

        if (character == '*' || character == '_') && next == Some(character) {
            push_span(&mut spans, &mut buffer, inline_style(bold, italic));
            bold = !bold;
            index += 2;
            continue;
        }
        let underscore_italic = character == '_'
            && if italic {
                // Cierre de cursiva: el guion bajo final no debe ir seguido de
                // otro carácter alfanumérico.
                next.is_none_or(|next| !next.is_alphanumeric())
            } else {
                // Apertura: no debe estar pegado a una palabra previa y debe
                // tener contenido no vacío después. Así `snake_case` se conserva.
                (index == 0 || !chars[index - 1].is_alphanumeric())
                    && next.is_some_and(|next| !next.is_whitespace())
            };
        if character == '*' || underscore_italic {
            push_span(&mut spans, &mut buffer, inline_style(bold, italic));
            italic = !italic;
            index += 1;
            continue;
        }
        if character == '\\'
            && let Some(escaped) = next
            && matches!(escaped, '*' | '_' | '`' | '[' | ']' | '#')
        {
            buffer.push(escaped);
            index += 2;
            continue;
        }
        buffer.push(character);
        index += 1;
    }
    push_span(&mut spans, &mut buffer, inline_style(bold, italic));
    if spans.is_empty() && !text.is_empty() {
        spans.push(MdSpan {
            text: text.to_owned(),
            style: SpanStyle::Normal,
        });
    }
    spans
}

fn inline_style(bold: bool, italic: bool) -> SpanStyle {
    match (bold, italic) {
        (true, true) => SpanStyle::BoldItalic,
        (true, false) => SpanStyle::Bold,
        (false, true) => SpanStyle::Italic,
        (false, false) => SpanStyle::Normal,
    }
}

/// Texto plano (sin marcas Markdown ni emojis problemáticos) para tarjetas y
/// resúmenes de una línea.
pub fn plain_text(raw: &str, max_chars: usize) -> String {
    let blocks = parse_markdown(raw);
    let mut parts = Vec::new();
    for block in blocks {
        match block {
            MdBlock::Space => {}
            MdBlock::Heading(spans) | MdBlock::Paragraph(spans) | MdBlock::Bullet(spans) => {
                parts.push(
                    spans
                        .into_iter()
                        .map(|span| span.text)
                        .collect::<Vec<_>>()
                        .join(""),
                );
            }
        }
    }
    let compact = parts
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if compact.chars().count() <= max_chars {
        compact
    } else {
        let mut text: String = compact.chars().take(max_chars.saturating_sub(1)).collect();
        text.push('…');
        text
    }
}

fn append_spans(
    job: &mut LayoutJob,
    spans: &[MdSpan],
    size: f32,
    base_color: Color32,
    palette: &Palette,
) {
    for span in spans {
        let (font_id, color, italics, background) = match span.style {
            SpanStyle::Normal => (
                FontId::new(size, FontFamily::Proportional),
                base_color,
                false,
                Color32::TRANSPARENT,
            ),
            SpanStyle::Bold => (bold_font(size), base_color, false, Color32::TRANSPARENT),
            SpanStyle::Italic => (
                FontId::new(size, FontFamily::Proportional),
                base_color,
                true,
                Color32::TRANSPARENT,
            ),
            SpanStyle::BoldItalic => (bold_font(size), base_color, true, Color32::TRANSPARENT),
            SpanStyle::Code => (
                FontId::new(size - 1.0, FontFamily::Monospace),
                palette.text,
                false,
                palette.chip_bg,
            ),
        };
        job.append(
            &span.text,
            0.0,
            TextFormat {
                font_id,
                color,
                italics,
                background,
                ..Default::default()
            },
        );
    }
}

/// Dibuja una descripción limpiando Markdown y usando fuentes de respaldo.
pub fn markdown_ui(ui: &mut Ui, raw: &str, palette: &Palette) {
    let blocks = parse_markdown(raw);
    if blocks.is_empty() {
        return;
    }
    let width = ui.available_width().max(80.0);
    for block in blocks {
        match block {
            MdBlock::Space => ui.add_space(4.0),
            MdBlock::Heading(spans) => {
                let mut job = LayoutJob::default();
                job.wrap.max_width = width;
                append_spans(&mut job, &spans, 15.0, palette.text, palette);
                ui.add(egui::Label::new(job));
                ui.add_space(2.0);
            }
            MdBlock::Paragraph(spans) => {
                let mut job = LayoutJob::default();
                job.wrap.max_width = width;
                append_spans(&mut job, &spans, 13.5, palette.text, palette);
                ui.add(egui::Label::new(job));
            }
            MdBlock::Bullet(spans) => {
                ui.horizontal_top(|ui| {
                    ui.label(RichText::new("•").color(palette.muted));
                    let bullet_width = ui.available_width().max(80.0);
                    let mut job = LayoutJob::default();
                    job.wrap.max_width = bullet_width;
                    append_spans(&mut job, &spans, 13.5, palette.text, palette);
                    ui.add(egui::Label::new(job));
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_bold_headings_bullets_and_links_are_clean() {
        let raw = "## **Rank:** 9\n\n- **Action**\n- [Sitio](https://example.org)\n\nDescripción con **negrita** y *cursiva*.\n<br>Segunda línea &amp; más.";
        let blocks = parse_markdown(raw);
        let heading = blocks.iter().find_map(|block| match block {
            MdBlock::Heading(spans) => Some(spans),
            _ => None,
        });
        let heading = heading.unwrap();
        assert_eq!(heading[0].text, "Rank:");
        assert_eq!(heading[0].style, SpanStyle::Bold);
        assert!(heading.iter().any(|span| span.text.contains("9")));

        let bullets: Vec<&Vec<MdSpan>> = blocks
            .iter()
            .filter_map(|block| match block {
                MdBlock::Bullet(spans) => Some(spans),
                _ => None,
            })
            .collect();
        assert_eq!(bullets.len(), 2);
        assert_eq!(bullets[1][0].text, "Sitio");

        let plain = plain_text(raw, 200);
        assert!(!plain.contains("**"));
        assert!(!plain.contains("]("));
        assert!(plain.contains("Segunda línea & más."));

        let italic = parse_markdown("Una _cursiva_ y snake_case intacto");
        match &italic[0] {
            MdBlock::Paragraph(spans) => {
                assert_eq!(spans[0].text, "Una ");
                assert_eq!(spans[1].text, "cursiva");
                assert_eq!(spans[1].style, SpanStyle::Italic);
                let joined: String = spans.iter().map(|span| span.text.as_str()).collect();
                assert_eq!(joined, "Una cursiva y snake_case intacto");
            }
            other => panic!("bloque inesperado: {other:?}"),
        }

        let unicode = parse_markdown("Ver [sitio español](https://ejemplo.org) ahora");
        assert_eq!(unicode.len(), 1);
        match &unicode[0] {
            MdBlock::Paragraph(spans) => {
                let joined: String = spans.iter().map(|span| span.text.as_str()).collect();
                assert_eq!(joined, "Ver sitio español ahora");
            }
            other => panic!("bloque inesperado: {other:?}"),
        }
    }

    #[test]
    fn sanitize_replaces_or_removes_unsupported_emoji() {
        let cleaned = sanitize_text("🔞 9\n👁 89.892\n🔥 Popular ✅\u{fe0f}");
        assert!(cleaned.contains("18+ 9"));
        assert!(cleaned.contains("Vistas 89.892"));
        assert!(cleaned.contains("Popular OK"));
        assert!(!cleaned.contains('🔞'));
        assert!(!cleaned.contains('\u{fe0f}'));

        let unknown = sanitize_text("texto \u{1f680} raro \u{e000}");
        assert_eq!(unknown, "texto  raro ");
    }

    #[test]
    fn plain_text_truncates_and_collapses() {
        let text = plain_text("**Hola**   mundo\n\nsegunda    línea", 14);
        assert!(text.chars().count() <= 14);
        assert!(text.starts_with("Hola mundo"));
        assert!(!text.contains("**"));
    }
}
