//! Mouse-wheel scrolling: one notch moves 3 × √(viewport size) px along the axis (Shift swaps
//! the axes), as Compose desktop does on Linux. A step of 6 dp or more glides there: quick to
//! start, landing softly over [WHEEL_GLIDE_MS]; a notch arriving mid-glide carries on from where
//! it is. Smaller steps (touchpads) move at once. And verticalScroll / horizontalScroll.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use zrt::rt::{self, Job};

use crate::anim::{Anim, End, Spec};
use crate::geom::{Constraints, INF};
use crate::input::{PointerEvent, PointerKind};
use crate::lazy::LazyState;
use crate::modifier::Modifier;

/// AWT's lines per notch on Linux.
const LINES_PER_NOTCH: f32 = 3.0;

/// How long a wheel step glides (linear-out-slow-in: most of the way at once, then a soft
/// landing).
pub(crate) const WHEEL_GLIDE_MS: i32 = 600;

/// The glide for a wheel step.
pub(crate) fn wheel_glide() -> Spec {
    Spec::tween(WHEEL_GLIDE_MS, 0, crate::anim::linear_out_slow_in())
}

/// The px a wheel event scrolls along each axis over an area of [size] (positive: towards the
/// end).
pub fn wheel_delta(e: &PointerEvent) -> (f32, f32) {
    let (mut dx, mut dy) = e.scroll;
    if e.mods.shift {
        std::mem::swap(&mut dx, &mut dy);
    }
    if e.precise {
        return (dx, dy);
    }
    (dx * LINES_PER_NOTCH * e.size.0.sqrt(), dy * LINES_PER_NOTCH * e.size.1.sqrt())
}

/// ScrollState for verticalScroll / horizontalScroll.
pub struct ScrollState {
    value: Cell<f32>,
    max: Cell<f32>,
    glide: RefCell<Option<Rc<Anim>>>,
    glide_target: Cell<f32>,
    glide_done: Cell<f32>,
    job: RefCell<Option<Job>>,
}

impl ScrollState {
    pub fn new() -> Rc<ScrollState> {
        Rc::new(ScrollState {
            value: Cell::new(0.0),
            max: Cell::new(0.0),
            glide: RefCell::new(None),
            glide_target: Cell::new(0.0),
            glide_done: Cell::new(0.0),
            job: RefCell::new(None),
        })
    }

    pub fn value(&self) -> f32 {
        self.value.get()
    }

    pub fn max_value(&self) -> f32 {
        self.max.get()
    }

    /// Scrolls by [delta] px; returns what it used.
    pub fn scroll_by(&self, delta: f32) -> f32 {
        let old = self.value.get();
        let new = (old + delta).clamp(0.0, self.max.get());
        if new != old {
            self.value.set(new);
            crate::request_frame();
        }
        new - old
    }

    fn can_scroll(&self, delta: f32) -> bool {
        (delta > 0.0 && self.value.get() < self.max.get()) || (delta < 0.0 && self.value.get() > 0.0)
    }

    fn wheel(self: &Rc<Self>, delta: f32, scale: f32) {
        if delta.abs() < 6.0 * scale && self.glide.borrow().is_none() {
            self.scroll_by(delta);
            return;
        }
        let existing = self.glide.borrow().clone();
        let anim = match existing {
            Some(a) => a,
            None => {
                let a = Rc::new(Anim::new(0.0));
                self.glide_target.set(0.0);
                self.glide_done.set(0.0);
                *self.glide.borrow_mut() = Some(a.clone());
                a
            }
        };
        let target = self.glide_target.get() + delta;
        self.glide_target.set(target);
        let this = Rc::downgrade(self);
        let a = anim.clone();
        let job = rt::spawn(async move {
            let end = a.animate_to(target, wheel_glide()).await;
            if let Some(state) = this.upgrade() {
                state.apply_glide();
                if end == End::Finished {
                    state.glide.borrow_mut().take();
                    state.job.borrow_mut().take();
                }
            }
        });
        if let Some(old) = self.job.borrow_mut().replace(job) {
            old.cancel();
        }
        crate::request_frame();
    }

    /// Moves the glide forward (each layout).
    fn apply_glide(&self) {
        let v = match self.glide.borrow().as_ref() {
            Some(a) => a.value(),
            None => return,
        };
        let step = v - self.glide_done.get();
        self.glide_done.set(v);
        self.scroll_by(step);
    }
}

impl Modifier {
    /// verticalScroll(state): the content is measured as tall as it wants and scrolled.
    pub fn vertical_scroll(self, state: &Rc<ScrollState>, scale: f32) -> Modifier {
        self.scroll(state, scale, true)
    }

    /// horizontalScroll(state).
    pub fn horizontal_scroll(self, state: &Rc<ScrollState>, scale: f32) -> Modifier {
        self.scroll(state, scale, false)
    }

    fn scroll(self, state: &Rc<ScrollState>, scale: f32, vertical: bool) -> Modifier {
        let wheel_state = state.clone();
        let place_state = state.clone();
        self.pointer_input(move |e| {
            if e.kind != PointerKind::Scroll || e.consumed {
                return;
            }
            let (dx, dy) = wheel_delta(e);
            let d = if vertical { dy } else { dx };
            if d != 0.0 && wheel_state.can_scroll(d) {
                wheel_state.wheel(d, scale);
                e.consume();
            }
        })
        .clip_to_bounds()
        .layout(
            move |c: Constraints| {
                if vertical { Constraints { max_h: INF, min_h: 0, ..c } } else { Constraints { max_w: INF, min_w: 0, ..c } }
            },
            move |c: Constraints, (w, h)| {
                let (vw, vh) = (c.constrain_w(w), c.constrain_h(h));
                let max = if vertical { (h - vh).max(0) } else { (w - vw).max(0) } as f32;
                place_state.max.set(max);
                place_state.apply_glide();
                if place_state.value.get() > max {
                    place_state.value.set(max);
                }
                let v = place_state.value.get().round() as i32;
                ((vw, vh), if vertical { (0, -v) } else { (-v, 0) })
            },
        )
    }

    /// The wheel for a lazy list (Modifier.scrollable on LazyColumn/LazyRow).
    pub fn lazy_wheel(self, state: &Rc<LazyState>, vertical: bool, scale: f32) -> Modifier {
        let state = state.clone();
        self.pointer_input(move |e| {
            if e.kind != PointerKind::Scroll || e.consumed {
                return;
            }
            let (dx, dy) = wheel_delta(e);
            let d = if vertical { dy } else { dx };
            let can = (d > 0.0 && state.can_scroll_forward()) || (d < 0.0 && state.can_scroll_backward());
            if d != 0.0 && can {
                state.wheel(d, scale);
                e.consume();
            }
        })
    }
}
