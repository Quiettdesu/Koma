//! Búsqueda, orden y filtro por categoría de la biblioteca.

use std::cmp::Reverse;
use std::collections::BTreeSet;

use crate::core::models::{
    ItemType, LibraryData, LibraryItem, RemoteBookmark, RemoteProgress, local_key, remote_key,
};
use crate::core::settings::LibrarySort;

/// Filtro rápido por clase de título.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub enum Kind {
    #[default]
    All,
    Comics,
    Books,
}

impl Kind {
    pub fn keeps(self, item: &LibraryItem) -> bool {
        match self {
            Kind::All => true,
            Kind::Comics => item.item_type != ItemType::Book,
            Kind::Books => item.item_type == ItemType::Book,
        }
    }
}

/// Qué mostrar de la biblioteca.
pub struct Shelf<'a> {
    pub query: &'a str,
    pub category: Option<&'a str>,
    pub sort: LibrarySort,
}

impl Shelf<'_> {
    fn keeps(&self, title: &str, key: &str, data: &LibraryData) -> bool {
        fold(title).contains(&fold(self.query.trim()))
            && self.category.is_none_or(|name| {
                data.categories
                    .get(name)
                    .is_some_and(|keys| keys.contains(key))
            })
    }

    pub fn local<'a>(&self, data: &'a LibraryData) -> Vec<&'a LibraryItem> {
        let mut shown: Vec<_> = data
            .items
            .iter()
            .filter(|item| {
                let author = item.author.as_deref().unwrap_or_default();
                let text = format!("{} {author}", item.title);
                self.keeps(&text, &local_key(&item.id), data)
            })
            .collect();
        match self.sort {
            LibrarySort::Default => {}
            LibrarySort::Title => {
                shown.sort_by(|a, b| natord::compare(&fold(&a.title), &fold(&b.title)))
            }
            LibrarySort::Recent => shown.sort_by_key(|item| Reverse(item.opened_at)),
        }
        shown
    }

    /// El orden por defecto pone primero las series con capítulos nuevos.
    pub fn followed<'a>(
        &self,
        data: &'a LibraryData,
        new_of: impl Fn(&RemoteBookmark) -> usize,
    ) -> Vec<&'a RemoteBookmark> {
        let mut shown: Vec<_> = data
            .remote_bookmarks
            .iter()
            .filter(|b| self.keeps(&b.title, &remote_key(&b.server, b.manga_id), data))
            .collect();
        match self.sort {
            LibrarySort::Default => {
                shown.sort_by_key(|b| (new_of(b) == 0, Reverse(b.updated_at)));
            }
            LibrarySort::Title => {
                shown.sort_by(|a, b| natord::compare(&fold(&a.title), &fold(&b.title)))
            }
            LibrarySort::Recent => shown.sort_by_key(|b| {
                Reverse(
                    data.latest_progress_for_manga(&b.server, b.manga_id)
                        .map(|progress| progress.updated_at),
                )
            }),
        }
        shown
    }
}

/// Una tarjeta de «Manhwa / Manga».
#[derive(Clone, Copy)]
pub enum Comic<'a> {
    /// Serie leída en Suwayomi, con su capítulo más reciente.
    Series(&'a RemoteProgress),
    File(&'a LibraryItem),
}

impl Shelf<'_> {
    /// Junta las series leídas en Suwayomi con `files`, que ya vienen
    /// filtrados y ordenados por [`Self::local`].
    pub fn comics<'a>(&self, data: &'a LibraryData, files: Vec<&'a LibraryItem>) -> Vec<Comic<'a>> {
        let mut series = data.remote_history();
        series.retain(|p| self.keeps(p.series_title(), &remote_key(&p.server, p.manga_id), data));
        series.sort_by_key(|p| Reverse(p.updated_at));
        let mut shown: Vec<_> = series.into_iter().map(Comic::Series).collect();
        shown.extend(files.into_iter().map(Comic::File));
        match self.sort {
            LibrarySort::Default => {}
            LibrarySort::Title => shown.sort_by_cached_key(|comic| match comic {
                Comic::Series(p) => fold(p.series_title()),
                Comic::File(item) => fold(&item.title),
            }),
            LibrarySort::Recent => shown.sort_by_key(|comic| {
                Reverse(match comic {
                    Comic::Series(p) => Some(p.updated_at),
                    Comic::File(item) => item.opened_at,
                })
            }),
        }
        shown
    }
}

/// Minúsculas sin acentos, para que «dragon» encuentre «Dragón».
fn fold(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'ä' | 'â' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            'ñ' => 'n',
            other => other,
        })
        .collect()
}

/// Nombres de las categorías que contienen alguna de estas claves.
pub fn categories_of(data: &LibraryData, key: &str) -> BTreeSet<String> {
    data.categories
        .iter()
        .filter(|(_, keys)| keys.contains(key))
        .map(|(name, _)| name.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use chrono::Utc;

    use super::*;
    use crate::core::models::ItemType;

    fn item(id: &str, title: &str) -> LibraryItem {
        LibraryItem {
            id: id.into(),
            title: title.into(),
            path: format!("/m/{title}"),
            item_type: ItemType::Manga,
            last_chapter: None,
            last_page: 0,
            total_pages: 1,
            updated_at: Utc::now(),
            opened_at: None,
            author: None,
            chapter_permille: 0,
            stamp: None,
        }
    }

    #[test]
    fn searches_sorts_and_filters_by_category() {
        let mut data = LibraryData {
            items: vec![
                item("1", "Tomo 10"),
                item("2", "Dragón"),
                item("3", "Tomo 2"),
            ],
            ..Default::default()
        };
        let mut shelf = Shelf {
            query: "",
            category: None,
            sort: LibrarySort::Title,
        };
        let ids = |shown: Vec<&LibraryItem>| shown.iter().map(|i| i.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(shelf.local(&data)), ["2", "3", "1"]);
        shelf.query = "dragon";
        assert_eq!(ids(shelf.local(&data)), ["2"]);

        shelf.query = "";
        assert!(data.set_category("Leyendo", &[local_key("3")], true));
        shelf.category = Some("Leyendo");
        assert_eq!(ids(shelf.local(&data)), ["3"]);
        assert!(categories_of(&data, &local_key("3")).contains("Leyendo"));
        assert!(data.remove_category("Leyendo"));
        assert!(ids(shelf.local(&data)).is_empty());
    }

    #[test]
    fn a_series_read_in_suwayomi_gets_one_card_with_its_latest_chapter() {
        let mut data = LibraryData {
            items: vec![item("a", "Berserk")],
            ..LibraryData::default()
        };
        data.set_remote_progress("s", 1, 7, "Solo Leveling — Cap. 1", 0, 10);
        data.set_remote_progress("s", 2, 7, "Solo Leveling — Cap. 2", 3, 10);
        let shelf = |query, sort| Shelf {
            query,
            category: None,
            sort,
        };
        let names = |query, sort| -> Vec<String> {
            let shelf = shelf(query, sort);
            let files = shelf.local(&data);
            shelf
                .comics(&data, files)
                .iter()
                .map(|comic| match comic {
                    Comic::Series(p) => format!("{} / {}", p.series_title(), p.chapter_name()),
                    Comic::File(item) => item.title.clone(),
                })
                .collect()
        };
        assert_eq!(
            names("", LibrarySort::Default),
            ["Solo Leveling / Cap. 2", "Berserk"]
        );
        assert_eq!(
            names("", LibrarySort::Title),
            ["Berserk", "Solo Leveling / Cap. 2"]
        );
        assert_eq!(
            names("solo", LibrarySort::Default),
            ["Solo Leveling / Cap. 2"]
        );
    }
}
