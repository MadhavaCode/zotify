//! Vector icons from Android vector drawable XML (the same files the Kotlin app loads with
//! loadXmlImageVector): viewport, group translation, paths filled with one colour. Drawn as
//! paths, tinted (Icon's ColorFilter.tint).

use std::rc::Rc;

use tiny_skia::{Path, PathBuilder, Transform};

/// A parsed icon.
pub struct Vector {
    pub width_dp: f32,
    pub height_dp: f32,
    pub viewport_w: f32,
    pub viewport_h: f32,
    /// In viewport units (group translations applied).
    pub paths: Vec<Rc<Path>>,
}

impl std::fmt::Debug for Vector {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Vector({}x{}, {} paths)", self.viewport_w, self.viewport_h, self.paths.len())
    }
}

impl Vector {
    /// An icon with nothing in it.
    pub fn empty(width_dp: f32, height_dp: f32) -> Vector {
        Vector { width_dp, height_dp, viewport_w: width_dp, viewport_h: height_dp, paths: Vec::new() }
    }

    /// Parses a vector drawable. Unknown attributes are ignored; a malformed path is an error.
    pub fn parse(xml: &str) -> Result<Vector, String> {
        let attr = |tag: &str, name: &str| -> Option<String> {
            let key = format!("android:{name}=\"");
            let start = tag.find(&key)? + key.len();
            let end = tag[start..].find('"')? + start;
            Some(tag[start..end].to_string())
        };
        let dp = |v: Option<String>| -> f32 { v.and_then(|s| s.trim_end_matches("dp").parse().ok()).unwrap_or(24.0) };
        let vector_start = xml.find("<vector").ok_or("no <vector>")?;
        let vector_end = xml[vector_start..].find('>').ok_or("bad <vector>")? + vector_start;
        let vector_tag = &xml[vector_start..vector_end];
        let width_dp = dp(attr(vector_tag, "width"));
        let height_dp = dp(attr(vector_tag, "height"));
        let viewport_w = attr(vector_tag, "viewportWidth").and_then(|s| s.parse().ok()).unwrap_or(24.0);
        let viewport_h = attr(vector_tag, "viewportHeight").and_then(|s| s.parse().ok()).unwrap_or(24.0);

        // Walk tags in order, tracking group translations.
        let mut paths = Vec::new();
        let mut groups: Vec<(f32, f32)> = Vec::new();
        let mut rest = &xml[vector_end..];
        while let Some(open) = rest.find('<') {
            rest = &rest[open..];
            let close = rest.find('>').ok_or("unclosed tag")?;
            let tag = &rest[..=close];
            if tag.starts_with("<group") {
                let tx = attr(tag, "translateX").and_then(|s| s.parse().ok()).unwrap_or(0.0);
                let ty = attr(tag, "translateY").and_then(|s| s.parse().ok()).unwrap_or(0.0);
                let (px, py) = groups.last().copied().unwrap_or((0.0, 0.0));
                if tag.ends_with("/>") {
                    // Empty group.
                } else {
                    groups.push((px + tx, py + ty));
                }
            } else if tag.starts_with("</group") {
                groups.pop();
            } else if tag.starts_with("<path") {
                let data = attr(tag, "pathData").ok_or("path without pathData")?;
                let (tx, ty) = groups.last().copied().unwrap_or((0.0, 0.0));
                let path = parse_path(&data)?;
                let path = path.transform(Transform::from_translate(tx, ty)).ok_or("bad transform")?;
                paths.push(Rc::new(path));
            }
            rest = &rest[close + 1..];
        }
        Ok(Vector { width_dp, height_dp, viewport_w, viewport_h, paths })
    }
}

struct Tokens<'a> {
    s: &'a [u8],
    i: usize,
}

impl Tokens<'_> {
    fn skip_separators(&mut self) {
        while self.i < self.s.len() && matches!(self.s[self.i], b' ' | b',' | b'\n' | b'\t' | b'\r') {
            self.i += 1;
        }
    }

    fn command(&mut self) -> Option<u8> {
        self.skip_separators();
        let c = *self.s.get(self.i)?;
        if c.is_ascii_alphabetic() {
            self.i += 1;
            Some(c)
        } else {
            None
        }
    }

    fn has_number(&mut self) -> bool {
        self.skip_separators();
        self.s.get(self.i).is_some_and(|c| c.is_ascii_digit() || matches!(c, b'-' | b'+' | b'.'))
    }

    fn number(&mut self) -> Result<f32, String> {
        self.skip_separators();
        let start = self.i;
        let mut seen_dot = false;
        let mut seen_exp = false;
        if self.i < self.s.len() && matches!(self.s[self.i], b'-' | b'+') {
            self.i += 1;
        }
        while self.i < self.s.len() {
            let c = self.s[self.i];
            if c.is_ascii_digit() {
                self.i += 1;
            } else if c == b'.' && !seen_dot && !seen_exp {
                seen_dot = true;
                self.i += 1;
            } else if (c == b'e' || c == b'E') && !seen_exp {
                seen_exp = true;
                self.i += 1;
                if self.i < self.s.len() && matches!(self.s[self.i], b'-' | b'+') {
                    self.i += 1;
                }
            } else {
                break;
            }
        }
        std::str::from_utf8(&self.s[start..self.i]).ok().and_then(|t| t.parse::<f32>().ok()).ok_or_else(|| format!("bad number at {start}"))
    }

    /// Arc flags may be written without separators ("a10 10 0 0110 10").
    fn flag(&mut self) -> Result<bool, String> {
        self.skip_separators();
        match self.s.get(self.i) {
            Some(b'0') => {
                self.i += 1;
                Ok(false)
            }
            Some(b'1') => {
                self.i += 1;
                Ok(true)
            }
            _ => Err(format!("bad arc flag at {}", self.i)),
        }
    }
}

/// Parses SVG/Android path data.
pub fn parse_path(data: &str) -> Result<Path, String> {
    let mut t = Tokens { s: data.as_bytes(), i: 0 };
    let mut b = PathBuilder::new();
    let (mut x, mut y) = (0.0f32, 0.0f32);
    let (mut start_x, mut start_y) = (0.0f32, 0.0f32);
    // Last control point (for S/T reflection) and the command that set it.
    let (mut cx, mut cy) = (0.0f32, 0.0f32);
    let mut last = b' ';
    while let Some(cmd) = t.command() {
        let rel = cmd.is_ascii_lowercase();
        let up = cmd.to_ascii_uppercase();
        let mut first = true;
        loop {
            if !first && !t.has_number() {
                break;
            }
            if up == b'Z' {
                b.close();
                x = start_x;
                y = start_y;
                last = b'Z';
                break;
            }
            let (ox, oy) = if rel { (x, y) } else { (0.0, 0.0) };
            match up {
                b'M' => {
                    let nx = t.number()? + ox;
                    let ny = t.number()? + oy;
                    if first {
                        b.move_to(nx, ny);
                        start_x = nx;
                        start_y = ny;
                    } else {
                        b.line_to(nx, ny);
                    }
                    x = nx;
                    y = ny;
                }
                b'L' => {
                    x = t.number()? + ox;
                    y = t.number()? + oy;
                    b.line_to(x, y);
                }
                b'H' => {
                    x = t.number()? + ox;
                    b.line_to(x, y);
                }
                b'V' => {
                    y = t.number()? + oy;
                    b.line_to(x, y);
                }
                b'C' => {
                    let x1 = t.number()? + ox;
                    let y1 = t.number()? + oy;
                    let x2 = t.number()? + ox;
                    let y2 = t.number()? + oy;
                    x = t.number()? + ox;
                    y = t.number()? + oy;
                    b.cubic_to(x1, y1, x2, y2, x, y);
                    cx = x2;
                    cy = y2;
                }
                b'S' => {
                    let (x1, y1) = if matches!(last, b'C' | b'S') { (2.0 * x - cx, 2.0 * y - cy) } else { (x, y) };
                    let x2 = t.number()? + ox;
                    let y2 = t.number()? + oy;
                    x = t.number()? + ox;
                    y = t.number()? + oy;
                    b.cubic_to(x1, y1, x2, y2, x, y);
                    cx = x2;
                    cy = y2;
                }
                b'Q' => {
                    let x1 = t.number()? + ox;
                    let y1 = t.number()? + oy;
                    x = t.number()? + ox;
                    y = t.number()? + oy;
                    b.quad_to(x1, y1, x, y);
                    cx = x1;
                    cy = y1;
                }
                b'T' => {
                    let (x1, y1) = if matches!(last, b'Q' | b'T') { (2.0 * x - cx, 2.0 * y - cy) } else { (x, y) };
                    x = t.number()? + ox;
                    y = t.number()? + oy;
                    b.quad_to(x1, y1, x, y);
                    cx = x1;
                    cy = y1;
                }
                b'A' => {
                    let rx = t.number()?;
                    let ry = t.number()?;
                    let rotation = t.number()?;
                    let large = t.flag()?;
                    let sweep = t.flag()?;
                    let nx = t.number()? + ox;
                    let ny = t.number()? + oy;
                    arc_to(&mut b, x, y, rx, ry, rotation, large, sweep, nx, ny);
                    x = nx;
                    y = ny;
                }
                other => return Err(format!("unknown path command {}", other as char)),
            }
            last = up;
            first = false;
        }
    }
    b.finish().ok_or_else(|| "empty path".to_string())
}

/// SVG endpoint arc → cubic Béziers (at most 90° each).
#[allow(clippy::too_many_arguments)]
fn arc_to(b: &mut PathBuilder, x0: f32, y0: f32, rx: f32, ry: f32, rotation: f32, large: bool, sweep: bool, x: f32, y: f32) {
    if (x0 - x).abs() < 1e-6 && (y0 - y).abs() < 1e-6 {
        return;
    }
    let (mut rx, mut ry) = (rx.abs() as f64, ry.abs() as f64);
    if rx == 0.0 || ry == 0.0 {
        b.line_to(x, y);
        return;
    }
    let phi = (rotation as f64).to_radians();
    let (sin_phi, cos_phi) = phi.sin_cos();
    let (x0, y0, x, y) = (x0 as f64, y0 as f64, x as f64, y as f64);
    let dx = (x0 - x) / 2.0;
    let dy = (y0 - y) / 2.0;
    let x1p = cos_phi * dx + sin_phi * dy;
    let y1p = -sin_phi * dx + cos_phi * dy;
    let lambda = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry);
    if lambda > 1.0 {
        let s = lambda.sqrt();
        rx *= s;
        ry *= s;
    }
    let num = rx * rx * ry * ry - rx * rx * y1p * y1p - ry * ry * x1p * x1p;
    let den = rx * rx * y1p * y1p + ry * ry * x1p * x1p;
    let mut coef = if den == 0.0 { 0.0 } else { (num / den).max(0.0).sqrt() };
    if large == sweep {
        coef = -coef;
    }
    let cxp = coef * (rx * y1p / ry);
    let cyp = coef * -(ry * x1p / rx);
    let cx = cos_phi * cxp - sin_phi * cyp + (x0 + x) / 2.0;
    let cy = sin_phi * cxp + cos_phi * cyp + (y0 + y) / 2.0;
    let angle = |ux: f64, uy: f64, vx: f64, vy: f64| -> f64 {
        let dot = ux * vx + uy * vy;
        let len = (ux * ux + uy * uy).sqrt() * (vx * vx + vy * vy).sqrt();
        let mut a = (dot / len).clamp(-1.0, 1.0).acos();
        if ux * vy - uy * vx < 0.0 {
            a = -a;
        }
        a
    };
    let ux = (x1p - cxp) / rx;
    let uy = (y1p - cyp) / ry;
    let vx = (-x1p - cxp) / rx;
    let vy = (-y1p - cyp) / ry;
    let theta1 = angle(1.0, 0.0, ux, uy);
    let mut delta = angle(ux, uy, vx, vy);
    if !sweep && delta > 0.0 {
        delta -= std::f64::consts::TAU;
    } else if sweep && delta < 0.0 {
        delta += std::f64::consts::TAU;
    }
    let segments = (delta.abs() / std::f64::consts::FRAC_PI_2).ceil().max(1.0) as usize;
    let step = delta / segments as f64;
    let k = 4.0 / 3.0 * (step / 4.0).tan();
    let point = |a: f64| -> (f64, f64) {
        let (s, c) = a.sin_cos();
        (cx + rx * c * cos_phi - ry * s * sin_phi, cy + rx * c * sin_phi + ry * s * cos_phi)
    };
    let deriv = |a: f64| -> (f64, f64) {
        let (s, c) = a.sin_cos();
        (-rx * s * cos_phi - ry * c * sin_phi, -rx * s * sin_phi + ry * c * cos_phi)
    };
    let mut a0 = theta1;
    for i in 0..segments {
        let a1 = a0 + step;
        let (p0x, p0y) = point(a0);
        let (d0x, d0y) = deriv(a0);
        let (p1x, p1y) = if i + 1 == segments { (x, y) } else { point(a1) };
        let (d1x, d1y) = deriv(a1);
        b.cubic_to((p0x + k * d0x) as f32, (p0y + k * d0y) as f32, (p1x - k * d1x) as f32, (p1y - k * d1y) as f32, p1x as f32, p1y as f32);
        a0 = a1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_an_icon() {
        let xml = r##"<vector android:width="24dp" android:height="24dp" android:viewportWidth="960" android:viewportHeight="960">
            <group android:translateY="960"><path android:fillColor="#FFFFFFFF" android:pathData="M320-273v-414q0-17 12-28.5t28-11.5q5 0 10.5 1.5T381-721l326 207Z" /></group></vector>"##;
        let v = Vector::parse(xml).expect("parses");
        assert_eq!(v.paths.len(), 1);
        let b = v.paths[0].bounds();
        assert!(b.top() > 200.0 && b.bottom() < 760.0, "{b:?}");
    }

    #[test]
    fn arcs_reach_their_end() {
        let p = parse_path("M0 0a10 10 0 0 0 20 0Z").expect("parses");
        let b = p.bounds();
        assert!((b.right() - 20.0).abs() < 0.01);
        assert!((b.bottom() - 10.0).abs() < 0.1, "{b:?}");
    }
}
