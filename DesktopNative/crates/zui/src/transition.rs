//! AnimatedVisibility and AnimatedContent, with Compose's rules: each part of a transition
//! (fade, scale, slide, expand/shrink) runs its own animation with its own spec, a change
//! mid-way carries on from where every part is (with its speed), content that leaves stays
//! until its exit is done (in AnimatedContent: until the whole transition is done), and the
//! container's size can follow with a SizeTransform.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use zrt::rt;

use crate::anim::{Anim, AnimEnd, OffsetAnim, STIFFNESS_MEDIUM_LOW, Spec};
use crate::geom::Constraints;
use crate::modifier::{Align, Modifier, align1};
use crate::ui::Ui;

/// The default for parts without a spec of their own (spring(stiffness = MediumLow)).
fn default_spring() -> Spec {
    Spec::spring(1.0, STIFFNESS_MEDIUM_LOW)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    Horizontal,
    Vertical,
}

type OffsetFn = Rc<dyn Fn((i32, i32)) -> (i32, i32)>;

#[derive(Clone)]
struct Fade {
    spec: Spec,
    alpha: f32,
}

#[derive(Clone)]
struct Scale {
    spec: Spec,
    scale: f32,
    origin: (f32, f32),
}

#[derive(Clone)]
struct Slide {
    spec: Spec,
    /// Full size → offset (px).
    offset: OffsetFn,
}

#[derive(Clone)]
struct ChangeSize {
    spec: Spec,
    axis: Axis,
    /// expandFrom / shrinkTowards, as a bias on the axis.
    bias: f32,
    clip: bool,
}

/// How content comes in (EnterTransition) or goes (ExitTransition): the parts it has.
#[derive(Clone, Default)]
pub struct Change {
    fade: Option<Fade>,
    scale: Option<Scale>,
    slide: Option<Slide>,
    size: Option<ChangeSize>,
}

pub type Enter = Change;
pub type Exit = Change;

impl Change {
    pub fn none() -> Change {
        Change::default()
    }

    /// fadeIn / fadeOut (alpha: where it starts or ends; 0 by default).
    pub fn fade(mut self, spec: Spec) -> Change {
        self.fade = Some(Fade { spec, alpha: 0.0 });
        self
    }

    pub fn fade_to(mut self, spec: Spec, alpha: f32) -> Change {
        self.fade = Some(Fade { spec, alpha });
        self
    }

    /// scaleIn / scaleOut around the centre.
    pub fn scale(self, spec: Spec, scale: f32) -> Change {
        self.scale_from(spec, scale, (0.5, 0.5))
    }

    pub fn scale_from(mut self, spec: Spec, scale: f32, origin: (f32, f32)) -> Change {
        self.scale = Some(Scale { spec, scale, origin });
        self
    }

    /// slideInVertically / slideOutVertically: [offset] gets the full height.
    pub fn slide_v(mut self, spec: Spec, offset: impl Fn(i32) -> i32 + 'static) -> Change {
        self.slide = Some(Slide { spec, offset: Rc::new(move |(_, h)| (0, offset(h))) });
        self
    }

    /// slideInHorizontally / slideOutHorizontally: [offset] gets the full width.
    pub fn slide_h(mut self, spec: Spec, offset: impl Fn(i32) -> i32 + 'static) -> Change {
        self.slide = Some(Slide { spec, offset: Rc::new(move |(w, _)| (offset(w), 0)) });
        self
    }

    /// expandVertically / shrinkVertically (from / towards [bias]: -1 top, 1 bottom), clipped.
    pub fn size_v(mut self, spec: Spec, bias: f32) -> Change {
        self.size = Some(ChangeSize { spec, axis: Axis::Vertical, bias, clip: true });
        self
    }

    /// expandHorizontally / shrinkHorizontally (from / towards [bias]: -1 start, 1 end).
    pub fn size_h(mut self, spec: Spec, bias: f32) -> Change {
        self.size = Some(ChangeSize { spec, axis: Axis::Horizontal, bias, clip: true });
        self
    }
}

/// One AnimatedVisibility's state (MutableTransitionState + the transition's animations).
pub struct Visibility {
    target: Cell<bool>,
    present: Cell<bool>,
    /// Content kept after its exit until told (AnimatedContent ends whole transitions).
    hold: Cell<bool>,
    alpha: Anim,
    scale: Anim,
    slide: OffsetAnim,
    /// Size along the changing axis (px) while it changes.
    size: Anim,
    sizing: Cell<bool>,
    full: Cell<Option<(i32, i32)>>,
    /// A start waiting for the content's size (first layout).
    pending: Cell<bool>,
    /// The next start comes from nothing (not from a reversed exit).
    fresh: Cell<bool>,
    enter: RefCell<Change>,
    exit: RefCell<Change>,
    generation: Cell<u64>,
    running: Cell<u32>,
    origin: Cell<(f32, f32)>,
    /// AnimatedContent's cross-fade: how much of this content covers what's drawn under it
    /// (times [alpha]). 1 outside cross-fades.
    mix: Anim,
}

impl Visibility {
    /// [visible]: shown from the start, with no animation.
    pub fn new(visible: bool) -> Rc<Visibility> {
        Rc::new(Visibility {
            target: Cell::new(visible),
            present: Cell::new(visible),
            hold: Cell::new(false),
            alpha: Anim::new(1.0),
            scale: Anim::new(1.0),
            slide: OffsetAnim::new(0.0, 0.0),
            size: Anim::new(0.0),
            sizing: Cell::new(false),
            full: Cell::new(None),
            pending: Cell::new(false),
            fresh: Cell::new(false),
            enter: RefCell::new(Change::none()),
            exit: RefCell::new(Change::none()),
            generation: Cell::new(0),
            running: Cell::new(0),
            origin: Cell::new((0.5, 0.5)),
            mix: Anim::new(1.0),
        })
    }

    pub fn target(&self) -> bool {
        self.target.get()
    }

    /// Whether anything is on screen (entering, shown, or leaving).
    pub fn is_present(&self) -> bool {
        self.present.get()
    }

    /// MutableTransitionState.isIdle.
    pub fn is_idle(&self) -> bool {
        self.running.get() == 0 && !self.pending.get() && !self.mix.is_running()
    }

    /// How opaque the content is drawn now (its fade times its cross-fade share), 0..1.
    pub fn shown_alpha(&self) -> f32 {
        (self.alpha.value() * self.mix.value()).clamp(0.0, 1.0)
    }

    /// How much of what's under it this content hides now, 0..1, leaving its fade out: its
    /// cross-fade share times how far it has slid in (a page half-way across covers half).
    fn cover(&self) -> f32 {
        let (x, y) = self.slide.value();
        let slid = match self.full.get() {
            Some((w, h)) => (x.abs() / w.max(1) as f32).max(y.abs() / h.max(1) as f32),
            None => 0.0,
        };
        (self.mix.value() * (1.0 - slid)).clamp(0.0, 1.0)
    }

    /// MutableTransitionState.currentState: true once fully in (or still leaving).
    pub fn current(&self) -> bool {
        if self.is_idle() { self.target.get() } else { !self.target.get() }
    }

    /// Shows or hides, with the given transitions.
    pub fn set(self: &Rc<Self>, visible: bool, enter: &Change, exit: &Change) {
        *self.enter.borrow_mut() = enter.clone();
        *self.exit.borrow_mut() = exit.clone();
        if self.target.get() == visible {
            return;
        }
        self.target.set(visible);
        if visible && !self.present.get() {
            self.present.set(true);
            // Starts from the enter's initial look.
            let e = enter;
            self.alpha.snap_to(e.fade.as_ref().map(|f| f.alpha).unwrap_or(1.0));
            self.scale.snap_to(e.scale.as_ref().map(|s| s.scale).unwrap_or(1.0));
            if let Some(s) = &e.scale {
                self.origin.set(s.origin);
            }
            self.slide.snap_to(0.0, 0.0);
            self.sizing.set(false);
            self.fresh.set(true);
        }
        match self.full.get() {
            Some(full) => self.start(full),
            None => self.pending.set(true),
        }
        crate::request_frame();
    }

    /// Starts the animations towards the target (the content's full size is known).
    fn start(self: &Rc<Self>, full: (i32, i32)) {
        self.pending.set(false);
        let entering = self.target.get();
        let fresh = self.fresh.replace(false);
        let change = if entering { self.enter.borrow().clone() } else { self.exit.borrow().clone() };
        let along = |axis: Axis| if axis == Axis::Vertical { full.1 } else { full.0 } as f32;
        if fresh {
            // Coming from nothing: the enter's slide and size start where it says.
            if let Some(s) = &change.slide {
                let (x, y) = (s.offset)(full);
                self.slide.snap_to(x as f32, y as f32);
            }
            if change.size.is_some() {
                self.size.snap_to(0.0);
                self.sizing.set(true);
            }
        }
        let mut ends: Vec<AnimEnd> = Vec::new();
        // Fade.
        let (alpha_to, alpha_spec) = match (&change.fade, entering) {
            (Some(f), true) => (1.0, f.spec),
            (Some(f), false) => (f.alpha, f.spec),
            (None, _) => (1.0, default_spring()),
        };
        if self.alpha.value() != alpha_to || self.alpha.is_running() {
            ends.push(self.alpha.animate_to(alpha_to, alpha_spec));
        }
        // Scale.
        let (scale_to, scale_spec) = match (&change.scale, entering) {
            (Some(s), true) => (1.0, s.spec),
            (Some(s), false) => (s.scale, s.spec),
            (None, _) => (1.0, default_spring()),
        };
        if let Some(s) = &change.scale {
            self.origin.set(s.origin);
        }
        if self.scale.value() != scale_to || self.scale.is_running() {
            ends.push(self.scale.animate_to(scale_to, scale_spec));
        }
        // Slide.
        let (slide_to, slide_spec) = match (&change.slide, entering) {
            (Some(s), true) => ((0.0, 0.0), s.spec),
            (Some(s), false) => {
                let (x, y) = (s.offset)(full);
                ((x as f32, y as f32), s.spec)
            }
            (None, _) => ((0.0, 0.0), default_spring()),
        };
        if self.slide.value() != slide_to || self.slide.is_running() {
            ends.push(self.slide.animate_to(slide_to.0, slide_to.1, slide_spec.with_threshold(1.0)));
        }
        // Size.
        match (&change.size, entering) {
            (Some(c), true) => {
                if self.sizing.get() {
                    ends.push(self.size.animate_to(along(c.axis), c.spec.with_threshold(1.0)));
                }
            }
            (Some(c), false) => {
                if !self.sizing.get() {
                    self.size.snap_to(along(c.axis));
                    self.sizing.set(true);
                }
                ends.push(self.size.animate_to(0.0, c.spec.with_threshold(1.0)));
            }
            (None, _) => {
                if self.sizing.get() {
                    let axis = self.size_axis().unwrap_or(Axis::Vertical);
                    ends.push(self.size.animate_to(along(axis), default_spring().with_threshold(1.0)));
                }
            }
        }
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
        self.running.set(self.running.get() + 1);
        let me = self.clone();
        rt::spawn(async move {
            for end in ends {
                end.await;
            }
            me.running.set(me.running.get().saturating_sub(1));
            if me.generation.get() != generation {
                return;
            }
            if me.target.get() {
                me.sizing.set(false);
            } else if !me.hold.get() {
                me.present.set(false);
                me.sizing.set(false);
            }
            crate::request_frame();
        });
    }

    fn size_axis(&self) -> Option<Axis> {
        let e = self.enter.borrow();
        let x = self.exit.borrow();
        e.size.as_ref().or(x.size.as_ref()).map(|c| c.axis)
    }

    fn size_bias(&self) -> f32 {
        let entering = self.target.get();
        let e = self.enter.borrow();
        let x = self.exit.borrow();
        let c = if entering { e.size.as_ref().or(x.size.as_ref()) } else { x.size.as_ref().or(e.size.as_ref()) };
        c.map(|c| c.bias).unwrap_or(1.0)
    }

    fn clips(&self) -> bool {
        let e = self.enter.borrow();
        let x = self.exit.borrow();
        e.size.as_ref().map(|c| c.clip).unwrap_or(false) || x.size.as_ref().map(|c| c.clip).unwrap_or(false)
    }

    /// The modifier that draws the content faded and scaled.
    fn layer(self: &Rc<Self>) -> Modifier {
        let me = self.clone();
        Modifier::new().graphics_layer(move |l, _| {
            l.alpha = me.shown_alpha();
            let s = me.scale.value();
            l.scale_x = s;
            l.scale_y = s;
            l.origin = me.origin.get();
        })
    }

    /// Measures the content (child 0 of a custom layout) and places it: the size it changes
    /// to, where it slides.
    fn measure(self: &Rc<Self>, ctx: &mut crate::tree::CustomLayout, c: Constraints) -> (i32, i32) {
        let full = ctx.measure(0, c);
        self.full.set(Some(full));
        if self.pending.get() {
            self.start(full);
        }
        let mut size = full;
        if self.sizing.get() {
            let v = self.size.value().round().max(0.0) as i32;
            match self.size_axis() {
                Some(Axis::Vertical) => size.1 = v,
                Some(Axis::Horizontal) => size.0 = v,
                None => {}
            }
        }
        let (w, h) = (c.constrain_w(size.0), c.constrain_h(size.1));
        let bias = self.size_bias();
        let (ax, ay) = match (self.sizing.get(), self.size_axis()) {
            (true, Some(Axis::Vertical)) => (0, align1(bias, full.1, size.1)),
            (true, Some(Axis::Horizontal)) => (align1(bias, full.0, size.0), 0),
            _ => (0, 0),
        };
        let (sx, sy) = self.slide.value();
        let (sx, sy) = (sx.round() as i32, sy.round() as i32);
        // Compose centres content that doesn't fit the constraints.
        let cx = (w - size.0) / 2;
        let cy = (h - size.1) / 2;
        ctx.place_slid(0, ax + sx + cx, ay + sy + cy, (sx, sy));
        (w, h)
    }
}

impl Ui<'_> {
    /// AnimatedVisibility(visible, enter, exit): shown at first as [visible], with no animation.
    #[track_caller]
    pub fn animated_visibility(&mut self, visible: bool, enter: &Change, exit: &Change, modifier: Modifier, content: impl FnOnce(&mut Ui)) {
        let state = self.remember(|| Visibility::new(visible));
        state.set(visible, enter, exit);
        self.visibility_node(&state, modifier, content);
    }

    /// AnimatedVisibility(MutableTransitionState(initial)): first made as [initial], then moved
    /// to [visible] — so content that's made visible from the start still animates in.
    #[track_caller]
    pub fn animated_visibility_from(&mut self, initial: bool, visible: bool, enter: &Change, exit: &Change, modifier: Modifier, content: impl FnOnce(&mut Ui)) {
        let state = self.remember(|| Visibility::new(initial));
        state.set(visible, enter, exit);
        self.visibility_node(&state, modifier, content);
    }

    /// AnimatedVisibility(visibleState): [state] is set elsewhere (Visibility::set).
    #[track_caller]
    pub fn visibility_node(&mut self, state: &Rc<Visibility>, modifier: Modifier, content: impl FnOnce(&mut Ui)) {
        if !state.is_present() {
            return;
        }
        let modifier = if state.clips() && state.sizing.get() { modifier.clip_to_bounds() } else { modifier };
        let s = state.clone();
        let layer = state.layer();
        self.custom(
            modifier,
            move |ctx, c| s.measure(ctx, c),
            move |ui| {
                ui.boxed(layer, Align::TOP_START, content);
            },
        );
    }
}

/// SizeTransform: the container's size follows the new content's.
#[derive(Clone, Copy)]
pub struct SizeTransform {
    pub clip: bool,
    pub spec: Spec,
}

impl Default for SizeTransform {
    fn default() -> Self {
        SizeTransform { clip: true, spec: Spec::spring_t(1.0, STIFFNESS_MEDIUM_LOW, 1.0) }
    }
}

/// ContentTransform: how the new content comes in and the old goes.
#[derive(Clone)]
pub struct ContentTransform {
    pub enter: Change,
    pub exit: Change,
    pub z: f32,
    pub size: Option<SizeTransform>,
    /// A true cross-fade over this spec (see [ContentTransform::cross_fade]).
    pub cross_fade: Option<Spec>,
}

impl ContentTransform {
    /// enter togetherWith exit (with the default SizeTransform).
    pub fn new(enter: Change, exit: Change) -> ContentTransform {
        ContentTransform { enter, exit, z: 0.0, size: Some(SizeTransform::default()), cross_fade: None }
    }

    /// A true cross-fade for opaque content (each covers the whole area, e.g. a page on its
    /// background): the new content fades in over the old, which stays whole underneath until
    /// it's covered, so every frame is the old and the new mixed (old × (1 − a) + new × a),
    /// never darker in between as with a fade out and a fade in. Turned round mid-way, what's
    /// over the new target fades away the same way, from where it is.
    pub fn cross_fade(spec: Spec) -> ContentTransform {
        ContentTransform { enter: Change::none(), exit: Change::none(), z: 0.0, size: None, cross_fade: Some(spec) }
    }
    /// `using SizeTransform(...)`.
    pub fn using(mut self, size: Option<SizeTransform>) -> ContentTransform {
        self.size = size;
        self
    }
    pub fn z(mut self, z: f32) -> ContentTransform {
        self.z = z;
        self
    }
}

/// One of an AnimatedContent's contents, as the content itself can see it (provided to it as a
/// local while it's built): where it's drawn among the others and, read while drawing, how much
/// of the ones under it it covers. For things that carry on what the content shows elsewhere
/// (the page's glow over the sidebar) and must change exactly as it does.
pub struct ContentLayer {
    /// Its place in the drawing order (lower first), as of the last build.
    pub rank: (f32, usize),
    vis: Rc<Visibility>,
}

impl ContentLayer {
    /// How much of what's under it it hides now (cross-fade share times how far it has slid
    /// in; its fade out isn't counted).
    pub fn cover(&self) -> f32 {
        self.vis.cover()
    }

    /// Whether it's still changing (a frame later may differ).
    pub fn is_moving(&self) -> bool {
        self.vis.mix.is_running() || self.vis.slide.is_running()
    }
}

struct Entry<S> {
    key: u64,
    state: RefCell<S>,
    vis: Rc<Visibility>,
    z: Cell<f32>,
}

/// Sets each content's share of a cross-fade when [key] becomes the target ([fresh]: it was
/// just added, on top). With [spec]: the target fades in to 1 where it is in the drawing
/// order, what's drawn over it fades out to 0, and what's under it stays as it is (covered
/// once the target is whole). All with the same spec, so the mix always adds up to the whole.
/// Without (a slide or any other change): the target is drawn whole (eased there if it was
/// still part of a cross-fade).
fn cross_fade_shares<S>(entries: &[Rc<Entry<S>>], key: u64, fresh: bool, spec: Option<Spec>) {
    let Some(spec) = spec else {
        // (A fresh one is whole already.)
        if let Some(e) = entries.iter().find(|e| e.key == key)
            && (e.vis.mix.value() < 1.0 || e.vis.mix.is_running())
        {
            track(e.vis.mix.animate_to(1.0, default_spring()));
        }
        return;
    };
    // The order they're drawn in: by zIndex, then the newest last (as the recorder sorts).
    let mut order: Vec<&Rc<Entry<S>>> = entries.iter().collect();
    order.sort_by(|a, b| a.z.get().total_cmp(&b.z.get()));
    let Some(at) = order.iter().position(|e| e.key == key) else { return };
    for (i, e) in order.iter().enumerate() {
        if i == at {
            if fresh {
                e.vis.mix.snap_to(0.0);
            }
            track(e.vis.mix.animate_to(1.0, spec));
        } else if i > at {
            track(e.vis.mix.animate_to(0.0, spec));
        }
    }
}

/// Asks for a frame once [end] lands, so a finished cross-fade lets the old content go.
fn track(end: AnimEnd) {
    rt::spawn(async move {
        end.await;
        crate::request_frame();
    });
}

/// One AnimatedContent's state.
pub struct Content<S> {
    entries: RefCell<Vec<Rc<Entry<S>>>>,
    target: Cell<Option<u64>>,
    transform: RefCell<Option<ContentTransform>>,
    transitioning: Cell<bool>,
    size: OffsetAnimCell,
    last: Cell<Option<(i32, i32)>>,
}

/// The container size animation (px).
struct OffsetAnimCell {
    anim: OffsetAnim,
    active: Cell<bool>,
    to: Cell<(i32, i32)>,
    running: Cell<u32>,
}

impl<S: Clone + 'static> Content<S> {
    fn new() -> Content<S> {
        Content {
            entries: RefCell::new(Vec::new()),
            target: Cell::new(None),
            transform: RefCell::new(None),
            transitioning: Cell::new(false),
            size: OffsetAnimCell { anim: OffsetAnim::new(0.0, 0.0), active: Cell::new(false), to: Cell::new((-1, -1)), running: Cell::new(0) },
            last: Cell::new(None),
        }
    }

    fn idle(&self) -> bool {
        self.size.running.get() == 0 && self.entries.borrow().iter().all(|e| e.vis.is_idle())
    }
}

impl Ui<'_> {
    /// AnimatedContent(targetState, contentKey, transitionSpec, contentAlignment).
    #[track_caller]
    pub fn animated_content<S: Clone + 'static>(
        &mut self,
        target: S,
        key: u64,
        spec: impl Fn(&S, &S) -> ContentTransform,
        align: Align,
        modifier: Modifier,
        content: impl Fn(&mut Ui, &S),
    ) {
        let state: Rc<Content<S>> = self.remember(Content::new);
        // New target?
        match state.target.get() {
            None => {
                let vis = Visibility::new(true);
                state.entries.borrow_mut().push(Rc::new(Entry { key, state: RefCell::new(target.clone()), vis, z: Cell::new(0.0) }));
                state.target.set(Some(key));
            }
            Some(old) if old != key => {
                let previous = state.entries.borrow().iter().find(|e| e.key == old).map(|e| e.state.borrow().clone()).unwrap_or_else(|| target.clone());
                let t = spec(&previous, &target);
                state.target.set(Some(key));
                let existing = state.entries.borrow().iter().find(|e| e.key == key).cloned();
                let fresh = existing.is_none();
                let entry = match existing {
                    Some(e) => {
                        *e.state.borrow_mut() = target.clone();
                        e
                    }
                    None => {
                        let vis = Visibility::new(false);
                        let e = Rc::new(Entry { key, state: RefCell::new(target.clone()), vis, z: Cell::new(0.0) });
                        state.entries.borrow_mut().push(e.clone());
                        e
                    }
                };
                entry.z.set(t.z);
                cross_fade_shares(&state.entries.borrow(), key, fresh, t.cross_fade);
                entry.vis.hold.set(true);
                entry.vis.set(true, &t.enter, &Change::none());
                for e in state.entries.borrow().iter() {
                    if e.key != key {
                        e.vis.hold.set(true);
                        e.vis.set(false, &Change::none(), &t.exit);
                    }
                }
                state.transitioning.set(true);
                if t.size.is_some() {
                    state.size.active.set(true);
                    state.size.to.set((-1, -1));
                    if let Some((w, h)) = state.last.get()
                        && !state.size.anim.is_running()
                    {
                        state.size.anim.snap_to(w as f32, h as f32);
                    }
                }
                *state.transform.borrow_mut() = Some(t);
            }
            Some(_) => {
                if let Some(e) = state.entries.borrow().iter().find(|e| e.key == key) {
                    *e.state.borrow_mut() = target.clone();
                }
            }
        }
        // A finished transition lets the old content go.
        if state.transitioning.get() && state.idle() {
            state.transitioning.set(false);
            state.size.active.set(false);
            state.entries.borrow_mut().retain(|e| e.vis.target());
            for e in state.entries.borrow().iter() {
                e.vis.hold.set(false);
            }
        }
        let transform = state.transform.borrow().clone();
        let clip = state.transitioning.get() && transform.as_ref().and_then(|t| t.size).map(|s| s.clip).unwrap_or(false);
        let modifier = if clip { modifier.clip_to_bounds() } else { modifier };
        let entries: Vec<Rc<Entry<S>>> = state.entries.borrow().iter().filter(|e| e.vis.is_present()).cloned().collect();
        let s = state.clone();
        let target_key = key;
        let size_spec = transform.and_then(|t| t.size).map(|s| s.spec);
        let order: Vec<u64> = entries.iter().map(|e| e.key).collect();
        self.custom(
            modifier,
            move |ctx, c| {
                let mut sizes = Vec::with_capacity(ctx.count());
                let mut target_size = (0, 0);
                for i in 0..ctx.count() {
                    let m = ctx.measure(i, c);
                    if order.get(i) == Some(&target_key) {
                        target_size = m;
                    }
                    sizes.push(m);
                }
                let mw = sizes.iter().map(|s| s.0).max().unwrap_or(0);
                let mh = sizes.iter().map(|s| s.1).max().unwrap_or(0);
                let (w, h) = if s.size.active.get() && s.transitioning.get() {
                    if s.size.to.get() != target_size {
                        s.size.to.set(target_size);
                        if s.last.get().is_none() {
                            s.size.anim.snap_to(mw as f32, mh as f32);
                        }
                        let spec = size_spec.unwrap_or_else(|| SizeTransform::default().spec);
                        let end = s.size.anim.animate_to(target_size.0 as f32, target_size.1 as f32, spec.with_threshold(1.0));
                        s.size.running.set(s.size.running.get() + 1);
                        let me = s.clone();
                        rt::spawn(async move {
                            end.await;
                            me.size.running.set(me.size.running.get().saturating_sub(1));
                            crate::request_frame();
                        });
                    }
                    let (aw, ah) = s.size.anim.value();
                    (c.constrain_w(aw.round() as i32), c.constrain_h(ah.round() as i32))
                } else {
                    (c.constrain_w(mw), c.constrain_h(mh))
                };
                s.last.set(Some((w, h)));
                let (ix, iy) = align.offset(mw, mh, w, h);
                for (i, (cw, ch)) in sizes.iter().enumerate() {
                    let (ox, oy) = align.offset(*cw, *ch, mw, mh);
                    ctx.place(i, ix + ox, iy + oy);
                }
                (w, h)
            },
            |ui| {
                // Higher zIndex is drawn later (the recorder sorts); equal: the newest last.
                for (index, entry) in entries.iter().enumerate() {
                    let e = entry.clone();
                    let z = e.z.get();
                    ui.key(&e.key, |ui| {
                        let current = e.state.borrow().clone();
                        let vis = e.vis.clone();
                        let m = Modifier::new().z_index(z);
                        let layer = Rc::new(ContentLayer { rank: (z, index), vis: vis.clone() });
                        ui.visibility_node(&vis, m, |ui| ui.provide(layer, |ui| content(ui, &current)));
                    });
                }
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use super::ContentTransform;
    use crate::Color;
    use crate::anim::{Easing, Spec};
    use crate::engine::Engine;
    use crate::modifier::{Align, Modifier};

    const COLORS: [Color; 3] = [Color::argb(0xFFFF0000), Color::argb(0xFF00FF00), Color::argb(0xFF0000FF)];

    /// Pages 0, 1, 2 (red, green, blue: opaque, kept as images like the app's pages), shown by
    /// [showing] with a 160 ms linear cross-fade; returns the colour drawn each frame and the
    /// pages built in the last one.
    struct Pages {
        engine: Engine,
        showing: Rc<Cell<u64>>,
        built: Rc<RefCell<Vec<u64>>>,
        ns: i64,
    }

    impl Pages {
        fn new() -> Pages {
            zrt::rt::init(|| {});
            Pages { engine: Engine::new(Color::BLACK), showing: Rc::new(Cell::new(0)), built: Rc::new(RefCell::new(Vec::new())), ns: 0 }
        }

        fn frame(&mut self) -> (u8, u8, u8) {
            let (showing, built) = (self.showing.clone(), self.built.clone());
            built.borrow_mut().clear();
            let mut build = move |ui: &mut crate::ui::Ui| {
                let b = built.clone();
                ui.animated_content(
                    showing.get(),
                    showing.get(),
                    |_, _| ContentTransform::cross_fade(Spec::tween(160, 0, Easing::Linear)),
                    Align::TOP_START,
                    Modifier::new().fill_max_size(),
                    move |ui, page: &u64| {
                        b.borrow_mut().push(*page);
                        ui.leaf(Modifier::new().fill_max_size().cached_layer(true).background(COLORS[*page as usize]));
                    },
                );
            };
            self.engine.frame(100, 100, 1.0, self.ns, true, &mut build);
            zrt::rt::run_ready();
            self.ns += 16_000_000;
            let p = self.engine.renderer.frame().expect("drawn").pixel(50, 50).expect("inside");
            (p.red(), p.green(), p.blue())
        }

        /// Frames until the cross-fade is over; every one must be a whole mix (never darker).
        fn run(&mut self, frames: usize, seen: &mut Vec<(u8, u8, u8)>) {
            for _ in 0..frames {
                let c = self.frame();
                let sum = c.0 as i32 + c.1 as i32 + c.2 as i32;
                assert!((sum - 255).abs() <= 3, "a frame darker (or lighter) than either page: {c:?}");
                if let Some(last) = seen.last() {
                    let step = (c.0 as i32 - last.0 as i32).abs().max((c.1 as i32 - last.1 as i32).abs()).max((c.2 as i32 - last.2 as i32).abs());
                    assert!(step <= 40, "a jump from {last:?} to {c:?}");
                }
                seen.push(c);
            }
        }
    }

    #[test]
    fn a_cross_fade_mixes_the_pages_and_never_dims() {
        let mut pages = Pages::new();
        let mut seen = Vec::new();
        pages.run(2, &mut seen);
        assert_eq!(seen[1], (255, 0, 0));
        pages.showing.set(1);
        pages.run(14, &mut seen);
        assert!(seen.iter().any(|c| c.0 > 60 && c.1 > 60), "frames in between are a mix: {seen:?}");
        assert_eq!(*seen.last().unwrap(), (0, 255, 0));
        assert_eq!(*pages.built.borrow(), vec![1], "the old page has gone");
    }

    #[test]
    fn turned_round_mid_way_it_fades_back_from_where_it_is() {
        let mut pages = Pages::new();
        let mut seen = Vec::new();
        pages.run(2, &mut seen);
        pages.showing.set(1);
        pages.run(5, &mut seen);
        let mid = *seen.last().unwrap();
        assert!(mid.1 > 60 && mid.0 > 60, "half way: {mid:?}");
        pages.showing.set(0);
        pages.run(14, &mut seen);
        assert_eq!(*seen.last().unwrap(), (255, 0, 0));
        assert_eq!(*pages.built.borrow(), vec![0]);
        // A third page while two are mixed: it comes in over the mix.
        pages.showing.set(1);
        pages.run(4, &mut seen);
        pages.showing.set(2);
        pages.run(14, &mut seen);
        assert_eq!(*seen.last().unwrap(), (0, 0, 255));
        assert_eq!(*pages.built.borrow(), vec![2]);
    }
}
