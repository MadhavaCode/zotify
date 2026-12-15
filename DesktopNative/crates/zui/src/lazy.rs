//! Lazy lists and grids (LazyColumn, LazyRow, LazyVerticalGrid): only the items on screen are
//! built. Scrolling follows Compose's LazyListMeasure: a first visible item and an offset into
//! it, items placed from there, the end of the list never left blank while scrolled.
//!
//! Items are built before layout from the state left by the last layout (plus an estimate for
//! sizes not yet seen). When layout finds it needs items that weren't built, it says so and the
//! frame builds again (at most a couple of times), so nothing is ever missing on screen.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use crate::anim::{Anim, End, OffsetAnim, Spec};
use crate::geom::{Constraints, INF};
use crate::modifier::{Arrangement, Mod, PaddingValues};
use crate::paint::Op;
use crate::tree::{NodeId, Tree};

pub type Key = u64;

/// How an item animates (Modifier.animateItem): None = that part off.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ItemAnimation {
    pub fade_in: Option<Spec>,
    pub placement: Option<Spec>,
    pub fade_out: Option<Spec>,
}

/// One visible item after layout.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ItemInfo {
    pub index: usize,
    pub key: Key,
    /// Main-axis offset from the viewport start (px).
    pub offset: i32,
    pub size: i32,
}

/// LazyListLayoutInfo.
#[derive(Clone, Debug, Default)]
pub struct LayoutInfo {
    pub visible: Vec<ItemInfo>,
    pub total: usize,
    pub viewport: (i32, i32),
    pub before_padding: i32,
    pub after_padding: i32,
    pub vertical: bool,
    /// Lines just past the ones on screen whose sizes are known from earlier layouts (one entry
    /// per line: its first item before the screen, its last after), so a wheel step aims at
    /// their real edges.
    pub beyond: Vec<ItemInfo>,
}

impl LayoutInfo {
    fn main_viewport(&self) -> i32 {
        if self.vertical { self.viewport.1 } else { self.viewport.0 }
    }

    /// The scroll distances (px, from where the list is now) that put an edge where the list
    /// may rest: the gap before a line at the viewport's far edge (a vertical list's bottom,
    /// just above the player bar: the row there ends whole and the next one hasn't begun; a
    /// horizontal one's start), the list's very top (padding shown), its very end. Known lines
    /// exactly; past them, one line pitch at a time, covering lo..hi.
    /// Also the top and the end, when they're laid out (nothing lies past them).
    fn rest_edges(&self, lo: f32, hi: f32) -> (Vec<f32>, Option<f32>, Option<f32>) {
        let all = || self.visible.iter().chain(self.beyond.iter());
        let mut starts: Vec<i32> = all().map(|i| i.offset).collect();
        starts.sort_unstable();
        starts.dedup();
        let (Some(first), Some(last)) = (all().min_by_key(|i| i.index), all().max_by_key(|i| i.index)) else {
            return (Vec::new(), None, None);
        };
        // Line starts, then moved to where they meet: the viewport's bottom (vertical) or start.
        let shift = if self.vertical { self.main_viewport() as f32 } else { 0.0 };
        let (lo, hi) = (lo + shift, hi + shift);
        let mut edges: Vec<f32> = starts.iter().map(|&o| o as f32).collect();
        let top = (first.index == 0).then(|| (first.offset - self.before_padding) as f32);
        let end =
            (last.index + 1 == self.total).then(|| ((last.offset + last.size + self.after_padding - self.main_viewport()) as f32).max(top.unwrap_or(0.0)));
        // Beyond the lines laid out: steps of the nearest known pitch.
        let pitch = |a: i32, b: i32, fallback: i32| ((b - a).max(fallback)).max(1) as f32;
        if end.is_none()
            && let Some(&l) = starts.last()
        {
            let p = if starts.len() >= 2 { pitch(starts[starts.len() - 2], l, 1) } else { (last.size.max(1)) as f32 };
            let mut e = l as f32 + p;
            for _ in 0..500 {
                if e > hi + p {
                    break;
                }
                edges.push(e);
                e += p;
            }
        }
        if top.is_none()
            && let Some(&f) = starts.first()
        {
            let p = if starts.len() >= 2 { pitch(f, starts[1], 1) } else { (first.size.max(1)) as f32 };
            let mut e = f as f32 - p;
            for _ in 0..500 {
                if e < lo - p {
                    break;
                }
                edges.push(e);
                e -= p;
            }
        }
        for e in edges.iter_mut() {
            *e -= shift;
        }
        edges.extend(top);
        edges.extend(end);
        // Nothing past the ends.
        edges.retain(|&e| top.is_none_or(|t| e >= t - 0.5) && end.is_none_or(|n| e <= n + 0.5));
        (edges, top, end)
    }
}

struct ItemAnim {
    placement: Rc<OffsetAnim>,
    alpha: Rc<Anim>,
}

/// An item removed from the list that fades out where it was (drawn from its last frame).
pub struct Disappearing {
    pub key: Key,
    pub offset: i32,
    pub cross: i32,
    pub ops: Rc<Vec<Op>>,
    pub alpha: Rc<Anim>,
}

thread_local! {
    static SETTLED: Cell<u64> = const { Cell::new(0) };
    /// Whether an item became an image since the last [settle_items].
    static ITEM_IMAGES: Cell<bool> = const { Cell::new(false) };
}

/// The window is quiet: items kept as images since they faded in are drawn straight again
/// from the next frame (their images go; nothing moves, so the next fade makes new ones).
/// True if any item became an image since the last time (then a frame is worth drawing).
pub fn settle_items() -> bool {
    SETTLED.with(|s| s.set(s.get() + 1));
    ITEM_IMAGES.with(|i| i.replace(false))
}

/// An item became an image ([LazyState::cached_items]).
pub(crate) fn item_image_made() {
    ITEM_IMAGES.with(|i| i.set(true));
}

/// The current [settle_items] count.
pub(crate) fn settled_count() -> u64 {
    SETTLED.with(Cell::get)
}

/// LazyListState / LazyGridState.
pub struct LazyState {
    first_index: Cell<usize>,
    first_offset: Cell<i32>,
    first_key: Cell<Option<Key>>,
    pending: Cell<f32>,
    request: Cell<Option<(usize, i32)>>,
    pub(crate) info: RefCell<LayoutInfo>,
    sizes: RefCell<HashMap<Key, i32>>,
    can_back: Cell<bool>,
    can_forward: Cell<bool>,
    /// Items layout asked for that weren't built (indices).
    want: Cell<Option<(usize, usize)>>,
    anims: RefCell<HashMap<Key, ItemAnim>>,
    last_positions: RefCell<HashMap<Key, i32>>,
    last_keys: RefCell<HashSet<Key>>,
    pub(crate) laid_out_once: Cell<bool>,
    pub(crate) snapshots: RefCell<HashMap<Key, (Rc<Vec<Op>>, i32, i32, ItemAnimation)>>,
    pub(crate) disappearing: RefCell<Vec<Disappearing>>,
    /// Items kept as images (they faded in, and stay images while they're drawn, until the
    /// window is quiet: [settle_items]).
    pub(crate) cached_items: RefCell<HashSet<Key>>,
    /// The [settle_items] count when [cached_items] was last emptied.
    pub(crate) settled_at: Cell<u64>,
    scroll_anim: RefCell<Option<Rc<Anim>>>,
    scroll_job: RefCell<Option<zrt::rt::Job>>,
    scroll_target: Cell<f32>,
    scroll_done: Cell<f32>,
    in_progress: Cell<u32>,
    /// Columns at the last layout (a grid's items share lines: planning counts that).
    columns: Cell<usize>,
}

impl Default for LazyState {
    fn default() -> Self {
        Self::new(0, 0)
    }
}

impl LazyState {
    pub fn new(index: usize, offset: i32) -> LazyState {
        LazyState {
            first_index: Cell::new(index),
            first_offset: Cell::new(offset),
            first_key: Cell::new(None),
            pending: Cell::new(0.0),
            request: Cell::new(None),
            info: RefCell::new(LayoutInfo::default()),
            sizes: RefCell::new(HashMap::new()),
            can_back: Cell::new(false),
            can_forward: Cell::new(false),
            want: Cell::new(None),
            columns: Cell::new(1),
            anims: RefCell::new(HashMap::new()),
            last_positions: RefCell::new(HashMap::new()),
            last_keys: RefCell::new(HashSet::new()),
            laid_out_once: Cell::new(false),
            snapshots: RefCell::new(HashMap::new()),
            disappearing: RefCell::new(Vec::new()),
            cached_items: RefCell::new(HashSet::new()),
            settled_at: Cell::new(SETTLED.with(Cell::get)),
            scroll_anim: RefCell::new(None),
            scroll_job: RefCell::new(None),
            scroll_target: Cell::new(0.0),
            scroll_done: Cell::new(0.0),
            in_progress: Cell::new(0),
        }
    }

    pub fn first_visible_index(&self) -> usize {
        self.first_index.get()
    }
    pub fn first_visible_offset(&self) -> i32 {
        self.first_offset.get()
    }
    pub fn layout_info(&self) -> std::cell::Ref<'_, LayoutInfo> {
        self.info.borrow()
    }
    pub fn can_scroll_backward(&self) -> bool {
        self.can_back.get()
    }
    pub fn can_scroll_forward(&self) -> bool {
        self.can_forward.get()
    }
    pub fn is_scroll_in_progress(&self) -> bool {
        self.in_progress.get() > 0
    }

    /// Scrolls by [delta] px on the next layout (positive: towards the end).
    pub fn scroll_by(&self, delta: f32) {
        self.pending.set(self.pending.get() + delta);
        crate::request_frame();
    }

    /// scrollToItem / requestScrollToItem.
    pub fn scroll_to_item(&self, index: usize, offset: i32) {
        self.cancel_scroll_animation();
        self.request.set(Some((index, offset)));
        self.pending.set(0.0);
        crate::request_frame();
    }

    /// requestScrollToItem(firstVisibleItemIndex, firstVisibleItemScrollOffset) after a
    /// dispatchRawDelta in the same frame: keeps the first item's index where it is (not
    /// following its key) while a scroll by [scroll_by] still waiting is applied on top.
    pub fn pin_scroll(&self) {
        self.request.set(Some((self.first_index.get(), self.first_offset.get())));
        crate::request_frame();
    }

    fn cancel_scroll_animation(&self) {
        if let Some(job) = self.scroll_job.borrow_mut().take() {
            job.cancel();
            self.in_progress.set(self.in_progress.get().saturating_sub(1));
        }
        self.scroll_anim.borrow_mut().take();
    }

    /// The mouse wheel: small steps apply at once, bigger ones glide (scroll.rs); steps that
    /// arrive meanwhile extend the glide.
    pub fn wheel(self: &Rc<Self>, delta: f32, scale: f32) {
        if delta.abs() < 6.0 * scale && self.scroll_anim.borrow().is_none() {
            self.scroll_by(delta);
            return;
        }
        let existing = self.scroll_anim.borrow().clone();
        let anim = match existing {
            Some(a) => a,
            None => {
                let a = Rc::new(Anim::new(0.0));
                self.scroll_target.set(0.0);
                self.scroll_done.set(0.0);
                *self.scroll_anim.borrow_mut() = Some(a.clone());
                self.in_progress.set(self.in_progress.get() + 1);
                a
            }
        };
        // Where the glide was heading (from the layout on screen), and where it heads now: the
        // edge between two lines nearest where the step would land, at least one line on, so a
        // glide never stops part-way into a row.
        let ahead = self.scroll_target.get() - self.scroll_done.get() + self.pending.get();
        let landing = self.landing(ahead, ahead + delta);
        let target = self.scroll_target.get() + (landing - ahead);
        self.scroll_target.set(target);
        let this = Rc::downgrade(self);
        let a = anim.clone();
        let job = zrt::rt::spawn(async move {
            let end = a.animate_to(target, crate::scroll::wheel_glide()).await;
            if let Some(state) = this.upgrade()
                && end == End::Finished
            {
                state.scroll_anim.borrow_mut().take();
                state.scroll_job.borrow_mut().take();
                state.in_progress.set(state.in_progress.get().saturating_sub(1));
                // Whatever of the glide the layout hasn't taken yet still applies.
                let left = a.value() - state.scroll_done.get();
                state.pending.set(state.pending.get() + left);
                state.settle_on_edge(target.signum());
                crate::request_frame();
            }
        });
        if let Some(old) = self.scroll_job.borrow_mut().replace(job) {
            old.cancel();
        }
        crate::request_frame();
    }

    /// The rest edge nearest [to] that lies beyond [from] in the direction of travel ([to]
    /// itself if none is known).
    fn landing(&self, from: f32, to: f32) -> f32 {
        let dir = (to - from).signum();
        let info = self.info.borrow();
        let (edges, top, end) = info.rest_edges(from.min(to), from.max(to));
        let landing = edges.into_iter().filter(|e| (e - from) * dir > 0.5).min_by(|a, b| (a - to).abs().total_cmp(&(b - to).abs())).unwrap_or(to);
        // Never aimed past an end (the list would stop there anyway).
        let landing = top.map_or(landing, |t| landing.max(t));
        end.map_or(landing, |n| landing.min(n))
    }

    /// After a wheel glide: if it came to rest between two edges (lines nobody had measured yet
    /// turned out a different size), a short glide on to the next one in its direction.
    fn settle_on_edge(self: &Rc<Self>, dir: f32) {
        let ahead = self.pending.get();
        let correction = {
            let info = self.info.borrow();
            let reach = info.main_viewport() as f32;
            let (edges, top, end) = info.rest_edges(ahead - reach, ahead + reach);
            // Where the list will really be (it can't pass its ends).
            let at = top.map_or(ahead, |t| ahead.max(t));
            let at = end.map_or(at, |n| at.min(n));
            // On in the direction it was going (never back where it came from).
            edges.into_iter().map(|e| e - at).filter(|c| c * dir > -0.5).min_by(|a, b| a.abs().total_cmp(&b.abs())).filter(|c| c.abs() > 0.5)
        };
        if let Some(c) = correction {
            self.animate_scroll_by(c, Spec::tween(220, 0, crate::anim::linear_out_slow_in()));
        }
    }

    /// Moves the glide forward (called each frame before layout).
    fn take_scroll(&self) -> f32 {
        let mut delta = self.pending.replace(0.0);
        if let Some(anim) = self.scroll_anim.borrow().as_ref() {
            let v = anim.value();
            delta += v - self.scroll_done.get();
            self.scroll_done.set(v);
        }
        delta
    }

    /// animateScrollToItem(index): scrolls there (Zotify only uses it to go to the top, and a
    /// quick glide is what it looks like when close; far away it jumps near first, as Compose).
    pub fn animate_scroll_to_item(self: &Rc<Self>, index: usize) {
        let info = self.info.borrow().clone();
        let first = self.first_index.get();
        let near = info.visible.iter().find(|i| i.index == index).map(|i| i.offset - info.before_padding);
        match near {
            Some(distance) if first.abs_diff(index) < 100 => {
                let this = self.clone();
                let anim = Rc::new(Anim::new(0.0));
                self.cancel_scroll_animation();
                *self.scroll_anim.borrow_mut() = Some(anim.clone());
                self.scroll_done.set(0.0);
                self.scroll_target.set(distance as f32);
                self.in_progress.set(self.in_progress.get() + 1);
                let job = zrt::rt::spawn(async move {
                    let end = anim.animate_to(distance as f32, Spec::default_spring()).await;
                    if end == End::Finished {
                        this.scroll_anim.borrow_mut().take();
                        this.scroll_job.borrow_mut().take();
                        this.in_progress.set(this.in_progress.get().saturating_sub(1));
                    }
                });
                *self.scroll_job.borrow_mut() = Some(job);
                crate::request_frame();
            }
            _ => self.scroll_to_item(index, 0),
        }
    }
}

impl LazyState {
    /// Stops a glide or fling where it is (a drag taking hold).
    pub fn stop_scroll(&self) {
        self.cancel_scroll_animation();
    }

    /// Lets go of a drag moving at [velocity] px/s (towards the end): the list carries on and
    /// slows to a stop, starting at the finger's speed.
    pub fn fling(self: &Rc<Self>, velocity: f32) {
        const GLIDE_MS: i32 = 700;
        // linear-out-slow-in starts at 5× its average speed: the distance that matches.
        let velocity = velocity.clamp(-8000.0, 8000.0);
        let distance = velocity * GLIDE_MS as f32 / 1000.0 / 5.0;
        if distance.abs() < 1.0 {
            return;
        }
        self.animate_scroll_by(distance, Spec::tween(GLIDE_MS, 0, crate::anim::linear_out_slow_in()));
    }

    /// animateScrollBy(delta, spec).
    pub fn animate_scroll_by(self: &Rc<Self>, delta: f32, spec: Spec) {
        let this = self.clone();
        let anim = Rc::new(Anim::new(0.0));
        self.cancel_scroll_animation();
        *self.scroll_anim.borrow_mut() = Some(anim.clone());
        self.scroll_done.set(0.0);
        // A wheel step arriving meanwhile carries on from where this one is heading.
        self.scroll_target.set(delta);
        self.in_progress.set(self.in_progress.get() + 1);
        let job = zrt::rt::spawn(async move {
            let end = anim.animate_to(delta, spec).await;
            if end == End::Finished {
                this.scroll_anim.borrow_mut().take();
                this.scroll_job.borrow_mut().take();
                this.in_progress.set(this.in_progress.get().saturating_sub(1));
                crate::request_frame();
            }
        });
        *self.scroll_job.borrow_mut() = Some(job);
        crate::request_frame();
    }
}

/// Columns of a grid (GridCells).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GridCells {
    /// As many columns of at least this many dp as fit.
    Adaptive(f32),
    Fixed(usize),
}

/// What a lazy node knows after its build.
pub struct LazyNode {
    pub state: Rc<LazyState>,
    pub vertical: bool,
    pub padding: PaddingValues,
    pub arrangement: Arrangement,
    /// Cross-axis spacing between grid columns.
    pub cross_arrangement: Arrangement,
    pub grid: Option<GridCells>,
    pub total: usize,
    pub keys: Vec<Key>,
    /// For grids: whether each item spans the whole line.
    pub full_span: Vec<bool>,
    /// The built items: (index, child node).
    pub built: RefCell<Vec<(usize, NodeId)>>,
    /// Indices that were built.
    pub range: (usize, usize),
    /// Per child: shown after layout, its alpha and placement offset (main axis).
    pub placed: RefCell<HashMap<NodeId, (f32, (f32, f32))>>,
    pub item_animations: RefCell<HashMap<usize, ItemAnimation>>,
}

impl LazyNode {
    /// Which items to build this frame, from the last layout (and a pending scroll).
    pub fn plan(state: &LazyState, total: usize, keys: &[Key], full_span: &[bool], vertical: bool) -> (usize, usize) {
        let _ = vertical;
        if total == 0 {
            return (0, 0);
        }
        if let Some((a, b)) = state.want.take() {
            return (a.min(total), b.min(total));
        }
        let info = state.info.borrow();
        let viewport = if vertical { info.viewport.1 } else { info.viewport.0 };
        let viewport = if viewport <= 0 { 2000 } else { viewport };
        // Keep the first item by key when the data moved under it.
        let mut first = state.first_index.get().min(total - 1);
        if let Some((index, _)) = state.request.get() {
            first = index.min(total - 1);
        } else if let Some(key) = state.first_key.get()
            && keys.get(first) != Some(&key)
            && let Some(found) = keys.iter().position(|k| *k == key)
        {
            first = found;
        }
        let sizes = state.sizes.borrow();
        let average = if sizes.is_empty() { 48 } else { (sizes.values().map(|v| *v as i64).sum::<i64>() / sizes.len() as i64) as i32 };
        // A grid cell takes a share of its line (planning per item as if each were a line
        // built a fifth of the screen, and layout needed pass after pass for the rest).
        let columns = state.columns.get().max(1) as i32;
        let size_of = |i: usize| {
            let size = keys.get(i).and_then(|k| sizes.get(k)).copied().unwrap_or(average).max(1);
            if full_span.get(i).copied().unwrap_or(true) { size } else { (size / columns).max(1) }
        };
        let pending = state.pending.get() + state.scroll_anim.borrow().as_ref().map(|a| a.target() - state.scroll_done.get()).unwrap_or(0.0);
        // Room before: a screen's worth when scrolling back, a few items otherwise.
        let mut start = first;
        let mut room = if pending < 0.0 { -pending as i32 + viewport / 2 } else { 0 } + info.before_padding.max(0) + 1;
        while start > 0 && room > 0 {
            start -= 1;
            room -= size_of(start);
        }
        let mut end = first;
        let mut fill = viewport + pending.max(0.0) as i32 + state.first_offset.get().max(0) + viewport / 2;
        while end < total && fill > 0 {
            fill -= size_of(end);
            end += 1;
        }
        (start, end.max((first + 1).min(total)))
    }
}

struct Lines<'a> {
    tree: &'a mut Tree,
    lazy: &'a LazyNode,
    built: HashMap<usize, NodeId>,
    line_starts: Vec<usize>,
    total: usize,
    cell_sizes: Vec<i32>,
    cross_avail: i32,
    vertical: bool,
    measured: HashMap<usize, (i32, i32)>,
    missing: Option<(usize, usize)>,
}

impl Lines<'_> {
    fn count(&self) -> usize {
        self.line_starts.len()
    }

    fn items(&self, l: usize) -> std::ops::Range<usize> {
        let start = self.line_starts[l];
        let end = self.line_starts.get(l + 1).copied().unwrap_or(self.total);
        start..end
    }

    /// Measures line [l] (its items); None when one of them wasn't built.
    fn size(&mut self, l: usize) -> Option<i32> {
        let mut main = 0;
        let mut ok = true;
        for (col, i) in self.items(l).enumerate() {
            let Some(&child) = self.built.get(&i) else {
                self.missing = Some(match self.missing {
                    Some((a, b)) => (a.min(i), b.max(i + 1)),
                    None => (i, i + 1),
                });
                ok = false;
                continue;
            };
            let s = match self.measured.get(&i) {
                Some(s) => *s,
                None => {
                    let cross = if self.lazy.grid.is_some() {
                        let w = if self.lazy.full_span.get(i).copied().unwrap_or(false) {
                            self.cross_avail
                        } else {
                            self.cell_sizes.get(col).copied().unwrap_or(self.cross_avail)
                        };
                        (w, w)
                    } else {
                        (0, self.cross_avail)
                    };
                    let cc = if self.vertical {
                        Constraints { min_w: cross.0, max_w: cross.1, min_h: 0, max_h: INF }
                    } else {
                        Constraints { min_w: 0, max_w: INF, min_h: cross.0, max_h: cross.1 }
                    };
                    let s = self.tree.measure(child, cc);
                    self.measured.insert(i, s);
                    s
                }
            };
            main = main.max(if self.vertical { s.1 } else { s.0 });
        }
        if ok { Some(main) } else { None }
    }
}

/// Measures a lazy node: lays out its built items from the scroll position.
pub fn measure(tree: &mut Tree, id: NodeId, lazy: &Rc<LazyNode>, c: Constraints) -> (i32, i32) {
    let state = &lazy.state;
    let vertical = lazy.vertical;
    let scale = tree.scale;
    let px = |dp: f32| (dp * scale).round() as i32;
    let (before, after) = if vertical { (px(lazy.padding.top), px(lazy.padding.bottom)) } else { (px(lazy.padding.start), px(lazy.padding.end)) };
    let (cross_before, cross_after) = if vertical { (px(lazy.padding.start), px(lazy.padding.end)) } else { (px(lazy.padding.top), px(lazy.padding.bottom)) };
    let spacing = px(lazy.arrangement.spacing_dp());
    let main_max = if vertical { c.max_h } else { c.max_w };
    let cross_max = if vertical { c.max_w } else { c.max_h };
    let cross_avail = if cross_max == INF { INF } else { (cross_max - cross_before - cross_after).max(0) };
    let viewport = if main_max == INF { i32::MAX / 4 } else { main_max };

    let columns = match lazy.grid {
        None => 1,
        Some(GridCells::Fixed(n)) => n.max(1),
        Some(GridCells::Adaptive(min_dp)) => {
            let gap = px(lazy.cross_arrangement.spacing_dp());
            let min = px(min_dp).max(1);
            (((cross_avail + gap) / (min + gap)).max(1)) as usize
        }
    };
    state.columns.set(columns);
    let cross_gap = px(lazy.cross_arrangement.spacing_dp());
    let cell_sizes: Vec<i32> = if lazy.grid.is_some() {
        let without = (cross_avail - cross_gap * (columns as i32 - 1)).max(0);
        let slot = without / columns as i32;
        let rem = without % columns as i32;
        (0..columns).map(|i| slot + if (i as i32) < rem { 1 } else { 0 }).collect()
    } else {
        vec![cross_avail]
    };
    let total = lazy.total;
    let (line_of, line_starts) = grid_lines(total, columns, &lazy.full_span, lazy.grid.is_some());
    let built: HashMap<usize, NodeId> = lazy.built.borrow().iter().copied().collect();
    let keys = &lazy.keys;

    let mut lines =
        Lines { tree, lazy, built, line_starts, total, cell_sizes: cell_sizes.clone(), cross_avail, vertical, measured: HashMap::new(), missing: None };
    let line_count = lines.count();

    // Where to start: a requested item, the first item's key, or the old index.
    let (mut first_line, mut offset) = if let Some((index, off)) = state.request.get() {
        (line_of.get(index.min(total.saturating_sub(1))).copied().unwrap_or(0), off)
    } else {
        let mut first = state.first_index.get();
        if let Some(key) = state.first_key.get()
            && keys.get(first) != Some(&key)
            && let Some(found) = keys.iter().position(|k| *k == key)
        {
            first = found;
        }
        (line_of.get(first.min(total.saturating_sub(1))).copied().unwrap_or(0), state.first_offset.get())
    };
    let delta = state.take_scroll();
    let requested = delta.round() as i32;
    // How far the content really moved (scrolling clamps at both ends).
    let mut consumed = requested;
    offset += requested;
    let mut placed_lines: Vec<(usize, i32)> = Vec::new();
    let mut ok = true;
    if line_count > 0 {
        first_line = first_line.min(line_count - 1);
        while offset < 0 && first_line > 0 {
            first_line -= 1;
            match lines.size(first_line) {
                Some(s) => offset += s + spacing,
                None => {
                    ok = false;
                    break;
                }
            }
        }
        if ok && offset < 0 {
            consumed -= offset;
            offset = 0;
        }
        while ok {
            match lines.size(first_line) {
                Some(s) if offset >= s + spacing + before && first_line + 1 < line_count => {
                    offset -= s + spacing;
                    first_line += 1;
                }
                Some(_) => break,
                None => ok = false,
            }
        }
        let fill = |lines: &mut Lines, first_line: usize, offset: i32, out: &mut Vec<(usize, i32)>| -> Option<i32> {
            out.clear();
            let mut pos = before - offset;
            let mut l = first_line;
            while l < line_count && (pos < viewport || out.is_empty()) {
                let s = lines.size(l)?;
                out.push((l, s));
                pos += s + spacing;
                l += 1;
            }
            Some(pos - spacing)
        };
        if ok {
            match fill(&mut lines, first_line, offset, &mut placed_lines) {
                None => ok = false,
                Some(end) => {
                    let at_end = placed_lines.last().is_some_and(|(l, _)| l + 1 == line_count);
                    if at_end && end + after < viewport && (first_line > 0 || offset > 0) && main_max != INF {
                        let mut shift = viewport - (end + after);
                        while ok && shift > 0 {
                            if offset >= shift {
                                offset -= shift;
                                consumed -= shift;
                                shift = 0;
                            } else {
                                shift -= offset;
                                consumed -= offset;
                                offset = 0;
                                if first_line == 0 {
                                    break;
                                }
                                first_line -= 1;
                                match lines.size(first_line) {
                                    Some(s) => offset = s + spacing,
                                    None => ok = false,
                                }
                            }
                        }
                        if ok && fill(&mut lines, first_line, offset, &mut placed_lines).is_none() {
                            ok = false;
                        }
                    }
                }
            }
        }
        // Lines showing in the before-padding area, ahead of the first line.
        if ok {
            let mut pos = before - offset;
            let mut l = first_line;
            while pos > 0 && l > 0 {
                l -= 1;
                match lines.size(l) {
                    Some(s) => {
                        pos -= s + spacing;
                        placed_lines.insert(0, (l, s));
                    }
                    None => {
                        ok = false;
                        break;
                    }
                }
            }
        }
    }

    if !ok {
        // Build again with the items layout wants (with what's built), keeping the state;
        // the scroll applies once everything is there.
        let (a, b) = lines.missing.unwrap_or((0, total.min(1)));
        let (ra, rb) = lazy.range;
        state.want.set(Some((a.min(ra), b.max(rb).max(a + 1))));
        state.pending.set(state.pending.get() + delta);
        lines.tree.rebuild = true;
        return if vertical { (c.min_w, c.constrain_h(viewport)) } else { (c.constrain_w(viewport), c.min_h) };
    }
    // The lines just past the end are measured too, but not placed or drawn (LazyList's
    // prefetch): what they load at their size, like covers, is ready before they scroll in.
    if main_max != INF {
        let mut room = viewport / 2;
        let mut l = placed_lines.last().map(|(l, _)| l + 1).unwrap_or(line_count);
        while l < line_count && room > 0 && lines.items(l).all(|i| lines.built.contains_key(&i)) {
            match lines.size(l) {
                Some(s) => room -= s + spacing,
                None => break,
            }
            l += 1;
        }
    }
    // LazyListState.onScroll: a fraction of a pixel left over is kept for the next scroll (slow
    // scrolls still move, a pixel at a time); a bigger leftover (the list's end) is dropped.
    let left = delta - consumed as f32;
    if left.abs() <= 0.5 {
        state.pending.set(state.pending.get() + left);
    }

    let measured = std::mem::take(&mut lines.measured);
    let line_starts = lines.line_starts.clone();
    let built = std::mem::take(&mut lines.built);
    let tree = lines.tree;

    // Positions of the placed lines.
    let first_pos = before - offset;
    let mut positions: Vec<(usize, i32, i32)> = Vec::new();
    let mut pos = first_pos;
    for (l, s) in placed_lines.iter().filter(|(l, _)| *l >= first_line) {
        positions.push((*l, pos, *s));
        pos += s + spacing;
    }
    let mut pos = first_pos;
    for (l, s) in placed_lines.iter().rev().filter(|(l, _)| *l < first_line) {
        pos -= s + spacing;
        positions.push((*l, pos, *s));
    }
    positions.sort_by_key(|p| p.0);

    let animations = lazy.item_animations.borrow();
    let last_positions = state.last_positions.borrow().clone();
    let last_keys = state.last_keys.borrow().clone();
    let had_layout = state.laid_out_once.get();
    let mut visible = Vec::new();
    let mut placed = HashMap::new();
    let mut new_positions = HashMap::new();
    let mut max_cross = 0;
    let mut content_end = 0;
    for (l, pos, s) in &positions {
        let start = line_starts[*l];
        let end = line_starts.get(l + 1).copied().unwrap_or(total);
        let mut cross = cross_before;
        for (col, i) in (start..end).enumerate() {
            let Some(&child) = built.get(&i) else {
                continue;
            };
            let size = measured.get(&i).copied().unwrap_or((0, 0));
            let main_size = if vertical { size.1 } else { size.0 };
            let cross_size = if vertical { size.0 } else { size.1 };
            let key = keys.get(i).copied().unwrap_or(i as u64);
            tree.nodes[child].pos = if vertical { (cross, *pos) } else { (*pos, cross) };
            let mut alpha = 1.0;
            let mut shift = (0.0, 0.0);
            if let Some(spec) = animations.get(&i) {
                let mut anims = state.anims.borrow_mut();
                let entry = anims.entry(key).or_insert_with(|| ItemAnim { placement: Rc::new(OffsetAnim::new(0.0, 0.0)), alpha: Rc::new(Anim::new(1.0)) });
                if let Some(placement) = spec.placement
                    && let Some(old) = last_positions.get(&key)
                {
                    // Only a new layout position starts a glide (LazyLayoutItemAnimator): while
                    // one runs, the item's layout position stays put and the glide carries on.
                    // It starts from where the item showed last frame, moved by this frame's scroll.
                    let moved = *old - consumed != *pos;
                    let visual_old = *old as f32 + main_of(entry.placement.value(), vertical) - consumed as f32;
                    let d = visual_old - *pos as f32;
                    if moved && d.abs() >= 0.5 {
                        let (dx, dy) = if vertical { (0.0, d) } else { (d, 0.0) };
                        entry.placement.snap_to(dx, dy);
                        let anim = entry.placement.clone();
                        zrt::rt::spawn(async move {
                            anim.animate_to(0.0, 0.0, placement).await;
                        });
                    } else if moved {
                        // Moved to just where it shows: nothing left to glide.
                        entry.placement.snap_to(0.0, 0.0);
                    }
                }
                if let Some(fade) = spec.fade_in
                    && had_layout
                    && !last_keys.contains(&key)
                {
                    entry.alpha.snap_to(0.0);
                    let anim = entry.alpha.clone();
                    zrt::rt::spawn(async move {
                        anim.animate_to(1.0, fade).await;
                    });
                }
                alpha = entry.alpha.value();
                shift = entry.placement.value();
            }
            placed.insert(child, (alpha, shift));
            new_positions.insert(key, *pos);
            state.sizes.borrow_mut().insert(key, main_size);
            visible.push(ItemInfo { index: i, key, offset: *pos, size: main_size });
            max_cross = max_cross.max(cross + cross_size - cross_before);
            cross += cell_sizes.get(col).copied().unwrap_or(cross_size) + cross_gap;
        }
        content_end = content_end.max(pos + s);
    }
    drop(animations);
    // Items removed from the data fade out where they were.
    let key_set: HashSet<Key> = keys.iter().copied().collect();
    {
        let mut snapshots = state.snapshots.borrow_mut();
        let mut disappearing = state.disappearing.borrow_mut();
        for d in disappearing.iter_mut() {
            d.offset -= consumed;
        }
        for (key, (ops, pos, cross, spec)) in snapshots.iter() {
            if !key_set.contains(key)
                && let Some(fade) = spec.fade_out
                && !disappearing.iter().any(|d| d.key == *key)
            {
                let alpha = Rc::new(Anim::new(1.0));
                let a = alpha.clone();
                zrt::rt::spawn(async move {
                    a.animate_to(0.0, fade).await;
                });
                disappearing.push(Disappearing { key: *key, offset: *pos - consumed, cross: *cross, ops: ops.clone(), alpha });
            }
        }
        snapshots.retain(|k, _| key_set.contains(k));
        disappearing.retain(|d| !key_set.contains(&d.key) && (d.alpha.value() > 0.0 || d.alpha.is_running()));
    }
    state.anims.borrow_mut().retain(|k, _| key_set.contains(k));
    {
        let mut sizes = state.sizes.borrow_mut();
        if sizes.len() > keys.len() * 2 + 64 {
            sizes.retain(|k, _| key_set.contains(k));
        }
    }
    let first_index = line_starts.get(first_line).copied().unwrap_or(0);
    state.first_index.set(first_index);
    state.first_offset.set(offset);
    state.first_key.set(keys.get(first_index).copied());
    state.request.set(None);
    state.can_back.set(first_line > 0 || offset > 0);
    state.can_forward.set(positions.last().is_some_and(|(l, _, _)| l + 1 < line_count) || content_end + after > viewport);
    *state.last_positions.borrow_mut() = new_positions;
    *state.last_keys.borrow_mut() = key_set;
    state.laid_out_once.set(true);
    *lazy.placed.borrow_mut() = placed;

    let used = if main_max == INF { content_end + after } else { (content_end + after).min(viewport) };
    let cross_size = max_cross + cross_before + cross_after;
    let (w, h) = if vertical { (c.constrain_w(cross_size), c.constrain_h(used)) } else { (c.constrain_w(used), c.constrain_h(cross_size)) };
    let beyond = known_lines_beyond(state, &visible, &line_of, &lines.line_starts, keys, total, spacing, viewport);
    *state.info.borrow_mut() = LayoutInfo { visible, total, viewport: (w, h), before_padding: before, after_padding: after, vertical, beyond };
    let _ = id;
    (w, h)
}

/// The lines within two screens before and after the ones laid out whose sizes earlier layouts
/// left behind (stopping at the first unknown one), with where they'd be.
#[allow(clippy::too_many_arguments)]
fn known_lines_beyond(
    state: &LazyState,
    visible: &[ItemInfo],
    line_of: &[usize],
    line_starts: &[usize],
    keys: &[Key],
    total: usize,
    spacing: i32,
    viewport: i32,
) -> Vec<ItemInfo> {
    let mut out = Vec::new();
    let (Some(first), Some(last)) = (visible.iter().min_by_key(|i| i.index), visible.iter().max_by_key(|i| i.index)) else {
        return out;
    };
    let sizes = state.sizes.borrow();
    let items = |l: usize| line_starts[l]..line_starts.get(l + 1).copied().unwrap_or(total);
    let size = |l: usize| items(l).filter_map(|i| keys.get(i).and_then(|k| sizes.get(k)).copied()).max();
    let reach = viewport.saturating_mul(2);
    let (Some(&first_line), Some(&last_line)) = (line_of.get(first.index), line_of.get(last.index)) else {
        return out;
    };
    let mut pos = first.offset;
    let mut l = first_line;
    while l > 0 && first.offset - pos < reach {
        l -= 1;
        let Some(s) = size(l) else { break };
        pos -= s + spacing;
        out.push(ItemInfo { index: items(l).start, key: 0, offset: pos, size: s });
    }
    let last_size = visible.iter().filter(|i| line_of.get(i.index) == Some(&last_line)).map(|i| i.size).max().unwrap_or(last.size);
    let mut pos = last.offset + last_size + spacing;
    let mut l = last_line + 1;
    while l < line_starts.len() && pos - last.offset < reach {
        let Some(s) = size(l) else { break };
        out.push(ItemInfo { index: items(l).end - 1, key: 0, offset: pos, size: s });
        pos += s + spacing;
        l += 1;
    }
    out
}

fn main_of(v: (f32, f32), vertical: bool) -> f32 {
    if vertical { v.1 } else { v.0 }
}

/// For each item its line, and each line's first item.
fn grid_lines(total: usize, columns: usize, full_span: &[bool], grid: bool) -> (Vec<usize>, Vec<usize>) {
    let mut line_of = Vec::with_capacity(total);
    let mut starts = Vec::new();
    if !grid {
        for i in 0..total {
            line_of.push(i);
            starts.push(i);
        }
        return (line_of, starts);
    }
    let mut col = 0;
    for i in 0..total {
        let full = full_span.get(i).copied().unwrap_or(false);
        if full || col == 0 || col >= columns {
            if col != 0 || starts.is_empty() || full {
                starts.push(i);
            }
            col = 0;
        }
        if starts.is_empty() {
            starts.push(i);
        }
        line_of.push(starts.len() - 1);
        col = if full { columns } else { col + 1 };
    }
    (line_of, starts)
}

/// Item animation settings attached to an item's root modifier.
pub fn item_animation_of(mods: &[Mod]) -> Option<ItemAnimation> {
    mods.iter().find_map(|m| match m {
        Mod::AnimateItem(a) => Some(*a),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // A 630 px viewport: not a whole number of 60 px rows, so the bottom edge and the rows'
    // own edges differ.
    fn lines(first_index: usize, first_offset: i32, count: usize, size: i32, gap: i32, total: usize) -> LayoutInfo {
        let visible =
            (0..count).map(|n| ItemInfo { index: first_index + n, key: Key::default(), offset: first_offset + n as i32 * (size + gap), size }).collect();
        LayoutInfo { visible, total, viewport: (800, 630), before_padding: 0, after_padding: 16, vertical: true, beyond: Vec::new() }
    }

    fn landing(info: LayoutInfo, from: f32, to: f32) -> f32 {
        let state = LazyState::new(0, 0);
        *state.info.borrow_mut() = info;
        state.landing(from, to)
    }

    /// Where the viewport's bottom edge falls inside a row after scrolling [by] (0 = in the gap
    /// before a row: the row above ends whole).
    fn bottom_in_row(first_offset: i32, by: f32) -> i32 {
        (630 + by as i32 - first_offset).rem_euclid(60)
    }

    #[test]
    fn wheel_steps_stop_with_the_bottom_between_rows() {
        // 60 px rows, the first one 20 px above the top.
        let info = || lines(5, -20, 12, 56, 4, 100);
        for (from, to) in [(0.0, 95.0), (0.0, 30.0), (0.0, -95.0), (100.0, 195.0), (0.0, 990.0)] {
            let at = landing(info(), from, to);
            assert_eq!(bottom_in_row(-20, at), 0, "{from} -> {to} landed at {at}");
            assert!((at - from) * (to - from) > 0.0, "it moves the way the wheel turned");
        }
        assert_eq!(landing(info(), 0.0, 95.0), 70.0, "the nearest such place");
        assert_eq!(landing(info(), 0.0, -95.0), -110.0);
    }

    #[test]
    fn wheel_steps_stop_at_the_ends() {
        // The last rows: the end is a resting place, nothing past it.
        let end = lines(85, 0, 15, 56, 4, 100);
        assert_eq!(landing(end, 0.0, 400.0), (14 * 60 + 56 + 16 - 630) as f32);
        // The top: padding shown, nothing above it.
        let mut top = lines(0, 30, 10, 56, 4, 100);
        top.before_padding = 30;
        assert_eq!(landing(top, 0.0, -95.0), 0.0);
    }

    #[test]
    fn lines_seen_before_give_their_real_edges() {
        // Song rows on screen; above them a 450 px header laid out earlier (its size is known).
        let mut info = lines(1, 0, 10, 56, 4, 100);
        info.beyond.push(ItemInfo { index: 0, key: 0, offset: -454, size: 450 });
        info.before_padding = 56;
        assert_eq!(landing(info.clone(), 0.0, -95.0), -90.0);
        assert_eq!(landing(info, -454.0, -549.0), -510.0, "then the very top, padding shown");
    }

    #[test]
    fn grid_lines_count_once() {
        let mut info = lines(0, 0, 0, 0, 0, 40);
        for line in 0..4 {
            for col in 0..5 {
                info.visible.push(ItemInfo { index: line * 5 + col, key: Key::default(), offset: line as i32 * 250, size: 240 });
            }
        }
        // The bottom (630) meets the fourth line's start (750).
        assert_eq!(landing(info.clone(), 0.0, 95.0), 120.0);
        // A horizontal list (a shelf) rests with a tile's start at its start.
        info.vertical = false;
        info.viewport = (630, 800);
        assert_eq!(landing(info, 0.0, 95.0), 250.0);
    }

    use crate::Color;
    use crate::engine::Engine;
    use crate::modifier::Modifier;
    use crate::ui::{LazyConfig, Ui};

    /// A column of 50 rows, 40 px each, on a 1× screen.
    fn rows(state: &Rc<LazyState>, row: impl Fn(&mut Ui, usize) + Clone + 'static) -> impl FnMut(&mut Ui) {
        let state = state.clone();
        move |ui: &mut Ui| {
            let items: Vec<usize> = (0..50).collect();
            let row = row.clone();
            ui.lazy(LazyConfig::column(&state), Modifier::new().fill_max_size(), |scope| {
                scope.items(&items[..], |i| *i, move |ui, i| row(ui, *i));
            });
        }
    }

    #[test]
    fn slow_scrolls_keep_the_fraction() {
        let mut engine = Engine::new(Color::BLACK);
        let state = Rc::new(LazyState::new(0, 0));
        let mut build = rows(&state, |ui, _| {
            ui.leaf(Modifier::new().fill_max_width().height(40.0));
        });
        engine.frame(200, 200, 1.0, 0, true, &mut build);
        // 0.4 px a frame: rounds to nothing each time, but the list must still creep.
        for (frame, expected) in [(1, 0), (2, 1), (3, 1), (4, 2), (5, 2)] {
            state.scroll_by(0.4);
            engine.frame(200, 200, 1.0, frame * 16_000_000, true, &mut build);
            assert_eq!(state.first_visible_offset(), expected, "after {frame} steps of 0.4 px");
        }
    }

    #[test]
    fn items_glide_to_their_new_place_and_arrive() {
        zrt::rt::init(|| {});
        const RED: Color = Color::argb(0xFFFF0000);
        const GREEN: Color = Color::argb(0xFF00FF00);
        let mut engine = Engine::new(Color::BLACK);
        let state = Rc::new(LazyState::new(0, 0));
        let first_height = Rc::new(std::cell::Cell::new(40.0f32));
        let h = first_height.clone();
        // Row 0 grows; the rows below glide down to make room (animateItem placement).
        let mut build = rows(&state, move |ui, i| {
            let glide = ItemAnimation { fade_in: None, placement: Some(crate::anim::Spec::default_spring()), fade_out: None };
            let m = Modifier::new().fill_max_width().animate_item(glide);
            ui.leaf(if i == 0 { m.height(h.get()).background(RED) } else { m.height(40.0).background(GREEN) });
        });
        let mut ns = 0;
        let mut frame = |engine: &mut Engine| {
            engine.frame(100, 400, 1.0, ns, true, &mut build);
            zrt::rt::run_ready();
            ns += 16_000_000;
        };
        frame(&mut engine);
        first_height.set(100.0);
        frame(&mut engine);
        // Just after the change, row 1 still shows near its old place (40..80) …
        let pixel = |engine: &Engine, y: u32| {
            let p = engine.renderer.frame().expect("drawn").pixel(50, y).expect("inside");
            (p.red(), p.green())
        };
        assert_eq!(pixel(&engine, 50), (0, 255), "row 1 starts the glide where it was");
        // … and a second later it has arrived below the grown row (100..140).
        for _ in 0..60 {
            frame(&mut engine);
        }
        assert_eq!(pixel(&engine, 90), (255, 0), "row 0 is 100 px tall");
        assert_eq!(pixel(&engine, 120), (0, 255), "row 1 arrived at 100..140");
    }

    #[test]
    fn rows_just_past_the_end_are_measured_and_marked_off_screen() {
        // 200 px shows rows 0..5; half a screen more (rows 5..8) is measured but not drawn.
        let mut engine = Engine::new(Color::BLACK);
        let state = Rc::new(LazyState::new(0, 0));
        let seen: Rc<std::cell::RefCell<Vec<(usize, Option<crate::geom::Constraints>, bool)>>> = Rc::new(std::cell::RefCell::new(Vec::new()));
        let s = seen.clone();
        let mut build = rows(&state, move |ui, i| {
            let s = s.clone();
            ui.box_with_known_constraints(Modifier::new().fill_max_width().height(40.0), crate::modifier::Align::TOP_START, move |_, c| {
                s.borrow_mut().push((i, c, crate::building_offscreen()));
            });
        });
        engine.frame(100, 200, 1.0, 0, true, &mut build);
        let last: std::collections::HashMap<usize, (bool, bool)> =
            seen.borrow().iter().map(|(i, c, off)| (*i, (c.is_some_and(|c| c.max_w == 100), *off))).collect();
        for i in 0..5 {
            assert_eq!(last.get(&i), Some(&(true, false)), "row {i} is on screen, with its size");
        }
        for i in 5..8 {
            assert_eq!(last.get(&i), Some(&(true, true)), "row {i} is read ahead: sized, off screen");
        }
        let shown: Vec<usize> = state.layout_info().visible.iter().map(|v| v.index).collect();
        assert_eq!(shown, vec![0, 1, 2, 3, 4], "only the rows on screen are placed");
    }

    #[test]
    fn a_raised_item_draws_over_the_next_ones() {
        const RED: Color = Color::argb(0xFFFF0000);
        const GREEN: Color = Color::argb(0xFF00FF00);
        let mut engine = Engine::new(Color::BLACK);
        let state = Rc::new(LazyState::new(0, 0));
        // Row 0 is pushed 20 px down over row 1, and lifted with zIndex.
        let mut build = rows(&state, |ui, i| {
            let m = Modifier::new().fill_max_width().height(40.0);
            let m = if i == 0 { m.z_index(1.0).offset(0.0, 20.0).background(RED) } else { m.background(GREEN) };
            ui.leaf(m);
        });
        engine.frame(100, 200, 1.0, 0, true, &mut build);
        let frame = engine.renderer.frame().expect("drawn");
        let at = |y: u32| {
            let p = frame.pixel(50, y).expect("inside");
            (p.red(), p.green())
        };
        assert_eq!(at(50), (255, 0), "row 0 over row 1 where they overlap");
        assert_eq!(at(70), (0, 255), "row 1 below the overlap");
    }

    #[test]
    fn grid_lines_fill_columns_and_full_spans() {
        // 0 full, 1 2 3 | 4 (3 columns), 5 full, 6
        let full = vec![true, false, false, false, false, true, false];
        let (line_of, starts) = grid_lines(7, 3, &full, true);
        assert_eq!(starts, vec![0, 1, 4, 5, 6]);
        assert_eq!(line_of, vec![0, 1, 1, 1, 2, 3, 4]);
    }
}
