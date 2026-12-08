//! Building a frame: Compose-like functions that add nodes, remember state across frames by
//! position (call site and order, or explicit keys), run effects after the frame, and provide
//! values down the tree.

use std::any::{Any, TypeId};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::future::Future;
use std::hash::{Hash, Hasher as _};
use std::panic::Location;
use std::rc::Rc;

use zrt::rt::{self, Job};

use crate::anim::{Anim, ColorAnim, Spec};
use crate::color::Color;
use crate::geom::Constraints;
use crate::lazy::{GridCells, Key, LazyNode, LazyState, item_animation_of};
use crate::modifier::{Align, Arrangement, Modifier, PaddingValues};
use crate::paint::Hasher;
use crate::text::{Overflow, TextStyle};
use crate::tree::{ContentScale, CustomFn, CustomLayout, ImageSpec, Kind, Node, NodeId, Painter, TextAlign, TextSpec, Tree};
use crate::vector::Vector;

struct Slot {
    value: Rc<dyn Any>,
    touched: u64,
    forget: Option<Box<dyn FnOnce()>>,
}

/// What survives between frames: remembered values.
#[derive(Default)]
pub struct Store {
    slots: HashMap<u64, Slot>,
    pass: u64,
}

impl Store {
    pub fn begin(&mut self) {
        self.pass += 1;
    }

    /// Drops what this pass didn't use; returns their clean-ups to run.
    pub fn sweep(&mut self) -> Vec<Box<dyn FnOnce()>> {
        let pass = self.pass;
        let mut gone = Vec::new();
        self.slots.retain(|_, slot| {
            if slot.touched == pass {
                true
            } else {
                if let Some(f) = slot.forget.take() {
                    gone.push(f);
                }
                false
            }
        });
        gone
    }

    /// Forgets everything (sign-out, window gone): runs every clean-up.
    pub fn clear(&mut self) -> Vec<Box<dyn FnOnce()>> {
        self.slots.drain().filter_map(|(_, mut s)| s.forget.take()).collect()
    }
}

/// Observable UI state (mutableStateOf): setting a different value draws a new frame.
pub struct State<T>(Rc<RefCell<T>>);

impl<T> Clone for State<T> {
    fn clone(&self) -> Self {
        State(self.0.clone())
    }
}

impl<T: Clone + PartialEq> State<T> {
    pub fn new(value: T) -> State<T> {
        State(Rc::new(RefCell::new(value)))
    }
    pub fn get(&self) -> T {
        self.0.borrow().clone()
    }
    pub fn set(&self, value: T) {
        if *self.0.borrow() != value {
            *self.0.borrow_mut() = value;
            crate::request_frame();
        }
    }
    pub fn update(&self, f: impl FnOnce(&T) -> T) {
        let next = f(&self.0.borrow());
        self.set(next);
    }
    pub fn with<R>(&self, f: impl FnOnce(&T) -> R) -> R {
        f(&self.0.borrow())
    }
}

/// A scope for launching work tied to a place in the UI (rememberCoroutineScope): its jobs
/// are cancelled when that place leaves the UI.
#[derive(Default)]
pub struct Scope {
    jobs: RefCell<Vec<Job>>,
}

impl Scope {
    pub fn launch(&self, f: impl Future<Output = ()> + 'static) -> Job {
        let job = rt::spawn(f);
        let mut jobs = self.jobs.borrow_mut();
        jobs.retain(|j| j.is_active());
        jobs.push(job.clone());
        job
    }
    fn cancel_all(&self) {
        let jobs = std::mem::take(&mut *self.jobs.borrow_mut());
        for job in jobs {
            job.cancel();
        }
    }
}

fn location_hash(loc: &'static Location<'static>) -> u64 {
    let mut h = Hasher::default();
    h.str(loc.file());
    h.u(loc.line() as u64);
    h.u(loc.column() as u64);
    h.0
}

pub fn hash_key<K: Hash + ?Sized>(k: &K) -> u64 {
    let mut s = std::collections::hash_map::DefaultHasher::new();
    k.hash(&mut s);
    s.finish()
}

/// Watches a BoxWithConstraints: the constraints it was built with.
pub struct ConstraintsWatch {
    pub node: NodeId,
    pub used: Option<Constraints>,
    pub cell: Rc<Cell<Option<Constraints>>>,
}

/// Collects a lazy list's items (LazyListScope).
pub struct LazyScope<'a> {
    count: usize,
    keys: Vec<Key>,
    full: Vec<bool>,
    content: Vec<(usize, usize, Box<dyn Fn(&mut Ui, usize) + 'a>)>,
}

impl<'a> LazyScope<'a> {
    fn new() -> Self {
        LazyScope { count: 0, keys: Vec::new(), full: Vec::new(), content: Vec::new() }
    }

    /// One item.
    pub fn item<K: Hash + ?Sized>(&mut self, key: &K, f: impl Fn(&mut Ui) + 'a) {
        self.push(hash_key(key), false, move |ui, _| f(ui));
    }

    /// One item spanning a whole grid line.
    pub fn item_full<K: Hash + ?Sized>(&mut self, key: &K, f: impl Fn(&mut Ui) + 'a) {
        self.push(hash_key(key), true, move |ui, _| f(ui));
    }

    fn push(&mut self, key: Key, full: bool, f: impl Fn(&mut Ui, usize) + 'a) {
        let start = self.count;
        self.count += 1;
        self.keys.push(key);
        self.full.push(full);
        self.content.push((start, 1, Box::new(f)));
    }

    /// Items of a list, keyed.
    pub fn items<T: 'a, K: Hash>(&mut self, list: &'a [T], key: impl Fn(&T) -> K, f: impl Fn(&mut Ui, &T) + 'a) {
        self.items_indexed(list, key, move |ui, _, item| f(ui, item));
    }

    pub fn items_indexed<T: 'a, K: Hash>(&mut self, list: &'a [T], key: impl Fn(&T) -> K, f: impl Fn(&mut Ui, usize, &T) + 'a) {
        self.items_indexed_by(list, move |_, item| key(item), f);
    }

    /// itemsIndexed(list, key = { index, item -> … }): the key may use the position too.
    pub fn items_indexed_by<T: 'a, K: Hash>(&mut self, list: &'a [T], key: impl Fn(usize, &T) -> K, f: impl Fn(&mut Ui, usize, &T) + 'a) {
        let start = self.count;
        for (i, item) in list.iter().enumerate() {
            self.keys.push(hash_key(&key(i, item)));
            self.full.push(false);
        }
        self.count += list.len();
        self.content.push((
            start,
            list.len(),
            Box::new(move |ui, i| {
                if let Some(item) = list.get(i) {
                    f(ui, i, item)
                }
            }),
        ));
    }

    /// Items with a span chooser (grids).
    pub fn items_spanned<T: 'a, K: Hash>(&mut self, list: &'a [T], key: impl Fn(&T) -> K, full: impl Fn(&T) -> bool, f: impl Fn(&mut Ui, &T) + 'a) {
        let start = self.count;
        for item in list {
            self.keys.push(hash_key(&key(item)));
            self.full.push(full(item));
        }
        self.count += list.len();
        self.content.push((
            start,
            list.len(),
            Box::new(move |ui, i| {
                if let Some(item) = list.get(i) {
                    f(ui, item)
                }
            }),
        ));
    }

    pub fn count(&self) -> usize {
        self.count
    }
}

/// A lazy list's settings.
#[derive(Clone)]
pub struct LazyConfig {
    pub state: Rc<LazyState>,
    pub vertical: bool,
    pub padding: PaddingValues,
    pub arrangement: Arrangement,
    pub cross_arrangement: Arrangement,
    pub grid: Option<GridCells>,
}

impl LazyConfig {
    pub fn column(state: &Rc<LazyState>) -> LazyConfig {
        LazyConfig {
            state: state.clone(),
            vertical: true,
            padding: PaddingValues::default(),
            arrangement: Arrangement::Start,
            cross_arrangement: Arrangement::Start,
            grid: None,
        }
    }
    pub fn row(state: &Rc<LazyState>) -> LazyConfig {
        LazyConfig { vertical: false, ..LazyConfig::column(state) }
    }
    pub fn padding(mut self, p: PaddingValues) -> Self {
        self.padding = p;
        self
    }
    pub fn spaced(mut self, dp: f32) -> Self {
        self.arrangement = Arrangement::spaced_by(dp);
        self
    }
    pub fn grid(mut self, cells: GridCells, cross_gap: f32) -> Self {
        self.grid = Some(cells);
        self.cross_arrangement = Arrangement::spaced_by(cross_gap);
        self
    }
}

pub struct Ui<'a> {
    pub tree: &'a mut Tree,
    store: &'a mut Store,
    parent: Option<NodeId>,
    scope: u64,
    counters: Vec<HashMap<u64, u32>>,
    locals: Vec<(TypeId, Rc<dyn Any>)>,
    pub window: (i32, i32),
    after: &'a mut Vec<Box<dyn FnOnce()>>,
    pub watches: &'a mut Vec<ConstraintsWatch>,
    overlays: Vec<(u64, Vec<(TypeId, Rc<dyn Any>)>, Box<dyn FnOnce(&mut Ui)>)>,
}

impl<'a> Ui<'a> {
    pub fn new(
        tree: &'a mut Tree,
        store: &'a mut Store,
        window: (i32, i32),
        after: &'a mut Vec<Box<dyn FnOnce()>>,
        watches: &'a mut Vec<ConstraintsWatch>,
    ) -> Ui<'a> {
        Ui { tree, store, parent: None, scope: 0x5EED, counters: vec![HashMap::new()], locals: Vec::new(), window, after, watches, overlays: Vec::new() }
    }

    pub fn scale(&self) -> f32 {
        self.tree.scale
    }

    /// dp → px.
    pub fn px(&self, dp: f32) -> f32 {
        dp * self.tree.scale
    }

    /// An identity for the next call at [loc] in the current scope.
    fn next_id(&mut self, loc: &'static Location<'static>) -> u64 {
        let lh = location_hash(loc);
        let counters = self.counters.last_mut();
        let n = match counters {
            Some(map) => {
                let n = map.entry(lh).or_insert(0);
                *n += 1;
                *n
            }
            None => 1,
        };
        let mut h = Hasher(self.scope);
        h.u(lh);
        h.u(n as u64);
        h.0
    }

    fn with_scope<R>(&mut self, scope: u64, f: impl FnOnce(&mut Ui) -> R) -> R {
        let saved = self.scope;
        self.scope = scope;
        self.counters.push(HashMap::new());
        let r = f(self);
        self.counters.pop();
        self.scope = saved;
        r
    }

    /// Everything [f] builds is identified by [key] (like Compose's key()).
    pub fn key<K: Hash + ?Sized, R>(&mut self, key: &K, f: impl FnOnce(&mut Ui) -> R) -> R {
        let mut h = Hasher(self.scope);
        h.u(hash_key(key));
        let scope = h.0;
        self.with_scope(scope, f)
    }

    /// Adds a node and builds its children with [f].
    pub fn node_at(&mut self, id: u64, kind: Kind, modifier: Modifier, f: impl FnOnce(&mut Ui)) -> NodeId {
        let index = self.tree.nodes.len();
        self.tree.nodes.push(Node::new(id, modifier, kind, self.parent));
        if let Some(p) = self.parent {
            self.tree.nodes[p].children.push(index);
        }
        let saved = self.parent;
        self.parent = Some(index);
        self.with_scope(id, f);
        self.parent = saved;
        index
    }

    #[track_caller]
    pub fn node(&mut self, kind: Kind, modifier: Modifier, f: impl FnOnce(&mut Ui)) -> NodeId {
        let id = self.next_id(Location::caller());
        self.node_at(id, kind, modifier, f)
    }

    // Layouts

    #[track_caller]
    pub fn boxed(&mut self, modifier: Modifier, align: Align, f: impl FnOnce(&mut Ui)) -> NodeId {
        let id = self.next_id(Location::caller());
        self.node_at(id, Kind::Box { align, propagate_min: false }, modifier, f)
    }

    /// Box with propagateMinConstraints = true.
    #[track_caller]
    pub fn boxed_min(&mut self, modifier: Modifier, align: Align, f: impl FnOnce(&mut Ui)) -> NodeId {
        let id = self.next_id(Location::caller());
        self.node_at(id, Kind::Box { align, propagate_min: true }, modifier, f)
    }

    /// An empty Box (just its modifier).
    #[track_caller]
    pub fn leaf(&mut self, modifier: Modifier) -> NodeId {
        let id = self.next_id(Location::caller());
        self.node_at(id, Kind::Box { align: Align::TOP_START, propagate_min: false }, modifier, |_| {})
    }

    #[track_caller]
    pub fn row(&mut self, modifier: Modifier, arrangement: Arrangement, align: Align, f: impl FnOnce(&mut Ui)) -> NodeId {
        let id = self.next_id(Location::caller());
        self.node_at(id, Kind::Row { arrangement, align: align.v }, modifier, f)
    }

    #[track_caller]
    pub fn column(&mut self, modifier: Modifier, arrangement: Arrangement, align: Align, f: impl FnOnce(&mut Ui)) -> NodeId {
        let id = self.next_id(Location::caller());
        self.node_at(id, Kind::Column { arrangement, align: align.h }, modifier, f)
    }

    #[track_caller]
    pub fn spacer(&mut self, modifier: Modifier) -> NodeId {
        let id = self.next_id(Location::caller());
        self.node_at(id, Kind::Spacer, modifier, |_| {})
    }

    /// A custom layout (Layout { measurables, constraints -> … }).
    #[track_caller]
    pub fn custom(&mut self, modifier: Modifier, measure: impl Fn(&mut CustomLayout, Constraints) -> (i32, i32) + 'static, f: impl FnOnce(&mut Ui)) -> NodeId {
        let id = self.next_id(Location::caller());
        let measure: CustomFn = Rc::new(measure);
        self.node_at(id, Kind::Custom(measure), modifier, f)
    }

    /// BoxWithConstraints: [f] gets the constraints the box is measured with (from the last
    /// layout; a change builds the frame again before it's shown).
    #[track_caller]
    pub fn box_with_constraints(&mut self, modifier: Modifier, align: Align, f: impl FnOnce(&mut Ui, Constraints)) -> NodeId {
        let window = self.window;
        self.box_with_known_constraints_at(Location::caller(), modifier, align, move |ui, known| {
            f(ui, known.unwrap_or(Constraints::new(0, window.0, 0, window.1)))
        })
    }

    /// As [box_with_constraints], but [f] gets None on the first pass, before the box has been
    /// measured even once (the frame is then built again with the real constraints). For
    /// content that must not act on a guess, such as an image that loads at its size.
    #[track_caller]
    pub fn box_with_known_constraints(&mut self, modifier: Modifier, align: Align, f: impl FnOnce(&mut Ui, Option<Constraints>)) -> NodeId {
        self.box_with_known_constraints_at(Location::caller(), modifier, align, f)
    }

    fn box_with_known_constraints_at(
        &mut self,
        caller: &'static Location<'static>,
        modifier: Modifier,
        align: Align,
        f: impl FnOnce(&mut Ui, Option<Constraints>),
    ) -> NodeId {
        let id = self.next_id(caller);
        let cell: Rc<Cell<Option<Constraints>>> = self.remember_at(id ^ 0xB0C5, || Cell::new(None));
        let known = cell.get();
        let node = self.node_at(id, Kind::Box { align, propagate_min: false }, modifier, |ui| f(ui, known));
        self.watches.push(ConstraintsWatch { node, used: cell.get(), cell });
        node
    }

    // Content

    #[track_caller]
    pub fn text(&mut self, text: impl Into<Rc<str>>, style: TextStyle, color: Color, modifier: Modifier) -> NodeId {
        let spec = TextSpec {
            text: text.into(),
            style,
            color,
            max_lines: usize::MAX,
            overflow: Overflow::Clip,
            soft_wrap: true,
            align: TextAlign::Start,
            auto_size: None,
        };
        let id = self.next_id(Location::caller());
        self.node_at(id, Kind::Text(spec), modifier, |_| {})
    }

    /// One line, ellipsized (maxLines = 1, overflow = Ellipsis).
    #[track_caller]
    pub fn text_line(&mut self, text: impl Into<Rc<str>>, style: TextStyle, color: Color, modifier: Modifier) -> NodeId {
        let spec =
            TextSpec { text: text.into(), style, color, max_lines: 1, overflow: Overflow::Ellipsis, soft_wrap: true, align: TextAlign::Start, auto_size: None };
        let id = self.next_id(Location::caller());
        self.node_at(id, Kind::Text(spec), modifier, |_| {})
    }

    #[track_caller]
    pub fn text_spec(&mut self, spec: TextSpec, modifier: Modifier) -> NodeId {
        let id = self.next_id(Location::caller());
        self.node_at(id, Kind::Text(spec), modifier, |_| {})
    }

    /// Icon(painter, tint): 24 dp unless the modifier sizes it.
    #[track_caller]
    pub fn icon(&mut self, vector: &Rc<Vector>, tint: Color, modifier: Modifier) -> NodeId {
        let spec = ImageSpec { painter: Painter::Vector(vector.clone(), tint), scale: ContentScale::Fit, alpha: 1.0 };
        let id = self.next_id(Location::caller());
        self.node_at(id, Kind::Image(spec), modifier, |_| {})
    }

    #[track_caller]
    pub fn image(&mut self, image: &Rc<crate::paint::Image>, scale: ContentScale, alpha: f32, modifier: Modifier) -> NodeId {
        let spec = ImageSpec { painter: Painter::Bitmap(image.clone()), scale, alpha };
        let id = self.next_id(Location::caller());
        self.node_at(id, Kind::Image(spec), modifier, |_| {})
    }

    // Lazy lists

    #[track_caller]
    pub fn lazy<'b>(&mut self, config: LazyConfig, modifier: Modifier, f: impl FnOnce(&mut LazyScope<'b>)) -> NodeId {
        let id = self.next_id(Location::caller());
        let mut scope = LazyScope::new();
        f(&mut scope);
        let state = config.state.clone();
        let total = scope.count;
        let range = LazyNode::plan(&state, total, &scope.keys, &scope.full, config.vertical);
        let lazy = Rc::new(LazyNode {
            state,
            vertical: config.vertical,
            padding: config.padding,
            arrangement: config.arrangement,
            cross_arrangement: config.cross_arrangement,
            grid: config.grid,
            total,
            keys: scope.keys.clone(),
            full_span: scope.full.clone(),
            built: RefCell::new(Vec::new()),
            range,
            placed: RefCell::new(HashMap::new()),
            item_animations: RefCell::new(HashMap::new()),
        });
        let lazy_for_build = lazy.clone();
        // Items built past the ones shown last layout (read ahead) are off screen while built.
        let shown: Option<std::collections::HashSet<u64>> =
            config.state.laid_out_once.get().then(|| config.state.info.borrow().visible.iter().map(|i| i.key).collect());
        let modifier = modifier.lazy_wheel(&config.state, config.vertical, self.tree.scale);
        self.node_at(id, Kind::Lazy(lazy), modifier, move |ui| {
            for index in range.0..range.1 {
                let Some((start, _, content)) = scope.content.iter().find(|(s, n, _)| index >= *s && index < s + n) else {
                    continue;
                };
                let key = scope.keys.get(index).copied().unwrap_or(index as u64);
                let mut h = Hasher(ui.scope);
                h.u(key);
                let item_id = h.0;
                let local = index - start;
                let offscreen = shown.as_ref().is_some_and(|s| !s.contains(&key));
                let child = crate::offscreen_while(offscreen, || {
                    ui.node_at(item_id, Kind::Box { align: Align::TOP_START, propagate_min: false }, Modifier::new(), |ui| content(ui, local))
                });
                lazy_for_build.built.borrow_mut().push((index, child));
                // animateItem on the item's root.
                let first = ui.tree.nodes[child].children.first().copied();
                if let Some(first) = first
                    && let Some(anim) = item_animation_of(&ui.tree.nodes[first].modifier.mods)
                {
                    lazy_for_build.item_animations.borrow_mut().insert(index, anim);
                }
            }
        })
    }

    // Remember

    fn remember_at<T: 'static>(&mut self, id: u64, init: impl FnOnce() -> T) -> Rc<T> {
        let pass = self.store.pass;
        if let Some(slot) = self.store.slots.get_mut(&id)
            && let Ok(value) = slot.value.clone().downcast::<T>()
        {
            slot.touched = pass;
            return value;
        }
        let value = Rc::new(init());
        self.store.slots.insert(id, Slot { value: value.clone(), touched: pass, forget: None });
        value
    }

    fn remember_with_forget<T: 'static>(&mut self, id: u64, init: impl FnOnce() -> T, forget: impl FnOnce(Rc<T>) + 'static) -> Rc<T> {
        let pass = self.store.pass;
        if let Some(slot) = self.store.slots.get_mut(&id)
            && let Ok(value) = slot.value.clone().downcast::<T>()
        {
            slot.touched = pass;
            return value;
        }
        let value = Rc::new(init());
        let v2 = value.clone();
        self.store.slots.insert(id, Slot { value: value.clone(), touched: pass, forget: Some(Box::new(move || forget(v2))) });
        value
    }

    /// remember { … }.
    #[track_caller]
    pub fn remember<T: 'static>(&mut self, init: impl FnOnce() -> T) -> Rc<T> {
        let id = self.next_id(Location::caller());
        self.remember_at(id, init)
    }

    /// remember(key) { … }: made again when [key] changes.
    #[track_caller]
    pub fn remember_keyed<T: 'static, K: Hash + ?Sized>(&mut self, key: &K, init: impl FnOnce() -> T) -> Rc<T> {
        let id = self.next_id(Location::caller());
        let k = hash_key(key);
        let slot: Rc<RefCell<Option<(u64, Rc<T>)>>> = self.remember_at(id, || RefCell::new(None));
        let mut s = slot.borrow_mut();
        match &*s {
            Some((sk, v)) if *sk == k => v.clone(),
            _ => {
                let v = Rc::new(init());
                *s = Some((k, v.clone()));
                v
            }
        }
    }

    /// mutableStateOf in remember.
    #[track_caller]
    pub fn state<T: Clone + PartialEq + 'static>(&mut self, init: impl FnOnce() -> T) -> State<T> {
        let id = self.next_id(Location::caller());
        (*self.remember_at(id, || State::new(init()))).clone()
    }

    /// rememberCoroutineScope().
    #[track_caller]
    pub fn scope(&mut self) -> Rc<Scope> {
        let id = self.next_id(Location::caller());
        self.remember_with_forget(id, Scope::default, |s| s.cancel_all())
    }

    /// LaunchedEffect(key): starts [f]'s work after this frame; restarts when [key] changes;
    /// cancelled when this place leaves the UI.
    #[track_caller]
    pub fn launched_effect<K: Hash + ?Sized, F: Future<Output = ()> + 'static>(&mut self, key: &K, f: impl FnOnce() -> F + 'static) {
        let id = self.next_id(Location::caller());
        let k = hash_key(key);
        struct Effect {
            key: Cell<Option<u64>>,
            job: RefCell<Option<Job>>,
        }
        let effect = self.remember_with_forget(
            id,
            || Effect { key: Cell::new(None), job: RefCell::new(None) },
            |e| {
                if let Some(job) = e.job.borrow_mut().take() {
                    job.cancel();
                }
            },
        );
        if effect.key.get() == Some(k) {
            return;
        }
        // The key is kept only once the effect runs: a frame built twice (constraints changed
        // on the first pass) drops the first pass's effects, and the second must queue it again.
        let e = effect.clone();
        self.after.push(Box::new(move || {
            e.key.set(Some(k));
            if let Some(old) = e.job.borrow_mut().take() {
                old.cancel();
            }
            let job = rt::spawn(f());
            *e.job.borrow_mut() = Some(job);
        }));
    }

    /// DisposableEffect(key): [f] runs after this frame and returns its clean-up, run when the
    /// key changes or this place leaves the UI.
    #[track_caller]
    pub fn disposable_effect<K: Hash + ?Sized>(&mut self, key: &K, f: impl FnOnce() -> Box<dyn FnOnce()> + 'static) {
        let id = self.next_id(Location::caller());
        let k = hash_key(key);
        struct Effect {
            key: Cell<Option<u64>>,
            dispose: RefCell<Option<Box<dyn FnOnce()>>>,
        }
        let effect = self.remember_with_forget(
            id,
            || Effect { key: Cell::new(None), dispose: RefCell::new(None) },
            |e| {
                if let Some(d) = e.dispose.borrow_mut().take() {
                    d();
                }
            },
        );
        if effect.key.get() == Some(k) {
            return;
        }
        // Kept only once it runs (see launched_effect).
        let e = effect.clone();
        self.after.push(Box::new(move || {
            e.key.set(Some(k));
            if let Some(old) = e.dispose.borrow_mut().take() {
                old();
            }
            let d = f();
            *e.dispose.borrow_mut() = Some(d);
        }));
    }

    /// SideEffect: runs after every frame that builds this.
    pub fn side_effect(&mut self, f: impl FnOnce() + 'static) {
        self.after.push(Box::new(f));
    }

    /// animateFloatAsState.
    #[track_caller]
    pub fn animate_float(&mut self, target: f32, spec: Spec) -> f32 {
        let id = self.next_id(Location::caller());
        struct Animated {
            anim: Rc<Anim>,
            target: Cell<f32>,
            job: RefCell<Option<Job>>,
        }
        let a = self.remember_with_forget(
            id,
            || Animated { anim: Rc::new(Anim::new(target)), target: Cell::new(target), job: RefCell::new(None) },
            |a| {
                if let Some(job) = a.job.borrow_mut().take() {
                    job.cancel();
                }
            },
        );
        if a.target.get() != target {
            a.target.set(target);
            let anim = a.anim.clone();
            let job = rt::spawn(async move {
                anim.animate_to(target, spec).await;
            });
            if let Some(old) = a.job.borrow_mut().replace(job) {
                old.cancel();
            }
        }
        a.anim.value()
    }

    /// animateColorAsState.
    #[track_caller]
    pub fn animate_color(&mut self, target: Color, spec: Spec) -> Color {
        let id = self.next_id(Location::caller());
        struct Animated {
            anim: Rc<ColorAnim>,
            target: Cell<Color>,
            job: RefCell<Option<Job>>,
        }
        let a = self.remember_with_forget(
            id,
            || Animated { anim: Rc::new(ColorAnim::new(target)), target: Cell::new(target), job: RefCell::new(None) },
            |a| {
                if let Some(job) = a.job.borrow_mut().take() {
                    job.cancel();
                }
            },
        );
        if a.target.get() != target {
            a.target.set(target);
            let anim = a.anim.clone();
            let job = rt::spawn(async move {
                anim.animate_to(target, spec).await;
            });
            if let Some(old) = a.job.borrow_mut().replace(job) {
                old.cancel();
            }
        }
        a.anim.value()
    }

    /// rememberInfiniteTransition's clock: milliseconds into a [period_ms] cycle, starting at 0
    /// on the first frame this is built; keeps frames coming while it's built.
    #[track_caller]
    pub fn infinite_ms(&mut self, period_ms: i64) -> f32 {
        let id = self.next_id(Location::caller());
        let now = crate::anim::frame_time_ns();
        let start: Rc<Cell<i64>> = self.remember_at(id, || Cell::new(now));
        crate::request_frame();
        let elapsed_ms = (now - start.get()).max(0) as f64 / 1e6;
        (elapsed_ms % period_ms.max(1) as f64) as f32
    }

    /// Popup: [f] is built above everything else in the window (filling it), after the rest
    /// of the frame. Its state is remembered by this call's place.
    #[track_caller]
    pub fn popup(&mut self, f: impl FnOnce(&mut Ui) + 'static) {
        let id = self.next_id(Location::caller());
        let locals = self.locals.clone();
        self.overlays.push((id, locals, Box::new(f)));
    }

    /// Builds the popups asked for (the window does this after the frame's content).
    pub fn build_overlays(&mut self) {
        loop {
            let overlays = std::mem::take(&mut self.overlays);
            if overlays.is_empty() {
                break;
            }
            for (id, locals, f) in overlays {
                let saved = std::mem::replace(&mut self.locals, locals);
                self.node_at(id, Kind::Box { align: Align::TOP_START, propagate_min: false }, Modifier::new().fill_max_size(), f);
                self.locals = saved;
            }
        }
    }

    // Composition locals

    /// Provides [value] to everything [f] builds.
    pub fn provide<T: 'static, R>(&mut self, value: Rc<T>, f: impl FnOnce(&mut Ui) -> R) -> R {
        self.locals.push((TypeId::of::<T>(), value));
        let r = f(self);
        self.locals.pop();
        r
    }

    pub fn local<T: 'static>(&self) -> Option<Rc<T>> {
        let id = TypeId::of::<T>();
        self.locals.iter().rev().find(|(t, _)| *t == id).and_then(|(_, v)| v.clone().downcast::<T>().ok())
    }

    /// The node being built (its stable key), e.g. for focus ids.
    pub fn current_key(&self) -> u64 {
        self.scope
    }
}
