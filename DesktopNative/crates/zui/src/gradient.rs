//! A fast path for gradient-filled rectangles, the commonest big fill (a page's ambient glow).
//!
//! tiny-skia runs every gradient pixel through its general pipeline: about 10 ns a pixel, so a
//! page-wide glow took 20–30 ms each time it was repainted (scrolling, covers arriving, the
//! accent fading). Here the same colours come from a table worked out once per fill, exactly
//! as tiny-skia works them out (stops interpolated unpremultiplied in float, then
//! premultiplied, then source-over and rounded), so the pixels match tiny-skia's to within one
//! step of 255 (`matches_tiny_skia` checks it).
//!
//! Only the simple, common case is taken: a plain rectangle on whole pixels, an axis-aligned
//! transform, source-over. Everything else returns `false` and goes through tiny-skia.

use tiny_skia::{Pixmap, Transform};

use crate::geom::{IRect, Rect};
use crate::paint::Fill;

/// Table entries across t = 0…1.
const STEPS: usize = 1024;

/// Fills [rect] (drawing coordinates, mapped by [to_target]) with [fill] at [alpha], inside
/// [clip] (target pixels). Returns false, having drawn nothing, if it isn't the simple case.
pub(crate) fn fill_rect(pixmap: &mut Pixmap, rect: &Rect, fill: &Fill, alpha: f32, to_target: &Transform, clip: IRect) -> bool {
    let t = to_target;
    if t.kx != 0.0 || t.ky != 0.0 || t.sx <= 0.0 || t.sy <= 0.0 {
        return false;
    }
    // The rectangle in target pixels: only on whole pixels (no anti-aliased edges to match).
    let (l, r) = (rect.x * t.sx + t.tx, rect.right() * t.sx + t.tx);
    let (top, b) = (rect.y * t.sy + t.ty, rect.bottom() * t.sy + t.ty);
    let whole = |v: f32| (v - v.round()).abs() < 1e-3;
    if !(whole(l) && whole(r) && whole(top) && whole(b)) {
        return false;
    }
    let (x0, y0, x1, y1) = (l.round() as i32, top.round() as i32, r.round() as i32, b.round() as i32);
    let area = IRect::new(x0, y0, x1 - x0, y1 - y0).intersect(&clip).intersect(&IRect::new(0, 0, pixmap.width() as i32, pixmap.height() as i32));
    if area.is_empty() {
        return true;
    }
    let Some(table) = Table::new(fill, alpha) else {
        return false;
    };
    // Pixel centres back in drawing coordinates: the row's first one, then a step per pixel.
    let (step, first_x) = (1.0 / t.sx, (area.x as f32 + 0.5 - t.tx) / t.sx);
    let to_local_y = |y: i32| (y as f32 + 0.5 - t.ty) / t.sy;
    let width = pixmap.width() as usize;
    let data = pixmap.data_mut();
    let rows = (area.y..area.bottom()).map(|y| (y, (y as usize * width + area.x as usize) * 4, area.w as usize * 4));
    match fill {
        Fill::Radial { center, radius, .. } => {
            let (inv, x0) = (1.0 / radius, first_x - center.x);
            for (y, start, len) in rows {
                let dy = to_local_y(y) - center.y;
                let dy2 = dy * dy;
                // t for eight pixels at a time (the square roots vectorise), then the blends.
                let (pixels, _) = data[start..start + len].as_chunks_mut::<4>();
                for (n, group) in pixels.chunks_mut(8).enumerate() {
                    let mut ts = [0.0f32; 8];
                    for (k, t) in ts.iter_mut().enumerate() {
                        let dx = x0 + (n * 8 + k) as f32 * step;
                        *t = (dx * dx + dy2).sqrt() * inv;
                    }
                    for (px, t) in group.iter_mut().zip(ts) {
                        table.blend(t, px);
                    }
                }
            }
        }
        Fill::Linear { from, to, .. } => {
            let (vx, vy) = (to.x - from.x, to.y - from.y);
            let len2 = vx * vx + vy * vy;
            if len2 <= 0.0 {
                return false;
            }
            let (ux, uy) = (vx / len2, vy / len2);
            let (x0, dx) = ((first_x - from.x) * ux, step * ux);
            for (y, start, len) in rows {
                let along_y = (to_local_y(y) - from.y) * uy + x0;
                let (pixels, _) = data[start..start + len].as_chunks_mut::<4>();
                for (i, px) in pixels.iter_mut().enumerate() {
                    table.blend(along_y + i as f32 * dx, px);
                }
            }
        }
        Fill::Solid(_) => return false,
    }
    true
}

/// Per step across t: the premultiplied colour in 16.16 fixed point (0…255 × 65536) and how
/// much of what's underneath stays (1 − alpha, × 65536). A blend is then integer
/// multiply-adds only: no float conversions per channel (they dominated at 1.5 GHz).
struct Table {
    colors: Box<[([u32; 4], u32); STEPS]>,
}

impl Table {
    /// The stops as tiny-skia's Gradient::new and push_stages lay them out; None if tiny-skia
    /// wouldn't draw a gradient (fewer than two stops, or no radius).
    fn new(fill: &Fill, alpha: f32) -> Option<Table> {
        let raw = match fill {
            Fill::Radial { radius, stops, .. } if *radius > 0.0 => stops,
            Fill::Linear { stops, .. } => stops,
            _ => return None,
        };
        if raw.len() < 2 {
            return None;
        }
        // Unpremultiplied colours as tiny-skia receives them (Color::mul_alpha, then 8 bits).
        let mut stops: Vec<(f32, [f32; 4])> = raw
            .iter()
            .map(|(at, c)| {
                let c = c.mul_alpha(alpha);
                (at.clamp(0.0, 1.0), [c.red(), c.green(), c.blue(), c.alpha()])
            })
            .collect();
        if stops[0].0 != 0.0 {
            stops.insert(0, (0.0, stops[0].1));
        }
        if stops[stops.len() - 1].0 != 1.0 {
            stops.push((1.0, stops[stops.len() - 1].1));
        }
        // Positions monotonic, the last pinned to 1.
        let mut prev = 0.0f32;
        let last = stops.len() - 1;
        for (i, stop) in stops.iter_mut().enumerate().skip(1) {
            let at = if i == last { 1.0 } else { stop.0.clamp(prev, 1.0) };
            stop.0 = at;
            prev = at;
        }
        let mut colors = Box::new([([0u32; 4], 0u32); STEPS]);
        for (i, slot) in colors.iter_mut().enumerate() {
            *slot = {
                let t = i as f32 / (STEPS - 1) as f32;
                // The last stop at or before t (a hard stop takes the later colour).
                let k = stops.iter().rposition(|s| s.0 <= t).unwrap_or(0).min(stops.len() - 2);
                let (t0, c0) = stops[k];
                let (t1, c1) = stops[k + 1];
                let f = if t1 > t0 { ((t - t0) / (t1 - t0)).clamp(0.0, 1.0) } else { 1.0 };
                let mut c = [0.0f32; 4];
                for ch in 0..4 {
                    c[ch] = c0[ch] + (c1[ch] - c0[ch]) * f;
                }
                // Premultiply (tiny-skia's Premultiply stage).
                let a = c[3].clamp(0.0, 1.0);
                let fixed = |v: f64| (v * 65536.0 + 0.5) as u32;
                let premultiplied = [c[0].clamp(0.0, 1.0) * a, c[1].clamp(0.0, 1.0) * a, c[2].clamp(0.0, 1.0) * a, a];
                (premultiplied.map(|v| fixed(v as f64 * 255.0)), fixed(1.0 - a as f64))
            };
        }
        Some(Table { colors })
    }

    /// Source-over of the colour at [t] (padded to 0…1) onto one premultiplied RGBA pixel:
    /// round(s + d × (1 − a)) in 16.16 fixed point. s ≤ a (premultiplied), so it never passes
    /// 255 × 65536 + ½, and fits in u32.
    #[inline(always)]
    fn blend(&self, t: f32, px: &mut [u8; 4]) {
        // `as usize` saturates: below 0 (and NaN) is 0.
        let i = ((t * (STEPS - 1) as f32 + 0.5) as usize).min(STEPS - 1);
        let ([r, g, b, a], keep) = self.colors[i];
        if a == 0 {
            return;
        }
        const HALF: u32 = 1 << 15;
        px[0] = ((r + px[0] as u32 * keep + HALF) >> 16) as u8;
        px[1] = ((g + px[1] as u32 * keep + HALF) >> 16) as u8;
        px[2] = ((b + px[2] as u32 * keep + HALF) >> 16) as u8;
        px[3] = ((a + px[3] as u32 * keep + HALF) >> 16) as u8;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::Color;
    use crate::geom::Point;
    use std::rc::Rc;

    /// The exact colour of one pixel (f64 all the way, rounded once): what both should give.
    fn exact(fill: &Fill, alpha: f32, t: &Transform, x: u32, y: u32, dst: [u8; 4]) -> [u8; 4] {
        let (px, py) = ((x as f64 + 0.5 - t.tx as f64) / t.sx as f64, (y as f64 + 0.5 - t.ty as f64) / t.sy as f64);
        let (at, stops) = match fill {
            Fill::Radial { center, radius, stops } => (((px - center.x as f64).powi(2) + (py - center.y as f64).powi(2)).sqrt() / *radius as f64, stops),
            Fill::Linear { from, to, stops } => {
                let (vx, vy) = ((to.x - from.x) as f64, (to.y - from.y) as f64);
                (((px - from.x as f64) * vx + (py - from.y as f64) * vy) / (vx * vx + vy * vy), stops)
            }
            Fill::Solid(_) => unreachable!(),
        };
        let at = at.clamp(0.0, 1.0);
        let k = stops.iter().rposition(|s| s.0 as f64 <= at).unwrap().min(stops.len() - 2);
        let (t0, c0) = (stops[k].0 as f64, stops[k].1.mul_alpha(alpha));
        let (t1, c1) = (stops[k + 1].0 as f64, stops[k + 1].1.mul_alpha(alpha));
        let f = if t1 > t0 { (at - t0) / (t1 - t0) } else { 1.0 };
        let ch = |c: Color| [c.r8(), c.g8(), c.b8(), c.a8()].map(|v| v as f64 / 255.0);
        let (a0, a1) = (ch(c0), ch(c1));
        let c: Vec<f64> = (0..4).map(|i| a0[i] + (a1[i] - a0[i]) * f).collect();
        let a = c[3];
        let src = [c[0] * a, c[1] * a, c[2] * a, a];
        let mut out = [0u8; 4];
        for i in 0..4 {
            out[i] = ((src[i] + dst[i] as f64 / 255.0 * (1.0 - a)) * 255.0).round() as u8;
        }
        out
    }

    /// The fast path against exact arithmetic (≤ 1 step) and against tiny-skia, whose 8-bit
    /// pipeline rounds twice (≤ 2 steps), on a busy background. Returns whether it was taken.
    fn compare(fill: &Fill, rect: Rect, alpha: f32, t: Transform) -> bool {
        let (w, h) = (300u32, 200u32);
        let mut base = Pixmap::new(w, h).unwrap();
        for (i, px) in base.pixels_mut().iter_mut().enumerate() {
            let v = (i * 37 % 251) as u8;
            *px = tiny_skia::PremultipliedColorU8::from_rgba(v / 2, v / 3, v / 4, v.max(128)).unwrap();
        }
        let mut ours = base.clone();
        let mut theirs = base.clone();
        let taken = fill_rect(&mut ours, &rect, fill, alpha, &t, IRect::new(0, 0, w as i32, h as i32));
        theirs.fill_rect(rect.to_skia().unwrap(), &fill.to_paint(alpha).unwrap(), t, None);
        let inside = IRect::new(0, 0, w as i32, h as i32).intersect(&IRect::new(
            (rect.x * t.sx + t.tx) as i32,
            (rect.y * t.sy + t.ty) as i32,
            (rect.w * t.sx) as i32,
            (rect.h * t.sy) as i32,
        ));
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                let (o, s, b) = (&ours.data()[i..i + 4], &theirs.data()[i..i + 4], &base.data()[i..i + 4]);
                let want = if (inside.x..inside.right()).contains(&(x as i32)) && (inside.y..inside.bottom()).contains(&(y as i32)) {
                    exact(fill, alpha, &t, x, y, [b[0], b[1], b[2], b[3]])
                } else {
                    [b[0], b[1], b[2], b[3]]
                };
                for c in 0..4 {
                    assert!(o[c].abs_diff(want[c]) <= 1, "{fill:?} {alpha} {t:?} at {x},{y}.{c}: {} vs exact {}", o[c], want[c]);
                    assert!(o[c].abs_diff(s[c]) <= 2, "{fill:?} {alpha} {t:?} at {x},{y}.{c}: {} vs tiny-skia {}", o[c], s[c]);
                }
            }
        }
        taken
    }

    #[test]
    fn matches_tiny_skia() {
        let accent = Color(0xFF_E0_40_80);
        let glow = Fill::Radial {
            center: Point::new(30.0, 4.0),
            radius: 280.0,
            stops: Rc::from(vec![(0.0, accent.with_alpha(0.4)), (0.5, accent.with_alpha(0.12)), (1.0, Color::TRANSPARENT)]),
        };
        let side =
            Fill::Radial { center: Point::new(240.0, 20.0), radius: 150.0, stops: Rc::from(vec![(0.0, accent.with_alpha(0.2)), (1.0, Color::TRANSPARENT)]) };
        let fade =
            Fill::Linear { from: Point::new(0.0, 90.0), to: Point::new(0.0, 180.0), stops: Rc::from(vec![(0.0, Color::TRANSPARENT), (1.0, Color::BLACK)]) };
        let diagonal = Fill::Linear {
            from: Point::new(10.0, 10.0),
            to: Point::new(200.0, 150.0),
            stops: Rc::from(vec![(0.0, accent), (0.3, Color(0xFF_10_20_30)), (1.0, accent.with_alpha(0.5))]),
        };
        let page = Rect::new(0.0, 0.0, 280.0, 190.0);
        for fill in [&glow, &side, &fade, &diagonal] {
            for (alpha, t) in
                [(1.0, Transform::identity()), (0.37, Transform::from_translate(7.0, -3.0)), (0.8, Transform::from_row(2.0, 0.0, 0.0, 2.0, -20.0, 5.0))]
            {
                assert!(compare(fill, page, alpha, t), "{fill:?} should take the fast path");
            }
        }
        // Not the simple case: left to tiny-skia.
        let mut p = Pixmap::new(10, 10).unwrap();
        let clip = IRect::new(0, 0, 10, 10);
        assert!(!fill_rect(&mut p, &Rect::new(0.5, 0.0, 5.0, 5.0), &glow, 1.0, &Transform::identity(), clip));
        assert!(!fill_rect(&mut p, &page, &glow, 1.0, &Transform::from_row(1.0, 0.2, 0.0, 1.0, 0.0, 0.0), clip));
        assert!(!fill_rect(&mut p, &page, &Fill::Solid(accent), 1.0, &Transform::identity(), clip));
    }

    #[test]
    fn stays_inside_the_clip() {
        let fill = Fill::Linear { from: Point::new(0.0, 0.0), to: Point::new(0.0, 10.0), stops: Rc::from(vec![(0.0, Color::WHITE), (1.0, Color::WHITE)]) };
        let mut p = Pixmap::new(10, 10).unwrap();
        assert!(fill_rect(&mut p, &Rect::new(0.0, 0.0, 10.0, 10.0), &fill, 1.0, &Transform::identity(), IRect::new(2, 3, 4, 5)));
        for y in 0..10 {
            for x in 0..10 {
                let inside = (2..6).contains(&x) && (3..8).contains(&y);
                assert_eq!(p.pixel(x, y).unwrap().alpha(), if inside { 255 } else { 0 }, "at {x},{y}");
            }
        }
    }
}
