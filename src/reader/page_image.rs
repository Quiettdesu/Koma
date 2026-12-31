//! Trabajo sobre los píxeles de una página, siempre fuera del hilo de interfaz.

use std::ops::Range;

use eframe::egui::{ColorImage, Pos2, Rect, pos2};
use image::RgbaImage;
use image::imageops::FilterType;

use crate::reader::cache::PAGE_TILE_HEIGHT;

/// Página entera en coordenadas de textura.
pub const FULL_PAGE: Rect = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));

/// Parte máxima que se recorta de cada lado.
const MAX_CROP: f32 = 0.25;
/// Aire que se deja entre el dibujo y el corte.
const CROP_MARGIN: f32 = 0.01;
/// Muestras por línea: alcanza para ver un trazo sin leer cada píxel.
const SAMPLES: usize = 800;

/// Página decodificada y lista para subir a la GPU.
#[derive(Debug)]
pub struct PageImage {
    pub tiles: PageTiles,
    /// Zona con contenido, sin los bordes lisos (0..1).
    pub content: Rect,
    pub inverted: bool,
    /// Ancho pedido si se redujo o se dibujó a medida; `None` si es el original.
    pub target: Option<u32>,
}

impl PageImage {
    pub fn new(mut image: RgbaImage, inverted: bool, target: Option<u32>, max_side: usize) -> Self {
        let content = content_rect(&image);
        if inverted {
            invert_lightness(&mut image);
        }
        Self {
            tiles: PageTiles::new(image, max_side),
            content,
            inverted,
            target,
        }
    }
}

/// Recortes listos para subir como texturas, en el orden en que van.
#[derive(Debug)]
pub struct PageTiles {
    pub width: usize,
    pub height: usize,
    pub tiles: Vec<ColorImage>,
}

impl PageTiles {
    /// Reduce al ancho máximo de textura y corta las tiras altas.
    pub fn new(image: RgbaImage, max_side: usize) -> Self {
        let max_side = max_side.max(1);
        let image = fit_within_texture_side(image, max_side);
        let (width, height) = (image.width() as usize, image.height() as usize);
        let tile_height = PAGE_TILE_HEIGHT.min(max_side);
        let tiles = if width == 0 {
            Vec::new()
        } else {
            image
                .as_raw()
                .chunks(width * tile_height * 4)
                .map(|rows| {
                    ColorImage::from_rgba_unmultiplied([width, rows.len() / width / 4], rows)
                })
                .collect()
        };
        Self {
            width,
            height,
            tiles,
        }
    }
}

fn fit_within_texture_side(image: RgbaImage, max_side: usize) -> RgbaImage {
    if image.width() as usize <= max_side {
        return image;
    }

    let new_width = max_side as u32;
    let new_height = ((u64::from(image.height()) * u64::from(new_width)) / u64::from(image.width()))
        .max(1) as u32;
    image::imageops::resize(
        &image,
        new_width,
        new_height,
        image::imageops::FilterType::Triangle,
    )
}

/// Reduce una imagen que sea más de 1,5 veces más ancha que lo que se ve.
pub fn fit_to_width(image: RgbaImage, width: u32) -> (RgbaImage, Option<u32>) {
    let (w, h) = image.dimensions();
    if u64::from(w) * 2 <= u64::from(width) * 3 {
        return (image, None);
    }
    let height = (u64::from(h) * u64::from(width) / u64::from(w)).max(1) as u32;
    let small = image::imageops::resize(&image, width, height, FilterType::Triangle);
    (small, Some(width))
}

/// Invierte claros y oscuros conservando el tono: el papel queda negro y un
/// rojo sigue siendo rojo.
fn invert_lightness(image: &mut RgbaImage) {
    for pixel in image.pixels_mut() {
        let [r, g, b, _] = pixel.0;
        let sum = r.max(g).max(b) as i16 + r.min(g).min(b) as i16;
        for channel in &mut pixel.0[..3] {
            *channel = (*channel as i16 + 255 - sum) as u8;
        }
    }
}

/// Zona de la página que queda al quitar los bordes lisos blancos o negros.
fn content_rect(image: &RgbaImage) -> Rect {
    let (width, height) = image.dimensions();
    if width < 16 || height < 16 {
        return FULL_PAGE;
    }
    let luma = |x: u32, y: u32| {
        let [r, g, b, _] = image.get_pixel(x, y).0;
        (r as i32 * 299 + g as i32 * 587 + b as i32 * 114) / 1000
    };
    let top = blank_lines(height, 0..width, |i, x| luma(x, i));
    let bottom = blank_lines(height, 0..width, |i, x| luma(x, height - 1 - i));
    // Las columnas se miran sin los bordes de arriba y abajo, que pueden ser
    // de otro color.
    let rows = top..height - bottom;
    let left = blank_lines(width, rows.clone(), luma);
    let right = blank_lines(width, rows, |i, y| luma(width - 1 - i, y));

    let limit = |length: u32| (length as f32 * MAX_CROP) as u32;
    if top == limit(height)
        && bottom == limit(height)
        && left == limit(width)
        && right == limit(width)
    {
        return FULL_PAGE; // Página en blanco: no hay nada que encuadrar.
    }
    let side = |blank: u32, length: u32| (blank as f32 / length as f32 - CROP_MARGIN).max(0.0);
    Rect::from_min_max(
        pos2(side(left, width), side(top, height)),
        pos2(1.0 - side(right, width), 1.0 - side(bottom, height)),
    )
}

/// Líneas lisas seguidas desde un borde. `luma(i, at)` da el brillo del punto
/// `at` de la línea que está a `i` píxeles de ese borde.
fn blank_lines(length: u32, across: Range<u32>, luma: impl Fn(u32, u32) -> i32) -> u32 {
    let step = (across.len() / SAMPLES).max(1);
    let points = across.step_by(step);
    let samples = points.len();
    let paper = points.clone().map(|at| luma(0, at)).sum::<i32>() / samples as i32;
    if (51..200).contains(&paper) {
        return 0; // Ni papel ni negro: el dibujo llega hasta el borde.
    }
    let limit = (length as f32 * MAX_CROP) as u32;
    (0..limit)
        .find(|&i| {
            let marks = points
                .clone()
                .filter(|&at| (luma(i, at) - paper).abs() > 40)
                .count();
            // Hasta un 0,5 % de motas de escaneo no cuentan como dibujo.
            marks * 200 > samples
        })
        .unwrap_or(limit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    fn page(border: u8, art: Range<u32>) -> RgbaImage {
        RgbaImage::from_fn(200, 400, |x, y| {
            if art.contains(&x) && (40..360).contains(&y) {
                Rgba([if (x + y) % 2 == 0 { 30 } else { 220 }, 90, 120, 255])
            } else {
                Rgba([border, border, border, 255])
            }
        })
    }

    fn close(rect: Rect, expected: [f32; 4]) {
        let found = [rect.min.x, rect.min.y, rect.max.x, rect.max.y];
        for (a, b) in found.iter().zip(expected) {
            assert!((a - b).abs() < 0.006, "{found:?} != {expected:?}");
        }
    }

    #[test]
    fn plain_borders_are_found_and_art_is_never_cut() {
        for border in [255, 0] {
            close(
                content_rect(&page(border, 20..170)),
                [0.09, 0.09, 0.86, 0.91],
            );
        }
        // El dibujo llega a los costados: solo se recorta arriba y abajo.
        close(content_rect(&page(255, 0..200)), [0.0, 0.09, 1.0, 0.91]);
        // Un borde de color no es papel.
        assert_eq!(content_rect(&page(120, 20..170)), FULL_PAGE);
        // Página en blanco e imagen diminuta: enteras.
        assert_eq!(content_rect(&page(255, 0..0)), FULL_PAGE);
        assert_eq!(content_rect(&RgbaImage::new(4, 4)), FULL_PAGE);
    }

    #[test]
    fn isolated_specks_do_not_stop_the_crop() {
        let mut image = page(255, 20..170);
        image.put_pixel(100, 5, Rgba([0, 0, 0, 255]));
        close(content_rect(&image), [0.09, 0.09, 0.86, 0.91]);
    }

    #[test]
    fn inverting_swaps_lightness_and_keeps_the_hue() {
        let mut image = RgbaImage::new(4, 1);
        for (x, color) in [[255, 255, 255], [0, 0, 0], [255, 0, 0], [200, 40, 40]]
            .into_iter()
            .enumerate()
        {
            image.put_pixel(x as u32, 0, Rgba([color[0], color[1], color[2], 255]));
        }
        invert_lightness(&mut image);
        assert_eq!(image.get_pixel(0, 0).0, [0, 0, 0, 255]);
        assert_eq!(image.get_pixel(1, 0).0, [255, 255, 255, 255]);
        assert_eq!(image.get_pixel(2, 0).0, [255, 0, 0, 255]);
        assert_eq!(image.get_pixel(3, 0).0, [215, 55, 55, 255]);
    }
}
