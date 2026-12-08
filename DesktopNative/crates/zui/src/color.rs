//! Colours as Compose keeps sRGB colours: 8 bits per channel, not premultiplied (ARGB).
//! Mixing ([lerp]) and colour animation go through Oklab, like Compose's `lerp(Color, Color)`
//! and `Color.VectorConverter`.

#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Color(pub u32);

impl std::fmt::Debug for Color {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "#{:08X}", self.0)
    }
}

/// Compose's float → 8-bit channel: (x * 255 + 0.5) truncated.
fn channel(x: f32) -> u32 {
    ((x.clamp(0.0, 1.0) * 255.0 + 0.5) as u32).min(255)
}

impl Color {
    pub const TRANSPARENT: Color = Color(0);
    pub const BLACK: Color = Color(0xFF00_0000);
    pub const WHITE: Color = Color(0xFFFF_FFFF);

    pub const fn argb(value: u32) -> Color {
        Color(value)
    }

    pub fn from_f32(r: f32, g: f32, b: f32, a: f32) -> Color {
        Color((channel(a) << 24) | (channel(r) << 16) | (channel(g) << 8) | channel(b))
    }

    pub fn a8(self) -> u8 {
        (self.0 >> 24) as u8
    }
    pub fn r8(self) -> u8 {
        (self.0 >> 16) as u8
    }
    pub fn g8(self) -> u8 {
        (self.0 >> 8) as u8
    }
    pub fn b8(self) -> u8 {
        self.0 as u8
    }

    pub fn alpha(self) -> f32 {
        self.a8() as f32 / 255.0
    }
    pub fn red(self) -> f32 {
        self.r8() as f32 / 255.0
    }
    pub fn green(self) -> f32 {
        self.g8() as f32 / 255.0
    }
    pub fn blue(self) -> f32 {
        self.b8() as f32 / 255.0
    }

    /// Color.copy(alpha = …).
    pub fn with_alpha(self, alpha: f32) -> Color {
        Color((self.0 & 0x00FF_FFFF) | (channel(alpha) << 24))
    }

    /// The colour with its alpha multiplied by [factor] (graphicsLayer/ModulateAlpha).
    pub fn mul_alpha(self, factor: f32) -> Color {
        if factor >= 1.0 {
            return self;
        }
        self.with_alpha(self.alpha() * factor.max(0.0))
    }

    pub fn is_transparent(self) -> bool {
        self.a8() == 0
    }

    /// Premultiplied tiny-skia colour.
    pub fn to_skia(self) -> tiny_skia::Color {
        tiny_skia::Color::from_rgba8(self.r8(), self.g8(), self.b8(), self.a8())
    }

    /// (alpha, L, a, b), as Compose animates colours.
    pub fn to_oklab_vector(self) -> [f32; 4] {
        let (l, a, b) = srgb_to_oklab(self.red(), self.green(), self.blue());
        [self.alpha(), l, a, b]
    }

    pub fn from_oklab_vector(v: [f32; 4]) -> Color {
        let (r, g, b) = oklab_to_srgb(v[1].clamp(0.0, 1.0), v[2].clamp(-0.5, 0.5), v[3].clamp(-0.5, 0.5));
        Color::from_f32(r, g, b, v[0].clamp(0.0, 1.0))
    }

    /// Relative luminance (Compose's Color.luminance()).
    pub fn luminance(self) -> f32 {
        let r = srgb_to_linear(self.red() as f64);
        let g = srgb_to_linear(self.green() as f64);
        let b = srgb_to_linear(self.blue() as f64);
        (0.2126 * r + 0.7152 * g + 0.0722 * b).clamp(0.0, 1.0) as f32
    }
}

/// Compose's `lerp(start, stop, fraction)` for colours (through Oklab, fraction clamped).
pub fn lerp(start: Color, stop: Color, fraction: f32) -> Color {
    let t = fraction.clamp(0.0, 1.0);
    let s = start.to_oklab_vector();
    let e = stop.to_oklab_vector();
    let mix = |i: usize| s[i] + (e[i] - s[i]) * t;
    Color::from_oklab_vector([mix(0), mix(1), mix(2), mix(3)])
}

pub fn lerp_f32(start: f32, stop: f32, fraction: f32) -> f32 {
    (1.0 - fraction) * start + fraction * stop
}

fn srgb_to_linear(x: f64) -> f64 {
    if x >= 0.04045 { ((x + 0.055) / 1.055).powf(2.4) } else { x / 12.92 }
}

fn linear_to_srgb(x: f64) -> f64 {
    if x >= 0.0031308 { 1.055 * x.powf(1.0 / 2.4) - 0.055 } else { 12.92 * x }
}

/// sRGB → Oklab (the matrices Compose's Oklab colour space is built from).
pub fn srgb_to_oklab(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let r = srgb_to_linear(r as f64);
    let g = srgb_to_linear(g as f64);
    let b = srgb_to_linear(b as f64);
    let l = 0.412_221_470_8 * r + 0.536_332_536_3 * g + 0.051_445_992_9 * b;
    let m = 0.211_903_498_2 * r + 0.680_699_545_1 * g + 0.107_396_956_6 * b;
    let s = 0.088_302_461_9 * r + 0.281_718_837_6 * g + 0.629_978_700_5 * b;
    let (l, m, s) = (l.cbrt(), m.cbrt(), s.cbrt());
    (
        (0.210_454_255_3 * l + 0.793_617_785_0 * m - 0.004_072_046_8 * s) as f32,
        (1.977_998_495_1 * l - 2.428_592_205_0 * m + 0.450_593_709_9 * s) as f32,
        (0.025_904_037_1 * l + 0.782_771_766_2 * m - 0.808_675_766_0 * s) as f32,
    )
}

pub fn oklab_to_srgb(l: f32, a: f32, b: f32) -> (f32, f32, f32) {
    let (l, a, b) = (l as f64, a as f64, b as f64);
    let l_ = l + 0.396_337_777_4 * a + 0.215_803_757_3 * b;
    let m_ = l - 0.105_561_345_8 * a - 0.063_854_172_8 * b;
    let s_ = l - 0.089_484_177_5 * a - 1.291_485_548_0 * b;
    let (l3, m3, s3) = (l_ * l_ * l_, m_ * m_ * m_, s_ * s_ * s_);
    let r = 4.076_741_662_1 * l3 - 3.307_711_591_3 * m3 + 0.230_969_929_2 * s3;
    let g = -1.268_438_004_6 * l3 + 2.609_757_401_1 * m3 - 0.341_319_396_5 * s3;
    let bl = -0.004_196_086_3 * l3 - 0.703_418_614_7 * m3 + 1.707_614_701_0 * s3;
    (linear_to_srgb(r.clamp(0.0, 1.0)) as f32, linear_to_srgb(g.clamp(0.0, 1.0)) as f32, linear_to_srgb(bl.clamp(0.0, 1.0)) as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oklab_round_trips() {
        for c in [0xFF08080A, 0xFFA9B6FF, 0xFFF5F5F7, 0x17FFFFFF, 0xFF123456] {
            let color = Color(c);
            assert_eq!(Color::from_oklab_vector(color.to_oklab_vector()), color);
        }
    }

    #[test]
    fn lerp_ends() {
        let a = Color(0xFF101013);
        let b = Color(0x29A9B6FF);
        assert_eq!(lerp(a, b, 0.0), a);
        assert_eq!(lerp(a, b, 1.0), b);
    }

    #[test]
    fn copy_alpha_quantises_like_compose() {
        // 0.16 * 255 + 0.5 = 41.3 → 41.
        assert_eq!(Color::WHITE.with_alpha(0.16).a8(), 41);
    }
}
