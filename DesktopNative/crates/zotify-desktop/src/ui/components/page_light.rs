//! The light at the top of the page showing (its ambient glow), shared with the sidebar beside
//! it, so the glow carries on over the sidebar instead of stopping at the page's edge.
//!
//! Pages publish theirs while they're drawn (strength already scaled by how far they've
//! scrolled); the sidebar reads it when it draws. Over black, a glow at strength s is the same
//! glow at strength 1 drawn at alpha s, so the sidebar keeps each look as one image (painted
//! once) and only changes how strongly it draws it: a new page cross-fades the two images over
//! [FADE_MS], a scroll eases the strength. Neither repaints a gradient.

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
    from: Option<PageLight>,
    to: Option<PageLight>,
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
        if entry_id != Some(v.showing) || v.to == Some(light) {
            return;
        }
        let now = zui::anim::frame_time_ns();
        let e = eased(&v);
        match (v.from, v.to) {
            // The same look while two cross-fade: only where it's heading changes.
            (Some(from), Some(to)) if !same_look(&from, &to) && same_look(&to, &light) => {}
            // The same look (a scroll, play starting): ease from the strength showing now.
            (from, Some(to)) if same_look(&to, &light) => {
                let showing = match from {
                    Some(f) => lerp_f32(f.strength, to.strength, e),
                    None => to.strength * e,
                };
                v.from = Some(PageLight { strength: showing, ..to });
                v.since_ns = now;
            }
            // Another look (another page): cross-fade from the one showing most.
            (from, Some(to)) => {
                v.from = match from {
                    Some(f) if !same_look(&f, &to) && e < 0.5 => Some(PageLight { strength: f.strength * (1.0 - e), ..f }),
                    Some(f) if same_look(&f, &to) => Some(PageLight { strength: lerp_f32(f.strength, to.strength, e), ..to }),
                    Some(_) => Some(PageLight { strength: to.strength * e, ..to }),
                    None => Some(PageLight { strength: to.strength * e, ..to }),
                };
                v.since_ns = now;
            }
            (_, None) => {
                v.from = None;
                v.since_ns = now;
            }
        }
        v.to = Some(light);
        s.set(v);
        zui::request_frame();
    });
}

/// The looks to draw now with how strongly (alpha, 0..1); asks for another frame while
/// they're still easing.
pub fn current() -> Vec<(PageLight, f32)> {
    SHARED.with(|s| {
        let v = s.get();
        let Some(to) = v.to else { return Vec::new() };
        let e = eased(&v);
        if e < 1.0 {
            zui::request_frame();
        }
        match v.from {
            Some(from) if same_look(&from, &to) => vec![(to, lerp_f32(from.strength, to.strength, e))],
            Some(from) => vec![(from, from.strength * (1.0 - e)), (to, to.strength * e)],
            None => vec![(to, to.strength * e)],
        }
    })
}

/// Same colour and size: the same image (only the strength differs).
fn same_look(a: &PageLight, b: &PageLight) -> bool {
    a.color == b.color && a.height == b.height
}

/// How far the change has gone (eased out: most of it at once, then a soft landing).
fn eased(v: &Shared) -> f32 {
    let t = ((zui::anim::frame_time_ns() - v.since_ns) as f32 / 1e6 / FADE_MS).clamp(0.0, 1.0);
    1.0 - (1.0 - t) * (1.0 - t)
}
