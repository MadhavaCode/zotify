//! The light at the top of the page showing (its ambient glow), shared with the sidebar beside
//! it, so the glow carries on over the sidebar instead of stopping at the page's edge.
//!
//! Pages publish theirs while they're drawn; the sidebar reads it when it draws. The same
//! page changing its light (its colour following a new song, frame by frame; play starting)
//! is followed as it happens, the way the page's own glow changes. Another page's light
//! cross-fades in over [FADE_MS] (over black, a glow at strength s is the strength-1 glow at
//! alpha s, so a cross-fade is two images at two alphas).

use std::cell::Cell;

use zui::Color;
use zui::color::lerp_f32;
use zui::ui::Ui;

use crate::ui::navigation::Entry;

/// What a page's ambient glow looks like: its colour, its strength at the centre and the
/// height of the glow area (dp).
#[derive(Clone, Copy, PartialEq)]
pub struct PageLight {
    pub color: Color,
    pub strength: f32,
    pub height: f32,
}

const FADE_MS: f32 = 320.0;

#[derive(Clone, Copy)]
struct Shared {
    showing: u64,
    /// The light fading out (another page's) and the page it belongs to.
    from: Option<(PageLight, u64)>,
    /// The light coming in or shown, and its page.
    to: Option<(PageLight, u64)>,
    since_ns: i64,
}

thread_local! {
    static SHARED: Cell<Shared> = const { Cell::new(Shared { showing: 0, from: None, to: None, since_ns: 0 }) };
}

/// The page on top (only its light counts while two pages are on screen in a slide).
pub fn set_showing(entry_id: u64) {
    SHARED.with(|s| s.set(Shared { showing: entry_id, ..s.get() }));
}

/// The page being built (for [publish]).
pub fn page_of(ui: &Ui) -> Option<u64> {
    ui.local::<Entry>().map(|e| e.id)
}

/// A page's light, from page [entry_id] (ignored unless it's the page on top).
pub fn publish(entry_id: Option<u64>, light: PageLight) {
    SHARED.with(|s| {
        let mut v = s.get();
        let Some(page) = entry_id.filter(|&p| p == v.showing) else { return };
        if v.to == Some((light, page)) {
            return;
        }
        let now = zui::anim::frame_time_ns();
        let e = eased(&v);
        match v.to {
            None => {
                v.from = None;
                v.since_ns = now;
            }
            Some((to, to_page)) if to_page == page => {
                let fading_other = v.from.is_some_and(|(_, p)| p != to_page);
                // The same page: its colour (and size) follow at once. A strength change eases
                // from the strength showing now, unless another page is still fading out (that
                // cross-fade carries on, towards the new light).
                if !fading_other && light.strength != to.strength {
                    let showing = match v.from {
                        Some((f, _)) => lerp_f32(f.strength, to.strength, e),
                        None => to.strength * e,
                    };
                    v.from = Some((PageLight { strength: showing, ..to }, page));
                    v.since_ns = now;
                }
            }
            Some((to, to_page)) => {
                // Another page: cross-fade from the light showing most.
                v.from = match v.from {
                    Some((f, p)) if p != to_page && e < 0.5 => Some((PageLight { strength: f.strength * (1.0 - e), ..f }, p)),
                    Some((f, p)) if p == to_page => Some((PageLight { strength: lerp_f32(f.strength, to.strength, e), ..to }, to_page)),
                    _ => Some((PageLight { strength: to.strength * e, ..to }, to_page)),
                };
                v.since_ns = now;
            }
        }
        v.to = Some((light, page));
        s.set(v);
        zui::request_frame();
    });
}

/// The lights to draw now with how strongly (alpha, 0..1); asks for another frame while
/// they're still easing.
pub fn current() -> Vec<(PageLight, f32)> {
    SHARED.with(|s| {
        let v = s.get();
        let Some((to, to_page)) = v.to else { return Vec::new() };
        let e = eased(&v);
        if e < 1.0 {
            zui::request_frame();
        }
        match v.from {
            // The same page: drawn in its current colour, the strength easing.
            Some((from, p)) if p == to_page => vec![(to, lerp_f32(from.strength, to.strength, e))],
            Some((from, _)) => vec![(from, from.strength * (1.0 - e)), (to, to.strength * e)],
            None => vec![(to, to.strength * e)],
        }
    })
}

/// How far the change has gone (eased out: most of it at once, then a soft landing).
fn eased(v: &Shared) -> f32 {
    let t = ((zui::anim::frame_time_ns() - v.since_ns) as f32 / 1e6 / FADE_MS).clamp(0.0, 1.0);
    1.0 - (1.0 - t) * (1.0 - t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use zui::color::lerp;

    const MS: i64 = 1_000_000;

    fn at(ms: i64) {
        zui::anim::tick(ms * MS);
    }

    fn light(color: Color, strength: f32) -> PageLight {
        PageLight { color, strength, height: 460.0 }
    }

    #[test]
    fn a_song_change_recolours_without_dimming() {
        let (a, b) = (Color::argb(0xFFC8_283C), Color::argb(0xFF28_5ADC));
        at(0);
        set_showing(1);
        publish(Some(1), light(a, 0.3));
        at(1000);
        assert_eq!(current().len(), 1);
        // The page's accent animates to the new cover's colour over a few hundred ms.
        for frame in 0..=40 {
            at(1000 + frame * 7);
            let c = lerp(a, b, frame as f32 / 40.0);
            publish(Some(1), light(c, 0.3));
            let now = current();
            assert_eq!(now.len(), 1, "one light, no cross-fade");
            assert!(now[0].0.color == c, "drawn in the colour the page has now");
            assert!((now[0].1 - 0.3).abs() < 1e-4, "never dimmer: {}", now[0].1);
        }
    }

    #[test]
    fn another_page_cross_fades_and_strength_eases() {
        let (a, b) = (Color::argb(0xFFC8_283C), Color::argb(0xFF28_5ADC));
        at(0);
        set_showing(7);
        publish(Some(7), light(a, 0.3));
        at(1000);
        // Play starts: the same page, stronger: eases there.
        publish(Some(7), light(a, 0.5));
        at(1000 + 160);
        let mid = current()[0].1;
        assert!(mid > 0.3 && mid < 0.5, "{mid}");
        at(2000);
        assert!((current()[0].1 - 0.5).abs() < 1e-4);
        // Another page: both lights, trading places.
        set_showing(8);
        publish(Some(8), PageLight { color: b, strength: 0.16, height: 360.0 });
        at(2000 + 160);
        let both = current();
        assert_eq!(both.len(), 2);
        assert!(both[0].0.color == a && both[1].0.color == b);
        at(3000);
        let end = current();
        assert!((end[1].1 - 0.16).abs() < 1e-4 && end[0].1.abs() < 1e-4);
        // A page that isn't on top changes nothing.
        publish(Some(7), light(a, 0.9));
        assert!(current()[1].0.color == b);
    }
}
