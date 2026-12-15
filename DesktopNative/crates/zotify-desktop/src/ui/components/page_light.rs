//! The light at the top of the page showing (its ambient glow), shared with the sidebar beside
//! it, so the glow carries on over the sidebar instead of stopping at the page's edge.
//!
//! Every page on screen (one, or two while one turns into another) says so while it's built,
//! with its place among the pages, and publishes its light; the sidebar reads them when it
//! draws. It mixes them the way the pages are mixed: the pages are opaque, so each covers the
//! ones under it by its cross-fade share times how far it has slid in, and the sidebar draws
//! each light over black (opaque) at that cover, bottom first. So a tab's cross-fade blends
//! the sidebar's light straight from one colour to the other, frame for frame with the page,
//! never through black; a slide blends it as the new page covers the old. A page's own light
//! changing (its colour following a new song, play starting) shows at once, as on the page.

use std::cell::RefCell;
use std::rc::Rc;

use zui::Color;
use zui::transition::ContentLayer;
use zui::ui::Ui;

use crate::ui::navigation::Entry;

/// What a page's ambient glow looks like: its colour, its strength at the centre and the
/// height of the glow area (dp).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct PageLight {
    pub color: Color,
    pub strength: f32,
    pub height: f32,
}

/// A page on screen: its place among the others and its light (None: it has none).
struct Present {
    page: u64,
    layer: Rc<ContentLayer>,
    light: Option<PageLight>,
}

thread_local! {
    static PAGES: RefCell<Vec<Present>> = const { RefCell::new(Vec::new()) };
}

/// The pages are about to be built (again): the ones on screen will say so. Also when the
/// signed-in screen goes (nothing is kept for the next one).
pub fn clear() {
    PAGES.with(|p| p.borrow_mut().clear());
}

/// Page [entry_id] is on screen, built inside the page AnimatedContent (whose layer it reads).
pub fn present(ui: &Ui, entry_id: u64) {
    let Some(layer) = ui.local::<ContentLayer>() else { return };
    PAGES.with(|p| {
        let mut pages = p.borrow_mut();
        pages.retain(|x| x.page != entry_id);
        pages.push(Present { page: entry_id, layer, light: None });
    });
}

/// The page being built (for [publish]).
pub fn page_of(ui: &Ui) -> Option<u64> {
    ui.local::<Entry>().map(|e| e.id)
}

/// A page's light, from page [entry_id].
pub fn publish(entry_id: Option<u64>, light: PageLight) {
    let Some(page) = entry_id else { return };
    PAGES.with(|p| {
        if let Some(x) = p.borrow_mut().iter_mut().find(|x| x.page == page) {
            x.light = Some(light);
        }
    });
}

/// [lights_by_page] without the pages.
#[cfg(test)]
pub fn current() -> Vec<(Option<PageLight>, f32)> {
    lights_by_page().into_iter().map(|(_, light, alpha)| (light, alpha)).collect()
}

/// The lights to draw now, bottom first, each with the page it's from, over black at its
/// alpha (the bottom one whole: a page always fills the page area); asks for another frame
/// while the pages are moving. A page with no light is black (None).
pub fn lights_by_page() -> Vec<(u64, Option<PageLight>, f32)> {
    PAGES.with(|p| {
        let pages = p.borrow();
        let mut order: Vec<&Present> = pages.iter().collect();
        order.sort_by(|a, b| a.layer.rank.0.total_cmp(&b.layer.rank.0).then(a.layer.rank.1.cmp(&b.layer.rank.1)));
        if order.iter().any(|x| x.layer.is_moving()) {
            zui::request_frame();
        }
        let mut out: Vec<(u64, Option<PageLight>, f32)> = Vec::with_capacity(order.len());
        for (i, x) in order.iter().enumerate() {
            // In the 1/256 steps images are blended in: a frame that would look the same draws
            // the same, so the sidebar isn't painted again for nothing (a slide's long tail).
            let alpha = if i == 0 { 1.0 } else { (x.layer.cover() * 256.0).round() / 256.0 };
            if alpha >= 1.0 {
                // Whole: nothing under it shows.
                out.clear();
            }
            if alpha > 0.0 {
                out.push((x.page, x.light, alpha));
            }
        }
        out
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use zui::anim::{Easing, Spec};
    use zui::engine::Engine;
    use zui::modifier::{Align, Modifier};
    use zui::transition::{Change, ContentTransform};

    fn light(color: u32, strength: f32) -> PageLight {
        PageLight { color: Color::argb(color), strength, height: 460.0 }
    }

    /// Pages 1 and 2 with their lights, switched by cross-fade (tab) or slide; [frame] builds
    /// and draws one frame 16 ms after the last and returns the sidebar's lights.
    struct Pages {
        engine: Engine,
        showing: Rc<std::cell::Cell<u64>>,
        slide: Rc<std::cell::Cell<bool>>,
        colors: Rc<RefCell<[u32; 3]>>,
        ns: i64,
    }

    impl Pages {
        fn new() -> Pages {
            zrt::rt::init(|| {});
            Pages {
                engine: Engine::new(Color::BLACK),
                showing: Rc::new(std::cell::Cell::new(1)),
                slide: Rc::new(std::cell::Cell::new(false)),
                colors: Rc::new(RefCell::new([0, 0xFFC8_283C, 0xFF28_5ADC])),
                ns: 0,
            }
        }

        fn frame(&mut self) -> Vec<(Option<PageLight>, f32)> {
            let (showing, slide, colors) = (self.showing.clone(), self.slide.clone(), self.colors.clone());
            let mut build = move |ui: &mut Ui| {
                clear();
                let (slide, colors) = (slide.clone(), colors.clone());
                ui.animated_content(
                    showing.get(),
                    showing.get(),
                    move |_, _| {
                        if slide.get() {
                            ContentTransform::new(Change::none().slide_h(Spec::tween(160, 0, Easing::Linear), |w| w), Change::none())
                        } else {
                            ContentTransform::cross_fade(Spec::tween(160, 0, Easing::Linear))
                        }
                    },
                    Align::TOP_START,
                    Modifier::new().fill_max_size(),
                    move |ui, page: &u64| {
                        present(ui, *page);
                        publish(Some(*page), light(colors.borrow()[*page as usize], 0.3));
                        ui.leaf(Modifier::new().fill_max_size().cached_layer(true).background(Color::BLACK));
                    },
                );
            };
            self.engine.frame(200, 100, 1.0, self.ns, true, &mut build);
            zrt::rt::run_ready();
            self.ns += 16_000_000;
            current()
        }
    }

    #[test]
    fn a_tab_cross_fade_blends_the_lights_with_the_page() {
        let mut pages = Pages::new();
        pages.frame();
        let first = pages.frame();
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].1, 1.0);
        pages.showing.set(2);
        let mut last = 0.0;
        for _ in 0..14 {
            let now = pages.frame();
            if now.len() == 2 {
                assert_eq!(now[0].0.unwrap().color, Color::argb(0xFFC8_283C), "the old light under, whole");
                assert_eq!(now[0].1, 1.0);
                assert!(now[1].1 >= last, "the new light only grows: {} after {last}", now[1].1);
                last = now[1].1;
            }
        }
        assert!(last > 0.0, "a frame with both");
        let end = pages.frame();
        assert_eq!(end.len(), 1);
        assert_eq!(end[0].0.unwrap().color, Color::argb(0xFF28_5ADC));
        assert_eq!(end[0].1, 1.0);
    }

    #[test]
    fn a_song_change_recolours_at_once() {
        let mut pages = Pages::new();
        pages.frame();
        pages.frame();
        pages.colors.borrow_mut()[1] = 0xFF11_AA22;
        let now = pages.frame();
        assert_eq!(now.len(), 1, "no cross-fade");
        assert_eq!(now[0].0.unwrap().color, Color::argb(0xFF11_AA22));
        assert_eq!(now[0].1, 1.0, "never dimmer");
    }

    #[test]
    fn a_slide_blends_the_lights_as_the_page_covers() {
        let mut pages = Pages::new();
        pages.slide.set(true);
        pages.frame();
        pages.frame();
        pages.showing.set(2);
        let mut covers = Vec::new();
        for _ in 0..14 {
            let now = pages.frame();
            if now.len() == 2 {
                covers.push(now[1].1);
            }
        }
        assert!(covers.len() >= 3, "{covers:?}");
        assert!(covers.windows(2).all(|w| w[1] >= w[0]), "covers as it slides in: {covers:?}");
        let end = pages.frame();
        assert_eq!(end.len(), 1);
        assert_eq!(end[0].0.unwrap().color, Color::argb(0xFF28_5ADC));
    }
}
