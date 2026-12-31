//! `ComicInfo.xml`: los datos que muchos `.cbz`/`.cbr` y carpetas ya traen.

use quick_xml::events::Event;

use super::models::ItemType;
use super::xml::{decode, entity, local_name, reader};

pub const FILE_NAME: &str = "ComicInfo.xml";
pub const MAX_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct ComicInfo {
    title: String,
    series: String,
    number: String,
    writer: String,
    /// `Yes`, `YesAndRightToLeft`, `No` o vacío.
    manga: String,
    /// `Genre` y `Tags` juntos.
    tags: String,
}

/// ¿Es el `ComicInfo.xml` de un archivo comprimido?
pub fn is_entry(name: &str) -> bool {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    base.eq_ignore_ascii_case(FILE_NAME)
}

impl ComicInfo {
    /// Lo que se pueda leer; un XML roto deja campos vacíos.
    pub fn parse(bytes: &[u8]) -> Self {
        let text = decode(bytes);
        let mut xml = reader(&text);
        let mut info = Self::default();
        let mut tag = String::new();
        let mut value = String::new();
        loop {
            match xml.read_event() {
                Ok(Event::Start(start)) => {
                    tag = local_name(start.name().as_ref());
                    value.clear();
                }
                Ok(Event::Text(text)) => value.push_str(&String::from_utf8_lossy(&text)),
                Ok(Event::CData(text)) => value.push_str(&String::from_utf8_lossy(&text)),
                Ok(Event::GeneralRef(reference)) => value.push_str(&entity(&reference)),
                Ok(Event::End(end)) if local_name(end.name().as_ref()) == tag => {
                    let value = value.trim();
                    match tag.as_str() {
                        "title" => info.title = value.to_owned(),
                        "series" => info.series = value.to_owned(),
                        "number" => info.number = value.to_owned(),
                        "writer" => info.writer = value.to_owned(),
                        "manga" => info.manga = value.to_owned(),
                        "genre" | "tags" => {
                            info.tags.push(',');
                            info.tags.push_str(&value.to_lowercase());
                        }
                        _ => {}
                    }
                    tag.clear();
                }
                Ok(Event::Eof) | Err(_) => break,
                _ => {}
            }
        }
        info
    }

    /// «Serie Número»; sin número, el título propio o la serie.
    pub fn title(&self) -> Option<String> {
        if !self.series.is_empty() && !self.number.is_empty() {
            return Some(format!("{} {}", self.series, self.number));
        }
        [&self.title, &self.series]
            .into_iter()
            .find(|name| !name.is_empty())
            .cloned()
    }

    pub fn author(&self) -> Option<String> {
        (!self.writer.is_empty()).then(|| self.writer.clone())
    }

    /// `None` si no lo dice: queda lo que se infiere del nombre.
    pub fn item_type(&self) -> Option<ItemType> {
        let tagged = |needle: &str| self.tags.contains(needle);
        if self.manga.eq_ignore_ascii_case("YesAndRightToLeft") {
            Some(ItemType::Manga)
        } else if tagged("manhwa") || tagged("webtoon") || tagged("long strip") {
            Some(ItemType::Manhwa)
        } else if self.manga.eq_ignore_ascii_case("Yes") || tagged("manga") {
            Some(ItemType::Manga)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_title_author_and_type() {
        let info = ComicInfo::parse(
            br#"<?xml version="1.0"?><ComicInfo><Title>El inicio</Title>
            <Series>Faro &amp; Niebla</Series><Number>3</Number><Writer>Ana Ruiz</Writer>
            <Manga>YesAndRightToLeft</Manga><Genre>Accion</Genre></ComicInfo>"#,
        );
        assert_eq!(info.title().as_deref(), Some("Faro & Niebla 3"));
        assert_eq!(info.author().as_deref(), Some("Ana Ruiz"));
        assert_eq!(info.item_type(), Some(ItemType::Manga));

        let strip =
            ComicInfo::parse(b"<ComicInfo><Tags>Webtoon</Tags><Manga>Yes</Manga></ComicInfo>");
        assert_eq!(strip.item_type(), Some(ItemType::Manhwa));
        assert_eq!(ComicInfo::parse(b"<<no es xml"), ComicInfo::default());
        assert!(is_entry("Tomo 1/comicinfo.XML"));
    }
}
