//! A titled row of tiles scrolling sideways (Shelf.kt): Home's album shelves, an artist's
//! albums. The mouse wheel scrolls the page, so the shelf has ‹ › beside its title to page
//! through it, each lit only while there's more that way.

use std::rc::Rc;

use zui::lazy::LazyState;
use zui::modifier::{Align, Arrangement, Modifier, PaddingValues};
use zui::ui::{LazyConfig, LazyScope, Ui};

use crate::assets::Icon;
use crate::ui::components::buttons::{IconButton, icon_circle_button};
use crate::ui::components::chrome::SCREEN_GUTTER;
use crate::ui::navigation::kept;
use crate::ui::theme::{colors, motion, typography};

#[track_caller]
pub fn shelf<'b>(ui: &mut Ui, title: &str, modifier: Modifier, content: impl FnOnce(&mut LazyScope<'b>)) {
    // rememberLazyListState is saveable: where the shelf was scrolled to survives it leaving
    // the screen (scrolled past, or a page opened over it), kept with the page.
    let state: Rc<LazyState> = (*kept(ui, &format!("shelf:{title}"), || Rc::new(LazyState::new(0, 0)))).clone();
    ui.column(modifier, Arrangement::Start, Align::TOP_START, |ui| {
        let m = Modifier::new().fill_max_width().padding4(SCREEN_GUTTER, 40.0, SCREEN_GUTTER - 8.0, 12.0);
        ui.row(m, Arrangement::Start, Align::CENTER, |ui| {
            ui.text(title, typography::HEADLINE_SMALL, colors::TEXT_PRIMARY, Modifier::new().weight(1.0));
            let back = ui.animate_float(if state.can_scroll_backward() { 1.0 } else { 0.0 }, motion::fade_in(180, 0));
            let forward = ui.animate_float(if state.can_scroll_forward() { 1.0 } else { 0.0 }, motion::fade_in(180, 0));
            ui.row(Modifier::new(), Arrangement::spaced_by(4.0), Align::TOP_START, |ui| {
                // A page is the shelf's width, less a tile, so where you were stays in view.
                let page = |s: &LazyState| s.layout_info().viewport.0 as f32 * 0.8;
                let s = state.clone();
                icon_circle_button(
                    ui,
                    IconButton::new(Icon::ArrowBack).size(36.0, 20.0).tint(colors::TEXT_SECONDARY).enabled(state.can_scroll_backward()),
                    Modifier::new().graphics_layer(move |l, _| l.alpha = 0.25 + 0.75 * back),
                    move || s.animate_scroll_by(-page(&s), motion::settle()),
                );
                let s = state.clone();
                icon_circle_button(
                    ui,
                    IconButton::new(Icon::ArrowForward).size(36.0, 20.0).tint(colors::TEXT_SECONDARY).enabled(state.can_scroll_forward()),
                    Modifier::new().graphics_layer(move |l, _| l.alpha = 0.25 + 0.75 * forward),
                    move || s.animate_scroll_by(page(&s), motion::settle()),
                );
            });
        });
        let config = LazyConfig::row(&state).padding(PaddingValues::hv(SCREEN_GUTTER, 0.0)).spaced(20.0);
        ui.lazy(config, Modifier::new(), content);
    });
}
