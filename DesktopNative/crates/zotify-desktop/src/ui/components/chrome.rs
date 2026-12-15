//! A page's frame (ScreenChrome.kt): the ambient glow, the large title, the compact bar that
//! takes over on scroll, and the round corner buttons.

use zui::Color;
use zui::geom::{Point, Rect};
use zui::modifier::{Align, Arrangement, Modifier};
use zui::paint::{Blend, Brush, Fill};
use zui::transition::{Change, ContentTransform, SizeTransform};
use zui::ui::{Ui, hash_key};

use crate::ui::theme::{colors, motion, typography};

/// The room between the window's edges and what's on a page, the same on every page.
pub const SCREEN_GUTTER: f32 = 24.0;

/// A soft wash of [color] across the top of a page, fading into black. Its three page-wide
/// gradients are painted once into an image (zui::paint::fills_image) and copied after that:
/// drawn again for every scroll and page slide, they cost tens of ms a frame. [site]: which
/// glow this is (a new colour there replaces its image).
pub fn ambient_glow_modifier(modifier: Modifier, color: Color, strength: f32, site: u64) -> Modifier {
    modifier.draw_behind(move |d| {
        let (w, h) = d.size;
        let all = Rect::new(0.0, 0.0, w, h);
        let brushes = [
            Brush::radial(
                vec![color.with_alpha(strength), color.with_alpha(strength * 0.3), Color::TRANSPARENT],
                Some(Point::new(w * 0.12, h * 0.02)),
                w * 1.15,
            ),
            Brush::radial(vec![color.with_alpha(strength * 0.5), Color::TRANSPARENT], Some(Point::new(w * 0.95, h * 0.1)), w * 0.7),
            Brush::vertical(vec![Color::TRANSPARENT, colors::BLACK], h * 0.55, h),
        ];
        let fills: Vec<(Rect, Fill)> = brushes.iter().map(|b| (all, b.resolve(w, h))).collect();
        match zui::paint::fills_image(site, w, h, &fills) {
            Some(image) => d.image(image, all, 0.0, 1.0),
            None => {
                for brush in &brushes {
                    d.rect_brush(brush, all, Blend::SrcOver);
                }
            }
        }
    })
}

#[track_caller]
pub fn ambient_glow(ui: &mut Ui, color: Color, strength: f32, modifier: Modifier) {
    // The page (or panel) it's on, and where in it.
    let site = hash_key(&(ui.current_key(), std::panic::Location::caller()));
    ui.leaf(ambient_glow_modifier(modifier, color, strength, site));
}

/// A page's large title, an optional line below (a song count) and an optional [trailing] item
/// level with the title at the right edge.
#[track_caller]
pub fn large_title(ui: &mut Ui, title: &str, subtitle: Option<&str>, modifier: Modifier, trailing: Option<&mut dyn FnMut(&mut Ui)>) {
    let title = title.to_string();
    let subtitle = subtitle.map(str::to_string);
    ui.column(modifier.padding4(SCREEN_GUTTER, 28.0, SCREEN_GUTTER, 0.0), Arrangement::Start, Align::TOP_START, move |ui| {
        ui.row(Modifier::new(), Arrangement::Start, Align::CENTER, move |ui| {
            ui.text(title.as_str(), typography::DISPLAY_MEDIUM, colors::TEXT_PRIMARY, Modifier::new().weight(1.0));
            if let Some(t) = trailing {
                t(ui);
            }
        });
        if let Some(subtitle) = subtitle {
            // "100+ songs" → "12 results": the new line fades up in place of the old.
            let key = hash_key(&subtitle);
            ui.animated_content(
                subtitle,
                key,
                |_, _| {
                    ContentTransform::new(
                        Change::none().fade(motion::fade_in(220, 0)).slide_v(motion::settle().with_threshold(1.0), |h| h / 3),
                        Change::none().fade(motion::fade_out(100)),
                    )
                    .using(Some(SizeTransform { clip: false, ..SizeTransform::default() }))
                },
                Align::CENTER_START,
                Modifier::new(),
                |ui, text| {
                    ui.text(text.as_str(), typography::BODY_MEDIUM, colors::TEXT_SECONDARY, Modifier::new().padding_top(4.0));
                },
            );
        }
    });
}
