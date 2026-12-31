//! Versiones de un mismo capítulo (varios grupos de traducción) y orden de lectura.

use std::collections::{BTreeMap, BTreeSet};

use crate::repos::suwayomi::Chapter;

/// Grupo de un capítulo; vacío cuando la fuente no lo informa.
fn group_of(chapter: &Chapter) -> &str {
    chapter.scanlator.as_deref().map_or("", str::trim)
}

/// Número válido del capítulo (Suwayomi usa -1 para «sin número»).
fn number_of(chapter: &Chapter) -> Option<u32> {
    chapter
        .chapter_number
        .filter(|number| number.is_finite() && *number >= 0.0)
        .map(f32::to_bits)
}

/// Identifica un capítulo sin importar el grupo que lo subió.
pub fn chapter_key(chapter: &Chapter) -> String {
    match number_of(chapter) {
        Some(bits) => format!("n:{}", f32::from_bits(bits)),
        None => format!("id:{}", chapter.id),
    }
}

pub fn chapter_keys(chapters: &[Chapter]) -> BTreeSet<String> {
    chapters.iter().map(chapter_key).collect()
}

/// Grupos de la serie, el que más capítulos tiene primero.
pub fn groups(chapters: &[Chapter]) -> Vec<String> {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for chapter in chapters {
        *counts.entry(group_of(chapter)).or_default() += 1;
    }
    let mut groups: Vec<(&str, usize)> = counts.into_iter().collect();
    groups.sort_by(|left, right| right.1.cmp(&left.1).then(left.0.cmp(right.0)));
    groups
        .into_iter()
        .map(|(name, _)| name.to_owned())
        .collect()
}

/// Todas las versiones de un capítulo.
pub fn version_ids(chapters: &[Chapter], chapter: &Chapter) -> Vec<i64> {
    let key = chapter_key(chapter);
    chapters
        .iter()
        .filter(|other| chapter_key(other) == key)
        .map(|other| other.id)
        .collect()
}

/// Orden de lectura (más antiguo → más reciente) con una sola versión de cada
/// número: la de `keep`, si no la del grupo elegido, si no la del grupo con más
/// capítulos. Los capítulos sin número quedan todos.
///
/// Suwayomi asigna `sourceOrder` creciente desde el primer capítulo.
pub fn ordered_chapters(
    chapters: &[Chapter],
    preferred: Option<&str>,
    keep: Option<i64>,
) -> Vec<Chapter> {
    let ranking = groups(chapters);
    let rank = |chapter: &Chapter| {
        let group = group_of(chapter);
        (
            keep != Some(chapter.id),
            preferred != Some(group),
            ranking.iter().position(|name| name == group),
        )
    };
    // Gana un grupo por número: si repite el número, se conservan sus entradas.
    let mut winners: BTreeMap<u32, &Chapter> = BTreeMap::new();
    for chapter in chapters {
        if let Some(number) = number_of(chapter) {
            let winner = winners.entry(number).or_insert(chapter);
            if rank(chapter) < rank(winner) {
                *winner = chapter;
            }
        }
    }
    let mut ordered: Vec<Chapter> = chapters
        .iter()
        .filter(|chapter| {
            number_of(chapter).is_none_or(|number| group_of(winners[&number]) == group_of(chapter))
        })
        .cloned()
        .collect();
    ordered.sort_by(|left, right| {
        left.source_order
            .cmp(&right.source_order)
            .then_with(|| {
                left.chapter_number
                    .unwrap_or(f32::MAX)
                    .total_cmp(&right.chapter_number.unwrap_or(f32::MAX))
            })
            .then_with(|| left.id.cmp(&right.id))
    });
    ordered
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chapter(id: i64, number: f32, group: &str) -> Chapter {
        Chapter {
            id,
            name: String::new(),
            chapter_number: Some(number),
            scanlator: Some(group.to_owned()),
            page_count: 0,
            source_order: number.max(0.0) as i32,
            is_downloaded: false,
            upload_date: None,
        }
    }

    fn ids(chapters: &[Chapter]) -> Vec<i64> {
        chapters.iter().map(|chapter| chapter.id).collect()
    }

    #[test]
    fn keeps_one_version_per_number() {
        let all = [
            chapter(1, 1.0, "A"),
            chapter(2, 1.0, "B"),
            chapter(3, 2.0, "A"),
            chapter(4, 3.0, "B"),
            chapter(5, 4.0, "A"),
            chapter(6, -1.0, "A"),
            chapter(7, -1.0, "B"),
        ];
        assert_eq!(groups(&all), ["A", "B"]);
        assert_eq!(ids(&ordered_chapters(&all, None, None)), [6, 7, 1, 3, 4, 5]);
        // El grupo elegido gana; donde no tiene el capítulo se usa otro.
        assert_eq!(
            ids(&ordered_chapters(&all, Some("B"), None)),
            [6, 7, 2, 3, 4, 5]
        );
        // El capítulo que se está leyendo no se reemplaza.
        assert_eq!(
            ids(&ordered_chapters(&all, None, Some(2))),
            [6, 7, 2, 3, 4, 5]
        );
        assert_eq!(version_ids(&all, &all[0]), [1, 2]);
        assert_eq!(chapter_keys(&all).len(), 6);
    }

    #[test]
    fn sorts_in_reading_order() {
        let all = [
            chapter(30, 3.0, "A"),
            chapter(10, 1.0, "A"),
            chapter(20, 2.0, "A"),
        ];
        assert_eq!(ids(&ordered_chapters(&all, None, None)), [10, 20, 30]);
    }

    #[test]
    fn repeated_numbers_of_one_group_survive() {
        let all = [chapter(1, 1.0, "A"), chapter(2, 1.0, "A")];
        assert_eq!(ids(&ordered_chapters(&all, None, None)), [1, 2]);
    }
}
