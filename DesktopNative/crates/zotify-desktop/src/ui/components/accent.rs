//! The accent color from the playing song's cover (ArtworkAccent.kt), animated between songs.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

use zotify_core::data::urls::{self, cover_size};
use zrt::rt::{self, Deferred};
use zui::Color;
use zui::anim::Spec;
use zui::ui::Ui;

use crate::ui::images::{self, Images};
use crate::ui::reveal::Hold;
use crate::ui::theme::{colors, motion};

/// How long a song change takes on screen: the accent color, cover and title all move together.
pub const SONG_CHANGE_MS: i32 = 420;

/// The current accent, provided to everything below the root (LocalAccent).
#[derive(Clone, Copy)]
pub struct Accent(pub Color);

/// The accent provided above [ui] (the default before any is).
pub fn accent(ui: &Ui) -> Color {
    ui.local::<Accent>().map(|a| a.0).unwrap_or(colors::DEFAULT_ACCENT)
}

/// Accent colors already worked out, by cover id (the newest 300).
pub struct Accents {
    images: Rc<Images>,
    cache: RefCell<VecDeque<(String, Color)>>,
    /// Covers being worked out now: a second ask for one waits for the first's answer.
    loading: RefCell<HashMap<String, Deferred>>,
}

impl Accents {
    pub fn new(images: Rc<Images>) -> Rc<Accents> {
        Rc::new(Accents { images, cache: RefCell::new(VecDeque::new()), loading: RefCell::new(HashMap::new()) })
    }

    fn cached(&self, id: &str) -> Option<Color> {
        let mut cache = self.cache.borrow_mut();
        let at = cache.iter().position(|(k, _)| k == id)?;
        let entry = cache.remove(at)?;
        let color = entry.1;
        cache.push_back(entry);
        Some(color)
    }

    fn put(&self, id: &str, color: Color) {
        let mut cache = self.cache.borrow_mut();
        cache.retain(|(k, _)| k != id);
        cache.push_back((id.to_string(), color));
        while cache.len() > 300 {
            cache.pop_front();
        }
    }

    /// The accent for a cover: from the cache, or worked out from the small image.
    pub async fn load(self: &Rc<Self>, id: &str) -> Option<Color> {
        if let Some(c) = self.cached(id) {
            return Some(c);
        }
        // One worker per cover, whoever asked first: a second ask (e.g. the song is now playing
        // while its accent was being preloaded as the next one's) waits for the same answer.
        // The worker isn't tied to the asker, so a cancelled ask never leaves it half done.
        let pending = self.loading.borrow().get(id).cloned();
        let done = match pending {
            Some(done) => done,
            None => {
                let done = Deferred::new();
                self.loading.borrow_mut().insert(id.to_string(), done.clone());
                let (me, key, finished) = (self.clone(), id.to_string(), done.clone());
                // A newly opened window shows with its accent in place, not shifting into it
                // (when the cover is on the disk; one the server must send can't be waited for).
                let hold = images::on_disk(&accent_url(id)).then(Hold::new);
                rt::spawn(async move {
                    let _hold = hold;
                    if let Some(accent) = me.work_out(&key).await {
                        me.put(&key, accent);
                    }
                    me.loading.borrow_mut().remove(&key);
                    finished.complete();
                });
                done
            }
        };
        done.wait().await;
        self.cached(id)
    }

    async fn work_out(self: &Rc<Self>, id: &str) -> Option<Color> {
        let pixmap = self.images.decode_fit_now(&accent_url(id), 48, 48).await?;
        let pixels: Vec<u32> = pixmap
            .pixels()
            .iter()
            .map(|p| {
                let c = p.demultiply();
                (c.alpha() as u32) << 24 | (c.red() as u32) << 16 | (c.green() as u32) << 8 | c.blue() as u32
            })
            .collect();
        Some(accent_from(&pixels))
    }
}

/// The small cover an accent is worked out from.
fn accent_url(id: &str) -> String {
    urls::cover_art(id, cover_size::SMALL, None)
}

/// rememberArtworkAccent(coverArtId, upcoming).
#[track_caller]
pub fn artwork_accent(ui: &mut Ui, accents: &Rc<Accents>, cover_art_id: Option<&str>, upcoming: &[Option<String>]) -> Color {
    let initial = cover_art_id.and_then(|id| accents.cached(id)).unwrap_or(colors::DEFAULT_ACCENT);
    let target = ui.state(|| initial);
    let id = cover_art_id.map(str::to_string);
    let a = accents.clone();
    let t = target.clone();
    let key = id.clone();
    ui.launched_effect(&key, move || async move {
        if let Some(id) = id
            && let Some(color) = a.load(&id).await
        {
            t.set(color);
        }
    });
    let upcoming: Vec<String> = upcoming.iter().flatten().cloned().collect();
    let a = accents.clone();
    let key = upcoming.clone();
    ui.launched_effect(&key, move || async move {
        for id in upcoming {
            a.load(&id).await;
        }
    });
    ui.animate_color(target.get(), Spec::tween(SONG_CHANGE_MS, 0, motion::fast_out_slow_in()))
}

/// Compose's Color.hsl: hue 0–360, saturation and lightness 0–1.
pub fn hsl(hue: f32, saturation: f32, lightness: f32) -> Color {
    let f = |n: f32| {
        let k = (n + hue / 30.0) % 12.0;
        let a = saturation * lightness.min(1.0 - lightness);
        lightness - a * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
    };
    Color::from_f32(f(0.0), f(8.0), f(4.0), 1.0)
}

/// Picks the most vivid common hue in [pixels] (ARGB) and turns it into a color that reads well
/// on near-black; mostly grey covers get a soft tint of their overall hue.
pub fn accent_from(pixels: &[u32]) -> Color {
    const BINS: usize = 36;
    let mut weight = [0f32; BINS];
    let mut sum_h = [0f32; BINS];
    let mut sum_s = [0f32; BINS];
    let mut counted = 0usize;
    let (mut tint_x, mut tint_y, mut tint_s, mut tint_w) = (0f64, 0f64, 0f64, 0f64);
    for &argb in pixels {
        if (argb >> 24) < 128 {
            continue;
        }
        counted += 1;
        let (h, s, v) = color_to_hsv(argb);
        if v >= 0.25 && s >= 0.04 {
            let w = (s * v) as f64;
            let angle = (h as f64).to_radians();
            tint_x += angle.cos() * w;
            tint_y += angle.sin() * w;
            tint_s += s as f64 * w;
            tint_w += w;
        }
        if s < 0.22 || v < 0.18 {
            continue;
        }
        let bin = (((h / 360.0) * BINS as f32) as i32).clamp(0, BINS as i32 - 1) as usize;
        let w = s * v;
        weight[bin] += w;
        sum_h[bin] += h * w;
        sum_s[bin] += s * w;
    }
    if counted == 0 {
        return colors::NEUTRAL_ACCENT;
    }
    let smoothed: Vec<f32> = (0..BINS).map(|i| weight[i] + 0.5 * (weight[(i + BINS - 1) % BINS] + weight[(i + 1) % BINS])).collect();
    // maxBy keeps the first of equal maxima.
    let mut best = 0;
    for i in 1..BINS {
        if smoothed[i] > smoothed[best] {
            best = i;
        }
    }
    let total: f32 = weight.iter().sum();
    let colorful = total >= counted as f32 * 0.04 && weight[best] > 0.0;
    if !colorful {
        if tint_w == 0.0 {
            return colors::NEUTRAL_ACCENT;
        }
        let hue = ((tint_y.atan2(tint_x).to_degrees() + 360.0) % 360.0) as f32;
        let saturation = ((tint_s / tint_w) as f32).clamp(0.12, 0.30);
        return hsl(hue, saturation, 0.74);
    }
    let hue = sum_h[best] / weight[best];
    let saturation = (sum_s[best] / weight[best]).clamp(0.45, 0.85);
    hsl(hue, saturation, 0.70)
}

/// Android's Color.colorToHSV: hue 0–360, saturation and value 0–1.
fn color_to_hsv(argb: u32) -> (f32, f32, f32) {
    let r = ((argb >> 16) & 0xFF) as f32 / 255.0;
    let g = ((argb >> 8) & 0xFF) as f32 / 255.0;
    let b = (argb & 0xFF) as f32 / 255.0;
    let max = r.max(g.max(b));
    let min = r.min(g.min(b));
    let delta = max - min;
    let hue = if delta == 0.0 {
        0.0
    } else if max == r {
        60.0 * (((g - b) / delta) % 6.0)
    } else if max == g {
        60.0 * ((b - r) / delta + 2.0)
    } else {
        60.0 * ((r - g) / delta + 4.0)
    };
    let hue = if hue < 0.0 { hue + 360.0 } else { hue };
    (hue, if max == 0.0 { 0.0 } else { delta / max }, max)
}

/// 0 for grey, up to 1 for a fully saturated color (softens the glow for muted accents).
pub fn vividness(c: Color) -> f32 {
    let (r, g, b) = (c.red(), c.green(), c.blue());
    let max = r.max(g.max(b));
    let min = r.min(g.min(b));
    let lightness = (max + min) / 2.0;
    let delta = max - min;
    let saturation = if delta == 0.0 { 0.0 } else { delta / (1.0 - (2.0 * lightness - 1.0).abs()) };
    (saturation / 0.6).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hsl_matches_compose() {
        assert_eq!(hsl(0.0, 1.0, 0.5), Color::from_f32(1.0, 0.0, 0.0, 1.0));
        assert_eq!(hsl(120.0, 1.0, 0.5), Color::from_f32(0.0, 1.0, 0.0, 1.0));
        assert_eq!(hsl(240.0, 0.0, 1.0), Color::from_f32(1.0, 1.0, 1.0, 1.0));
    }

    #[test]
    fn grey_cover_gets_neutral_accent() {
        assert_eq!(accent_from(&[0xFF808080; 64]), colors::NEUTRAL_ACCENT);
        assert_eq!(accent_from(&[]), colors::NEUTRAL_ACCENT);
    }

    #[test]
    fn red_cover_gets_red_accent() {
        let c = accent_from(&[0xFFE02020; 64]);
        assert!(c.red() > c.green() && c.red() > c.blue());
    }
}
