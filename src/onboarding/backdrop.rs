//! Fondo de viñetas de la primera apertura: diez celdas alrededor de la caja
//! central que cambian de forma en cada paso y reaccionan al mouse. Solo pide
//! otro cuadro mientras algo se mueve.

use eframe::egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, Vec2, pos2, vec2};

use crate::ui::Palette;
use crate::ui::theme::lerp_color;

#[derive(Default)]
pub struct Backdrop {
    mouse: Option<Pos2>,
    pull: f32,
    quad: Option<([f32; 8], Vec2)>,
    hot: [f32; 10],
    lit: [Option<f32>; 10],
}

pub struct Scene {
    /// Cambia la forma de la viñeta central.
    pub shape: usize,
    /// Tamaño de la caja de contenido.
    pub size: Vec2,
    /// Celdas pintadas con el acento.
    pub lit: &'static [usize],
    pub mouse: Option<Pos2>,
    /// Segundos desde que empezó la entrada.
    pub age: f32,
    pub dt: f32,
    pub still: bool,
}

/// Acerca `from` a `to`; marca `busy` mientras no llegó.
fn ease(from: f32, to: f32, ms: f32, done: f32, dt: f32, still: bool, busy: &mut bool) -> f32 {
    if still {
        return to;
    }
    let value = from + (to - from) * (1.0 - (-dt * 1000.0 / ms).exp());
    if (value - to).abs() < done {
        return to;
    }
    *busy = true;
    value
}

/// Normales hacia adentro de un polígono convexo en sentido horario.
fn normals(p: &[Pos2]) -> Vec<Vec2> {
    (0..p.len())
        .map(|i| {
            let edge = p[(i + 1) % p.len()] - p[i];
            vec2(-edge.y, edge.x) / edge.length().max(1.0)
        })
        .collect()
}

fn inset(p: &[Pos2], gap: f32) -> Vec<Pos2> {
    let n = normals(p);
    (0..p.len())
        .map(|i| {
            let (a, b) = (n[(i + p.len() - 1) % p.len()], n[i]);
            p[i] + (a + b) * (gap / (1.0 + a.dot(b)).max(0.05))
        })
        .collect()
}

fn inside(p: &[Pos2], n: &[Vec2], at: Pos2) -> bool {
    p.iter().zip(n).all(|(v, n)| (at - *v).dot(*n) >= 0.0)
}

/// Recorta el segmento `a`-`b` al polígono convexo.
fn clip(p: &[Pos2], n: &[Vec2], a: Pos2, b: Pos2) -> Option<[Pos2; 2]> {
    let (mut t0, mut t1) = (0.0_f32, 1.0_f32);
    for (v, n) in p.iter().zip(n) {
        let (d0, d1) = ((a - *v).dot(*n), (b - *v).dot(*n));
        if d0 < 0.0 && d1 < 0.0 {
            return None;
        }
        if d0 < 0.0 {
            t0 = t0.max(d0 / (d0 - d1));
        } else if d1 < 0.0 {
            t1 = t1.min(d0 / (d0 - d1));
        }
    }
    (t0 < t1).then(|| [a.lerp(b, t0), a.lerp(b, t1)])
}

impl Backdrop {
    /// Pinta sobre `rect` y devuelve `true` si falta animar.
    pub fn paint(
        &mut self,
        painter: &Painter,
        rect: Rect,
        palette: &Palette,
        scene: &Scene,
    ) -> bool {
        let Scene {
            shape,
            size,
            lit,
            mouse,
            age,
            dt,
            still,
        } = *scene;
        let mut busy = false;
        let (width, height) = (rect.width(), rect.height());
        let origin = rect.min.to_vec2();
        let target = mouse.filter(|_| !still).map(|m| m - origin);

        self.pull = ease(
            self.pull,
            f32::from(u8::from(target.is_some())),
            160.0,
            0.004,
            dt,
            still,
            &mut busy,
        );
        if let Some(to) = target {
            let from = self.mouse.unwrap_or(to);
            self.mouse = Some(pos2(
                ease(from.x, to.x, 90.0, 0.2, dt, still, &mut busy),
                ease(from.y, to.y, 90.0, 0.2, dt, still, &mut busy),
            ));
        }
        let pull = self.pull;
        let m = self.mouse.unwrap_or(pos2(width * 0.8, height * 0.3));

        // Viñeta central.
        let w = size.x.min(width - 48.0);
        let h = size.y.min(height - 72.0);
        let (l, t) = ((width - w) / 2.0, (height - h) / 2.0);
        let k = (l.min(t) / 60.0).clamp(1.0, 2.2);
        const SHAPES: [[f32; 8]; 3] = [
            [20.0, 30.0, 8.0, 10.0, 22.0, 30.0, 10.0, 8.0],
            [8.0, 10.0, 22.0, 32.0, 8.0, 10.0, 20.0, 26.0],
            [22.0, 14.0, 10.0, 30.0, 20.0, 12.0, 8.0, 32.0],
        ];
        let o = SHAPES[shape % 3].map(|v| v * k);
        let goal = [
            l - o[0],
            t - o[1],
            l + w + o[2],
            t - o[3],
            l + w + o[4],
            t + h + o[5],
            l - o[6],
            t + h + o[7],
        ];
        let mut q = match self.quad {
            Some((q, for_size)) if for_size == rect.size() => q,
            _ => goal,
        };
        for (value, goal) in q.iter_mut().zip(goal) {
            *value = ease(*value, goal, 130.0, 0.3, dt, still, &mut busy);
        }
        self.quad = Some((q, rect.size()));
        let [a, b, c, d] = [
            pos2(q[0], q[1]),
            pos2(q[2], q[3]),
            pos2(q[4], q[5]),
            pos2(q[6], q[7]),
        ];

        let e = 14.0;
        let at_x = |p: Pos2, r: Pos2, x: f32| p.lerp(r, (x - p.x) / (r.x - p.x));
        let at_y = |p: Pos2, r: Pos2, y: f32| p.lerp(r, (y - p.y) / (r.y - p.y));
        let up = at_y(d, a, -e);
        let right = at_x(a, b, width + e);
        let down = at_y(b, c, height + e);
        let left = at_x(c, d, -e);
        let bands: [([Pos2; 4], &[f32]); 4] = [
            ([up, pos2(width + e, -e), right, a], &[0.4, 0.72]),
            ([right, pos2(width + e, height + e), down, b], &[0.46]),
            ([down, pos2(-e, height + e), left, c], &[0.34, 0.68]),
            ([left, pos2(-e, -e), up, d], &[0.52]),
        ];
        let mut cells = Vec::with_capacity(10);
        for (p, cuts) in bands {
            let edges: Vec<f32> = [&[0.0], cuts, &[1.0]].concat();
            let slant = |i: usize| {
                if i == 0 || i == edges.len() - 1 {
                    0.0
                } else if i % 2 == 1 {
                    0.035
                } else {
                    -0.035
                }
            };
            for i in 0..edges.len() - 1 {
                cells.push([
                    p[0].lerp(p[1], edges[i] - slant(i)),
                    p[0].lerp(p[1], edges[i + 1] - slant(i + 1)),
                    p[3].lerp(p[2], edges[i + 1] + slant(i + 1)),
                    p[3].lerp(p[2], edges[i] + slant(i)),
                ]);
            }
        }

        let shift = |p: &[Pos2]| p.iter().map(|v| *v + origin).collect::<Vec<_>>();
        painter.rect_filled(rect, 0.0, palette.panel_bg);
        busy |= !still && age < 1.5;

        for (i, cell) in cells.iter().enumerate() {
            let p = inset(cell, 5.0);
            let center = (p.iter().fold(Vec2::ZERO, |sum, v| sum + v.to_vec2()) / 4.0).to_pos2();
            // Entrada: cada viñeta se abre desde su centro.
            let grown = if still {
                1.0
            } else {
                ((age - 0.1 - ((i * 7) % 10) as f32 * 0.06) / 0.6).clamp(0.0, 1.0)
            };
            let grow = 1.0 - (1.0 - grown).powi(3);
            if grow <= 0.0 {
                continue;
            }
            let p: Vec<Pos2> = p
                .iter()
                .map(|v| {
                    let away = *v - m;
                    let dist = away.length().max(1.0);
                    let push = (1.0 - dist / 340.0).max(0.0).powi(2) * 26.0 * pull;
                    center + (*v + away / dist * push - center) * grow
                })
                .collect();
            let n = normals(&p);
            let near = pull * (1.0 - center.distance(m) / 460.0).max(0.0);
            let over = target.is_some() && inside(&p, &n, m);
            self.hot[i] = ease(
                self.hot[i],
                f32::from(u8::from(over)),
                90.0,
                0.01,
                dt,
                still,
                &mut busy,
            );
            let lit_goal = f32::from(u8::from(lit.contains(&i)));
            let shine = ease(
                self.lit[i].unwrap_or(lit_goal),
                lit_goal,
                120.0,
                0.01,
                dt,
                still,
                &mut busy,
            );
            self.lit[i] = Some(shine);
            let hot = self.hot[i];

            let base = lerp_color(palette.card_bg, palette.selected, near * 0.7);
            let fill = lerp_color(
                lerp_color(base, palette.accent, hot * 0.16),
                palette.accent,
                shine,
            );
            painter.add(Shape::convex_polygon(shift(&p), fill, Stroke::NONE));

            let ink = lerp_color(palette.text, palette.on_accent, shine);
            let idle = 0.07 + near * 0.16 + hot * 0.16;
            let alpha = idle + (0.22 + hot * 0.2 - idle) * shine;
            let tone: Color32 = ink.gamma_multiply(alpha);
            pattern(
                painter,
                &p,
                &n,
                i,
                center.lerp(m, pull),
                origin,
                rect.size(),
                tone,
            );
        }

        let middle = [a, b, c, d];
        painter.add(Shape::convex_polygon(
            shift(&inset(&middle, -2.0)),
            palette.panel_bg,
            Stroke::NONE,
        ));
        painter.add(Shape::closed_line(
            shift(&inset(&middle, 5.0)),
            Stroke::new(1.5, palette.text.gamma_multiply(0.2)),
        ));
        busy
    }
}

/// Trama de una viñeta: puntos, líneas de velocidad, ondas o líneas de foco.
#[allow(clippy::too_many_arguments)]
fn pattern(
    painter: &Painter,
    p: &[Pos2],
    n: &[Vec2],
    cell: usize,
    focus: Pos2,
    origin: Vec2,
    size: Vec2,
    tone: Color32,
) {
    let bounds = Rect::from_points(p);
    let (x0, x1, y0, y1) = (bounds.left(), bounds.right(), bounds.top(), bounds.bottom());
    let stroke = Stroke::new(1.25, tone);
    let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let mut lines = Vec::new();
    let mut seg = |a: Pos2, b: Pos2| {
        if let Some([a, b]) = clip(p, n, a, b) {
            lines.push(Shape::line_segment([a + origin, b + origin], stroke));
        }
    };
    // 0 foco, 1 puntos, 2 velocidad, 3 ondas.
    match [0, 1, 2, 3, 0, 1, 2, 3, 1, 0][cell % 10] {
        1 => {
            let mut y = y0;
            let mut row = 0;
            while y < y1 {
                let mut x = x0 + (row % 2) as f32 * 7.0;
                while x < x1 {
                    let grow = (y - y0) / (y1 - y0) * (0.45 + 0.55 * (x - x0) / (x1 - x0));
                    if inside(p, n, pos2(x, y)) {
                        lines.push(Shape::circle_filled(
                            pos2(x, y) + origin,
                            0.5 + 3.4 * grow,
                            tone,
                        ));
                    }
                    x += 14.0;
                }
                y += 11.0;
                row += 1;
            }
        }
        2 => {
            let mut y = y0 - 200.0;
            let mut j = 0;
            while y < y1 + 200.0 {
                let reach = mix(x0, x1, 0.45 + ((j * 53) % 55) as f32 / 100.0);
                seg(
                    pos2(x0 - 10.0, y + 60.0),
                    pos2(reach, y + 60.0 - (x1 - x0) * 0.12),
                );
                y += 7.0 + ((j * 37) % 11) as f32;
                j += 1;
            }
        }
        3 => {
            let center = pos2(mix(x0, x1, 0.5), y1 + 6.0);
            let mut r = 18.0;
            while r < bounds.size().length() * 0.8 {
                let arc = |i: usize| {
                    let angle = -std::f32::consts::PI * i as f32 / 20.0;
                    center + vec2(angle.cos(), angle.sin()) * r
                };
                for i in 0..20 {
                    seg(arc(i), arc(i + 1));
                }
                r += 16.0;
            }
        }
        _ => {
            // Las líneas de foco apuntan al mouse.
            let far = size.length();
            for j in 0..72 {
                let angle = j as f32 * 0.08727;
                let dir = vec2(angle.cos(), angle.sin());
                let near = 46.0 + ((j * 29) % 40) as f32;
                seg(focus + dir * near, focus + dir * far);
            }
        }
    }
    painter.extend(lines);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_segment_is_clipped_to_the_cell_and_still_motion_is_instant() {
        let square = [
            pos2(0.0, 0.0),
            pos2(10.0, 0.0),
            pos2(10.0, 10.0),
            pos2(0.0, 10.0),
        ];
        let n = normals(&square);
        assert!(inside(&square, &n, pos2(5.0, 5.0)));
        assert_eq!(
            clip(&square, &n, pos2(-5.0, 5.0), pos2(15.0, 5.0)),
            Some([pos2(0.0, 5.0), pos2(10.0, 5.0)])
        );
        assert_eq!(clip(&square, &n, pos2(-5.0, 20.0), pos2(15.0, 20.0)), None);

        let mut busy = false;
        assert_eq!(ease(0.0, 1.0, 90.0, 0.01, 0.016, true, &mut busy), 1.0);
        assert!(!busy);
    }
}
