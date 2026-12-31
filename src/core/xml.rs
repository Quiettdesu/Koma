//! Lectura tolerante de XML para EPUB y OPDS, sobre `quick-xml`.

use quick_xml::Reader;
use quick_xml::escape::{resolve_html5_entity, unescape_with};
use quick_xml::events::{BytesRef, BytesStart};

/// Bytes a texto: UTF-8, UTF-16 con BOM o Latin-1 declarado.
pub fn decode(bytes: &[u8]) -> String {
    let utf16 = |read: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| read(*pair))
            .collect();
        String::from_utf16_lossy(&units)
    };
    match bytes {
        [0xff, 0xfe, ..] => return utf16(u16::from_le_bytes),
        [0xfe, 0xff, ..] => return utf16(u16::from_be_bytes),
        _ => {}
    }
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_owned(),
        Err(_) => {
            let head = String::from_utf8_lossy(&bytes[..bytes.len().min(200)]).to_lowercase();
            if head.contains("iso-8859-1") || head.contains("windows-1252") {
                bytes.iter().map(|byte| char::from(*byte)).collect()
            } else {
                String::from_utf8_lossy(bytes).into_owned()
            }
        }
    }
}

/// Lector que no se corta por HTML descuidado (cierres faltantes, `&` sueltos).
/// `<x/>` llega siempre como apertura y cierre.
pub fn reader(text: &str) -> Reader<&[u8]> {
    let mut reader = Reader::from_str(text);
    let config = reader.config_mut();
    config.allow_dangling_amp = true;
    config.allow_unmatched_ends = true;
    config.check_end_names = false;
    config.expand_empty_elements = true;
    reader
}

/// Nombre sin prefijo de espacio de nombres, en minúsculas.
pub fn local_name(name: &[u8]) -> String {
    let local = name.rsplit(|byte| *byte == b':').next().unwrap_or(name);
    String::from_utf8_lossy(local).to_ascii_lowercase()
}

/// Atributo por nombre local, con entidades resueltas.
pub fn attr(tag: &BytesStart, name: &str) -> Option<String> {
    tag.html_attributes()
        .with_checks(false)
        .flatten()
        .find(|attribute| local_name(attribute.key.as_ref()) == name)
        .map(|attribute| {
            let raw = String::from_utf8_lossy(&attribute.value).into_owned();
            unescape_with(&raw, resolve_html5_entity)
                .map(|text| text.into_owned())
                .unwrap_or(raw)
        })
}

/// Texto de una entidad (`&nbsp;`, `&#8212;`); si no se conoce, queda literal.
pub fn entity(reference: &BytesRef) -> String {
    if let Ok(Some(ch)) = reference.resolve_char_ref() {
        return ch.to_string();
    }
    let name = reference.decode().unwrap_or_default();
    match resolve_html5_entity(&name) {
        Some(text) => text.to_owned(),
        None => format!("&{name};"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_common_encodings() {
        assert_eq!(decode("\u{feff}año".as_bytes()), "año");
        assert_eq!(decode(b"\xff\xfea\0\xf1\0o\0"), "año");
        assert_eq!(
            decode(b"<?xml version='1.0' encoding='ISO-8859-1'?>a\xf1o"),
            "<?xml version='1.0' encoding='ISO-8859-1'?>año"
        );
    }
}
