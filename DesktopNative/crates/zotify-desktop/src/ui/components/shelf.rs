//! A titled row of tiles scrolling sideways (Shelf.kt): Home's album shelves, an artist's
//! albums. The mouse wheel scrolls the page, so the shelf slides by dragging: press anywhere on
//! it and pull sideways; let go and it carries on at your speed, slowing to a stop. A press
//! that hardly moves is still a click on the tile under it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use zui::input::{Button, Cursor, PointerKind};
use zui::lazy::LazyState;
use zui::modifier::{Align, Arrangement, Modifier, PaddingValues};
use zui::ui::{LazyConfig, LazyScope, Ui};
use zui::velocity::VelocityTracker;

use crate::ui::components::chrome::SCREEN_GUTTER;
use crate::ui::navigation::kept;
use crate::ui::theme::{colors, typography};

/// How far (dp) a press moves sideways before it's a drag rather than a click.
const DRAG_SLOP: f32 = 6.0;

/// A drag in progress on a shelf.
#[derive(Default)]
struct Drag {
    /// Where the primary button went down (window px), while it's down.
    start: Cell<Option<f32>>,
    last: Cell<f32>,
    dragging: Cell<bool>,
    velocity: RefCell<VelocityTracker>,
}

#[track_caller]
pub fn shelf<'b>(ui: &mut Ui, title: &str, modifier: Modifier, content: impl FnOnce(&mut LazyScope<'b>)) {
    // rememberLazyListState is saveable: where the shelf was scrolled to survives it leaving
    // the screen (scrolled past, or a page opened over it), kept with the page.
    let state: Rc<LazyState> = (*kept(ui, &format!("shelf:{title}"), || Rc::new(LazyState::new(0, 0)))).clone();
    let drag: Rc<Drag> = (*ui.remember(|| Rc::new(Drag::default()))).clone();
    let slop = DRAG_SLOP * ui.scale();
    ui.column(modifier, Arrangement::Start, Align::TOP_START, |ui| {
        // As tall as when it had ‹ › beside the title, so the shelves keep their spacing.
        let m = Modifier::new().fill_max_width().padding4(SCREEN_GUTTER, 40.0, SCREEN_GUTTER, 12.0).height(36.0);
        ui.row(m, Arrangement::Start, Align::CENTER, |ui| {
            ui.text(title, typography::HEADLINE_SMALL, colors::TEXT_PRIMARY, Modifier::new().weight(1.0));
        });
        let config = LazyConfig::row(&state).padding(PaddingValues::hv(SCREEN_GUTTER, 0.0)).spaced(20.0);
        let (s, d) = (state.clone(), drag.clone());
        // Seen before the tiles: once it's a drag, the moves and the release are taken, so the
        // tile under the press doesn't click.
        let dragging = drag.dragging.get();
        let m = Modifier::new()
            .pointer_input_initial(move |e| match e.kind {
                PointerKind::Press if e.button == Some(Button::Primary) && e.inside && !e.consumed => {
                    s.stop_scroll();
                    d.start.set(Some(e.window.x));
                    d.last.set(e.window.x);
                    d.dragging.set(false);
                    let mut v = d.velocity.borrow_mut();
                    v.reset();
                    v.add(e.time_ms, e.window.x);
                }
                PointerKind::Move => {
                    let Some(start) = d.start.get() else { return };
                    let x = e.window.x;
                    if !d.dragging.get() && (x - start).abs() > slop {
                        d.dragging.set(true);
                        // Picked up past the slop: the row jumps to the finger, not lags behind it.
                        d.last.set(start);
                        zui::request_frame();
                    }
                    if d.dragging.get() {
                        e.consume();
                        s.scroll_by(d.last.get() - x);
                        d.last.set(x);
                        d.velocity.borrow_mut().add(e.time_ms, x);
                    }
                }
                PointerKind::Release if e.button == Some(Button::Primary) => {
                    if d.start.take().is_some() && d.dragging.replace(false) {
                        e.consume();
                        let mut v = d.velocity.borrow_mut();
                        v.add(e.time_ms, e.window.x);
                        let speed = v.velocity();
                        s.fling(-speed);
                        zui::request_frame();
                    }
                }
                PointerKind::Cancel => {
                    d.start.set(None);
                    d.dragging.set(false);
                }
                _ => {}
            })
            .then_if(dragging, |m| m.cursor(Cursor::Grabbing));
        ui.lazy(config, m, content);
    });
}
