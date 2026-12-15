//! Turns a frame's display list into pixels, repainting only what changed.
//!
//! Every drawing op has a key (the node that drew it and its order there). Each frame, an op
//! whose window bounds or content differ from last frame's op with the same key (or that is
//! new or gone) marks its old and new bounds as damaged. Only damaged areas are painted again:
//! each into a scratch buffer (all ops replayed, culled to the area), then copied into the
//! window image.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use tiny_skia::{FillRule, Mask, Pixmap, PixmapPaint, Transform};

use crate::color::Color;
use crate::geom::{IRect, Rect};
use crate::paint::{Blend, CacheSpec, DisplayList, Fill, Hasher, Op, Radii, Radii2, is_translate, map_rect, rrect_path};
use crate::text;

#[derive(Clone, Copy, PartialEq)]
struct Entry {
    bounds: IRect,
    hash: u64,
}

/// Per op of the list: where it lands (window, clipped) and whether it spills over its clip.
#[derive(Clone, Copy, Default)]
struct Placed {
    bounds: IRect,
    spills: bool,
}

/// Per layer push: what its contents cover, and how many drawing ops it holds.
#[derive(Clone, Copy, Default)]
struct LayerInfo {
    bounds: IRect,
    ops: u32,
    end: usize,
}

/// Where the shadows' light is (Compose Desktop: top center of the window).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Light {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub radius: f32,
}

impl Light {
    /// GraphicsLayerOwnerLayer.skiko setLightingInfo: (window width / 2, 0 dp),
    /// z = 500 dp × (min(w, h) / 450 dp + 2) / 3, radius 800 dp.
    pub fn for_window(w: f32, h: f32, scale: f32) -> Light {
        let z = 500.0 * scale * ((w.min(h)) / (450.0 * scale) + 2.0) / 3.0;
        Light { x: w / 2.0, y: 0.0, z, radius: 800.0 * scale }
    }
}

/// Shadow images not on screen are kept this many frames after they were last drawn...
const SHADOW_FRAMES_KEPT: u64 = 30;
/// ...unless there are more than this many.
const SHADOWS_KEPT: usize = 48;

const AMBIENT_ALPHA: f32 = 0.039;
const SPOT_ALPHA: f32 = 0.19;

pub struct Renderer {
    frame: Option<Pixmap>,
    prev: HashMap<u64, Entry>,
    /// Shadow images: those of the shadows on screen now (painted this frame or not), and those
    /// painted in the last few frames (a panel sliding lands on the same fractions of a pixel
    /// again and again). One that changes as it animates (a colour fading to a new cover's, a
    /// size that springs) gets a new image each frame; once the window is quiet ([trim]) only
    /// those on screen stay.
    shadows: HashMap<ShadowKey, KeptShadow>,
    /// The shadow images the last frame's scene shows (for [trim]).
    shadows_shown: HashSet<ShadowKey>,
    /// Images of the cached layers drawn last frame (paint::CacheSpec), by their push key.
    caches: HashMap<u64, LayerCache>,
    pub background: Color,
    /// Damage of the last frame, for the presenter.
    pub damage: Vec<IRect>,
    /// A cached layer's image: the parts not painted yet (they weren't needed so far).
    invalid: Vec<IRect>,
    /// The last scratch buffer, kept for the next frame's damage of the same size.
    scratch: Option<Pixmap>,
    frames: u64,
}

struct LayerCache {
    renderer: Renderer,
    used: bool,
    /// [CacheSpec::owner].
    owner: u64,
    /// When it was last drawn (this renderer's frame count).
    drawn_at: u64,
    opaque: bool,
}

/// Page images (opaque cached layers) kept after they leave the screen, newest first: going
/// back to a page then repaints only what changed on it. Once the window has settled
/// ([Renderer::settle]) only those whose owner is one of [keep_layers_of]'s stay.
const PAGES_KEPT: usize = 2;

thread_local! {
    static OWNERS_KEPT: RefCell<Option<HashSet<u64>>> = const { RefCell::new(None) };
}

/// The owners ([CacheSpec::owner]) whose images may be kept off screen: e.g. the pages on the
/// current tab's back stack. Until it's first called, any are.
pub fn keep_layers_of(owners: impl IntoIterator<Item = u64>) {
    let owners: HashSet<u64> = owners.into_iter().collect();
    OWNERS_KEPT.with(|k| *k.borrow_mut() = Some(owners));
}

fn owner_kept(owner: u64) -> bool {
    owner == 0 || OWNERS_KEPT.with(|k| k.borrow().as_ref().is_none_or(|o| o.contains(&owner)))
}

/// Where a cached layer lands this frame.
#[derive(Clone, Copy)]
struct CacheUse {
    index: usize,
    end: usize,
    key: u64,
    spec: CacheSpec,
    /// Layer → window.
    transform: Transform,
    /// Window clip around it (its own clip included).
    clip: IRect,
    /// Its alpha times its parents'.
    alpha: f32,
    /// Window px it covers (clipped).
    bounds: IRect,
    /// The image's top left in the layer's px (up to [CacheSpec::pad] before its origin, as
    /// far as its content draws), and its size.
    origin: (i32, i32),
    size: (u32, u32),
}

impl CacheUse {
    /// Image px → window px (the image starts [pad] before the layer's origin).
    fn image_transform(&self) -> Transform {
        self.transform.pre_translate(self.origin.0 as f32, self.origin.1 as f32)
    }

    /// Where the image's top left lands when it lands on whole pixels unscaled (then it's
    /// copied as it is).
    fn whole_px(&self) -> Option<(i32, i32)> {
        is_translate(&self.transform).then(|| (self.transform.tx.round() as i32 + self.origin.0, self.transform.ty.round() as i32 + self.origin.1))
    }
}

impl Default for Renderer {
    fn default() -> Self {
        Self::new(Color::BLACK)
    }
}

impl Renderer {
    pub fn new(background: Color) -> Renderer {
        Renderer {
            frame: None,
            prev: HashMap::new(),
            shadows: HashMap::new(),
            shadows_shown: HashSet::new(),
            caches: HashMap::new(),
            background,
            damage: Vec::new(),
            invalid: Vec::new(),
            scratch: None,
            frames: 0,
        }
    }

    /// The window image (premultiplied RGBA).
    pub fn frame(&self) -> Option<&Pixmap> {
        self.frame.as_ref()
    }

    /// Bytes held in images: (window/layer images, scratch buffers, shadow masks, cached layers).
    pub fn memory(&self) -> (usize, usize, usize, usize) {
        let px = |p: &Pixmap| p.data().len();
        let mut m = (
            self.frame.as_ref().map(px).unwrap_or(0),
            self.scratch.as_ref().map(px).unwrap_or(0),
            self.shadows.values().map(|s| px(&s.pixmap)).sum(),
            self.caches.len(),
        );
        for c in self.caches.values() {
            let s = c.renderer.memory();
            m = (m.0 + s.0, m.1 + s.1, m.2 + s.2, m.3 + s.3);
        }
        m
    }

    /// The window went quiet (nothing moving): the scratch buffer goes too (the next frame
    /// makes one of the size it needs). Nothing changes on screen.
    pub fn trim(&mut self) {
        self.scratch = None;
        let shown = &self.shadows_shown;
        self.shadows.retain(|key, _| shown.contains(key));
        for cache in self.caches.values_mut() {
            cache.renderer.trim();
        }
    }

    /// The window has been quiet a while: images of layers off screen go, unless their owner
    /// may still come back ([keep_layers_of]: a page you can go back to); those that stay keep
    /// only their own image (what was cached inside them is drawn straight when they're back:
    /// [crate::lazy::settle_items]).
    pub fn settle(&mut self) {
        self.caches.retain(|_, c| c.used || owner_kept(c.owner));
        for cache in self.caches.values_mut() {
            if !cache.used {
                cache.renderer.caches = HashMap::new();
            }
            cache.renderer.settle();
        }
    }

    /// Forgets everything (the window closed): memory back, next frame paints in full.
    pub fn release(&mut self) {
        self.frame = None;
        self.prev = HashMap::new();
        self.shadows = HashMap::new();
        self.shadows_shown = HashSet::new();
        self.caches = HashMap::new();
        self.damage = Vec::new();
        self.invalid = Vec::new();
        self.scratch = None;
    }

    /// Paints [list] into the window image (w×h px). Returns the damaged rects.
    pub fn render(&mut self, list: &DisplayList, w: u32, h: u32, light: Light, force_full: bool) -> &[IRect] {
        self.damage = self.render_ops(&list.ops, w, h, light, force_full, Transform::identity(), None);
        &self.damage
    }

    /// A cached layer's renderer: paints into its image (its ops seen through [base]).
    fn render_layer(&mut self, ops: &[(u64, Op)], w: u32, h: u32, light: Light, base: Transform, needed: &[IRect]) -> Vec<IRect> {
        self.render_ops(ops, w, h, light, false, base, Some(needed))
    }

    /// Paints [ops] into this renderer's image. The window's renderer ([needed] None) paints
    /// all that changed; a cached layer's paints only what's [needed] of what changed or was
    /// never painted, and keeps the rest for when it shows. Returns the rects painted.
    #[allow(clippy::too_many_arguments)]
    fn render_ops(&mut self, ops: &[(u64, Op)], w: u32, h: u32, light: Light, force_full: bool, base: Transform, needed: Option<&[IRect]>) -> Vec<IRect> {
        let window = IRect::new(0, 0, w as i32, h as i32);
        let resized = self.frame.as_ref().is_none_or(|f| f.width() != w || f.height() != h);
        if resized {
            self.frame = Pixmap::new(w.max(1), h.max(1));
            self.invalid = vec![window];
        }
        let (placed, layers, entries, uses, shadows_shown) = flatten(ops, window, light, base);
        let mut damage = Vec::new();
        if resized || force_full {
            damage.push(window);
        } else {
            for (key, entry) in &entries {
                match self.prev.get(key) {
                    Some(old) if old == entry => {}
                    Some(old) => {
                        damage.push(old.bounds);
                        damage.push(entry.bounds);
                    }
                    None => damage.push(entry.bounds),
                }
            }
            for (key, old) in &self.prev {
                if !entries.contains_key(key) {
                    damage.push(old.bounds);
                }
            }
        }
        self.prev = entries;
        // Cached layers first: each paints what of it shows (and changed) into its image; what
        // it painted is damage here.
        for cache in self.caches.values_mut() {
            cache.used = false;
        }
        let mut shown: HashMap<usize, Vec<IRect>> = HashMap::new();
        for (n, u) in uses.iter().enumerate() {
            if u.bounds.is_empty() {
                continue;
            }
            // What shows of it: what of this image is needed, not under an opaque cached layer
            // drawn after it.
            let mut shows: Vec<IRect> = match needed {
                Some(needed) => needed.iter().map(|n| n.intersect(&u.bounds)).filter(|r| !r.is_empty()).collect(),
                None => vec![u.bounds],
            };
            for above in &uses[n + 1..] {
                if above.spec.opaque && above.alpha >= 1.0 && above.whole_px().is_some() && !above.bounds.is_empty() {
                    shows = shows.iter().flat_map(|r| subtract(*r, above.bounds)).collect();
                }
            }
            shown.insert(u.index, shows.clone());
            let local_needed: Vec<IRect> = match u.whole_px() {
                Some((x, y)) => shows.iter().map(|r| IRect::new(r.x - x, r.y - y, r.w, r.h)).collect(),
                None if shows.is_empty() => Vec::new(),
                None => vec![IRect::new(0, 0, u.size.0 as i32, u.size.1 as i32)],
            };
            // The light in the image's px, from where the image rests: shadows inside look as
            // they do drawn straight, and don't change while a transition slides it (they do
            // as it scrolls).
            let at = u.image_transform();
            let sub_light = Light { x: light.x - (at.tx - u.spec.slid.0 as f32), y: light.y - (at.ty - u.spec.slid.1 as f32), ..light };
            let background = if u.spec.opaque { self.background } else { Color::TRANSPARENT };
            let frames = self.frames;
            let cache = self.caches.entry(u.key).or_insert_with(|| LayerCache {
                renderer: Renderer::new(background),
                used: false,
                owner: u.spec.owner,
                drawn_at: 0,
                opaque: u.spec.opaque,
            });
            cache.used = true;
            cache.owner = u.spec.owner;
            cache.drawn_at = frames;
            let (iw, ih) = u.size;
            let base = Transform::from_translate(-u.origin.0 as f32, -u.origin.1 as f32);
            let painted = cache.renderer.render_layer(&ops[u.index + 1..u.end], iw, ih, sub_light, base, &local_needed);
            for r in painted {
                let on_window = match u.whole_px() {
                    Some((x, y)) => IRect::new(r.x + x, r.y + y, r.w, r.h),
                    None => map_rect(&u.image_transform(), &r.to_rect()).round_out(),
                };
                damage.push(on_window.intersect(&u.clip));
            }
        }
        self.frames += 1;
        let frame = self.frames;
        let mut gone: Vec<(u64, u64)> = self.caches.iter().filter(|(_, c)| !c.used && c.opaque).map(|(k, c)| (c.drawn_at, *k)).collect();
        gone.sort_unstable_by(|a, b| b.cmp(a));
        let keep: Vec<u64> = gone.iter().take(PAGES_KEPT).map(|(_, k)| *k).collect();
        self.caches.retain(|k, c| c.used || keep.contains(k));
        let damage = merge(damage.into_iter().map(|r| r.intersect(&window)).filter(|r| !r.is_empty()).collect());
        let paint = match needed {
            None => damage,
            Some(needed) => {
                self.invalid.extend(damage);
                let invalid = merge(std::mem::take(&mut self.invalid));
                // Merging can reach past what's needed, where layers inside may not be painted
                // yet: cut back to it.
                let merged = merge(invalid.iter().flat_map(|r| needed.iter().map(move |n| r.intersect(n))).filter(|r| !r.is_empty()).collect());
                let paint: Vec<IRect> = merged.iter().flat_map(|p| needed.iter().map(move |n| p.intersect(n))).filter(|r| !r.is_empty()).collect();
                self.invalid =
                    invalid.iter().flat_map(|r| paint.iter().fold(vec![*r], |left, p| left.into_iter().flat_map(|l| subtract(l, *p)).collect())).collect();
                if self.invalid.len() > 12 {
                    self.invalid = merge(std::mem::take(&mut self.invalid));
                }
                paint
            }
        };
        let uses_at: HashMap<usize, CacheUse> = uses.iter().map(|u| (u.index, *u)).collect();
        for rect in &paint {
            let reuse = self.scratch.take().filter(|p| p.width() == rect.w as u32 && p.height() == rect.h as u32);
            let Some(mut scratch) = reuse.or_else(|| Pixmap::new(rect.w as u32, rect.h as u32)) else {
                continue;
            };
            scratch.fill(self.background.to_skia());
            let mut painter = Painter {
                targets: vec![Target { pixmap: scratch, origin: (rect.x, rect.y), id: 0 }],
                next_target_id: 1,
                masks: Vec::new(),
                shadows: &mut self.shadows,
                frame,
                light,
                caches: &self.caches,
                uses: &uses_at,
                shown: &shown,
            };
            painter.replay(ops, &placed, &layers, *rect, base);
            let scratch = painter.targets.swap_remove(0).pixmap;
            if let Some(frame) = self.frame.as_mut() {
                copy_into(frame, &scratch, rect.x, rect.y);
            }
            self.scratch = Some(scratch);
        }
        self.shadows.retain(|key, kept| kept.drawn + SHADOW_FRAMES_KEPT > frame || shadows_shown.contains(key));
        if self.shadows.len() > SHADOWS_KEPT {
            self.shadows.retain(|key, kept| kept.drawn == frame || shadows_shown.contains(key));
        }
        self.shadows_shown = shadows_shown;
        paint
    }
}

/// [a] less [b]: up to four rects.
fn subtract(a: IRect, b: IRect) -> Vec<IRect> {
    let i = a.intersect(&b);
    if i.is_empty() {
        return vec![a];
    }
    let mut out = Vec::with_capacity(4);
    if i.y > a.y {
        out.push(IRect::new(a.x, a.y, a.w, i.y - a.y));
    }
    if i.bottom() < a.bottom() {
        out.push(IRect::new(a.x, i.bottom(), a.w, a.bottom() - i.bottom()));
    }
    if i.x > a.x {
        out.push(IRect::new(a.x, i.y, i.x - a.x, i.h));
    }
    if i.right() < a.right() {
        out.push(IRect::new(i.right(), i.y, a.right() - i.right(), i.h));
    }
    out
}

/// Merges overlapping or close rects, and keeps at most 6.
fn merge(mut rects: Vec<IRect>) -> Vec<IRect> {
    let mut changed = true;
    while changed {
        changed = false;
        'outer: for i in 0..rects.len() {
            for j in (i + 1)..rects.len() {
                let (a, b) = (rects[i], rects[j]);
                let u = a.union(&b);
                // Merge when they touch, or when merging adds little area.
                if a.outset(8).intersects(&b) || u.area() <= (a.area() + b.area()) * 5 / 4 {
                    rects[i] = u;
                    rects.swap_remove(j);
                    changed = true;
                    break 'outer;
                }
            }
        }
    }
    while rects.len() > 6 {
        // Merge the pair that adds the least area.
        let mut best = (0, 1, i64::MAX);
        for i in 0..rects.len() {
            for j in (i + 1)..rects.len() {
                let added = rects[i].union(&rects[j]).area() - rects[i].area() - rects[j].area();
                if added < best.2 {
                    best = (i, j, added);
                }
            }
        }
        let u = rects[best.0].union(&rects[best.1]);
        rects[best.0] = u;
        rects.swap_remove(best.1);
    }
    rects
}

/// First pass: every op's window bounds (clipped) and content hash; layers' extents; where the
/// cached layers land (their content isn't looked into here: their own renderers do that).
#[allow(clippy::type_complexity)]
/// What [flatten] finds: where each op lands, the layers, the ops' entries (for damage), the
/// cached layers used, and the images of every shadow on screen.
type Flattened = (Vec<Placed>, HashMap<usize, LayerInfo>, HashMap<u64, Entry>, Vec<CacheUse>, HashSet<ShadowKey>);

fn flatten(ops: &[(u64, Op)], window: IRect, light: Light, base: Transform) -> Flattened {
    struct Frame {
        transform: Transform,
        clip: IRect,
        chain: u64,
        visible: bool,
        alpha: f32,
    }
    let mut placed = vec![Placed::default(); ops.len()];
    let mut layers: HashMap<usize, LayerInfo> = HashMap::new();
    let mut entries: HashMap<u64, Entry> = HashMap::with_capacity(ops.len());
    let mut uses = Vec::new();
    let mut shadows = HashSet::new();
    let mut stack = vec![Frame { transform: base, clip: window, chain: 0, visible: true, alpha: 1.0 }];
    // Layer stack for accumulating bounds/op counts.
    let mut open: Vec<usize> = Vec::new();
    let mut i = 0;
    while i < ops.len() {
        let (key, op) = &ops[i];
        let top = stack.last().map(|f| (f.transform, f.clip, f.chain, f.visible, f.alpha)).unwrap_or((base, window, 0, true, 1.0));
        let (transform, clip, chain, visible, alpha) = top;
        match op {
            Op::Push(layer) if layer.cache.is_some() => {
                let spec = layer.cache.unwrap_or(CacheSpec { w: 1, h: 1, opaque: false, pad: 0, slid: (0, 0), owner: 0 });
                let end = matching_pop(ops, i);
                let t = transform.pre_concat(layer.transform);
                let mut c = clip;
                if let Some((r, _)) = &layer.clip {
                    c = c.intersect(&snap_rect(&map_rect(&t, r)));
                }
                let a = alpha * layer.alpha;
                let own = IRect::new(0, 0, spec.w as i32, spec.h as i32);
                // The image: the layer's area, and as much around it as its content draws
                // (shadows), up to the pad.
                let image = if spec.pad == 0 { own } else { own.union(&ink_bounds(&ops[i + 1..end], light).intersect(&own.outset(spec.pad as i32))) };
                let (origin, size) = ((image.x, image.y), (image.w as u32, image.h as u32));
                let landed = if is_translate(&t) {
                    IRect::new(t.tx.round() as i32 + image.x, t.ty.round() as i32 + image.y, image.w, image.h)
                } else {
                    map_rect(&t, &image.to_rect()).round_out()
                };
                let bounds = if visible && a > 0.0 { landed.intersect(&c) } else { IRect::default() };
                uses.push(CacheUse { index: i, end, key: *key, spec, transform: t, clip: c, alpha: a, bounds, origin, size });
                layers.insert(i, LayerInfo { bounds, ops: 1, end });
                if !bounds.is_empty() {
                    placed[i] = Placed { bounds, spills: false };
                    if let Some(index) = open.last()
                        && let Some(info) = layers.get_mut(index)
                    {
                        info.bounds = info.bounds.union(&bounds);
                        info.ops += 1;
                    }
                    // As one op: where it lands and how it's blended (what's inside is the
                    // cache's own damage).
                    let mut h = Hasher(chain);
                    op.content_hash(&mut h);
                    h.transform(&if is_translate(&t) { Transform::from_translate(t.tx.round(), t.ty.round()) } else { t });
                    h.f(a);
                    h.u(((c.x as u64) << 32) ^ c.y as u64);
                    h.u(((c.w as u64) << 32) ^ c.h as u64);
                    let mut k = *key;
                    while entries.contains_key(&k) {
                        k = k.wrapping_mul(0x9E37_79B9_7F4A_7C15).wrapping_add(1);
                    }
                    entries.insert(k, Entry { bounds, hash: h.0 });
                }
                i = end + 1;
                continue;
            }
            Op::Push(layer) => {
                let t = transform.pre_concat(layer.transform);
                let mut c = clip;
                if let Some((r, _)) = &layer.clip {
                    c = c.intersect(&snap_rect(&map_rect(&t, r)));
                }
                let mut h = Hasher(chain);
                op.content_hash(&mut h);
                stack.push(Frame { transform: t, clip: c, chain: h.0, visible: visible && layer.alpha > 0.0, alpha: alpha * layer.alpha });
                layers.insert(i, LayerInfo::default());
                open.push(i);
            }
            Op::Pop => {
                if stack.len() > 1 {
                    stack.pop();
                    if let Some(index) = open.pop() {
                        let info = layers.get(&index).copied().unwrap_or_default();
                        if let Some(entry) = layers.get_mut(&index) {
                            entry.end = i;
                        }
                        // The parent layer covers what this one covers.
                        if let Some(parent) = open.last()
                            && let Some(p) = layers.get_mut(parent)
                        {
                            p.bounds = p.bounds.union(&info.bounds);
                            p.ops += info.ops.max(1);
                        }
                    }
                }
            }
            _ => {
                if visible {
                    let local = match op {
                        Op::Shadow { rect, elevation, .. } => shadow_bounds(&transform, rect, *elevation, light),
                        _ => op.bounds().map(|b| map_rect(&transform, &b)),
                    };
                    if let Some(win) = local {
                        let unclipped = win.round_out();
                        let bounds = unclipped.intersect(&clip);
                        if !bounds.is_empty() {
                            placed[i] = Placed { bounds, spills: !clip.contains_rect(&unclipped) };
                            if let Op::Shadow { rect, elevation, ambient, spot } = op {
                                // Drawn with this transform and light (Painter::draw_shadow).
                                for (part, color) in shadow_layers(&transform, rect, *elevation, *ambient, *spot, light) {
                                    shadows.insert(shadow_place(&part, color).key);
                                }
                            }
                            if let Some(index) = open.last()
                                && let Some(info) = layers.get_mut(index)
                            {
                                info.bounds = info.bounds.union(&bounds);
                                info.ops += 1;
                            }
                            let mut h = Hasher(chain);
                            op.content_hash(&mut h);
                            h.transform(&transform);
                            if let Op::Shadow { .. } = op {
                                // A shadow changes with the light (in a cached layer that moves).
                                h.f(light.x);
                                h.f(light.y);
                            }
                            h.u(((clip.x as u64) << 32) ^ clip.y as u64);
                            h.u(((clip.w as u64) << 32) ^ clip.h as u64);
                            let mut k = *key;
                            // Keys should be unique; if not, make the later one distinct.
                            while entries.contains_key(&k) {
                                k = k.wrapping_mul(0x9E37_79B9_7F4A_7C15).wrapping_add(1);
                            }
                            entries.insert(k, Entry { bounds, hash: h.0 });
                        }
                    }
                }
            }
        }
        i += 1;
    }
    (placed, layers, entries, uses, shadows)
}

/// Where [ops] draw (layer px, whole pixels), within the clips they're drawn in.
fn ink_bounds(ops: &[(u64, Op)], light: Light) -> IRect {
    let mut stack: Vec<(Transform, Option<Rect>)> = vec![(Transform::identity(), None)];
    let mut ink: Option<Rect> = None;
    for (_, op) in ops {
        let Some(&(t, clip)) = stack.last() else { break };
        match op {
            Op::Push(layer) => {
                let inner = t.pre_concat(layer.transform);
                let own = match (&layer.cache, &layer.clip) {
                    (Some(c), _) if c.pad == 0 => Some(Rect::new(0.0, 0.0, c.w as f32, c.h as f32)),
                    (_, Some((r, _))) => Some(*r),
                    _ => None,
                };
                let clip = match (clip, own.map(|r| map_rect(&inner, &r))) {
                    (Some(a), Some(b)) => Some(a.intersect(&b)),
                    (a, b) => a.or(b),
                };
                stack.push((inner, clip));
            }
            Op::Pop => {
                if stack.len() > 1 {
                    stack.pop();
                }
            }
            _ => {
                let drawn = match op {
                    Op::Shadow { rect, elevation, .. } => shadow_bounds(&t, rect, *elevation, light),
                    _ => op.bounds().map(|b| map_rect(&t, &b)),
                };
                if let Some(mut r) = drawn {
                    if let Some(c) = clip {
                        r = r.intersect(&c);
                    }
                    if !r.is_empty() {
                        ink = Some(ink.map_or(r, |i| i.union(&r)));
                    }
                }
            }
        }
    }
    ink.map(|r| r.round_out()).unwrap_or_default()
}

/// The index of the Pop that closes the Push at [push] (the last op if it isn't closed).
fn matching_pop(ops: &[(u64, Op)], push: usize) -> usize {
    let mut depth = 0;
    for (i, (_, op)) in ops.iter().enumerate().skip(push) {
        match op {
            Op::Push(_) => depth += 1,
            Op::Pop => {
                depth -= 1;
                if depth == 0 {
                    return i;
                }
            }
            _ => {}
        }
    }
    ops.len().saturating_sub(1).max(push)
}

/// A clip rect in whole pixels (edges rounded to the nearest pixel).
fn snap_rect(r: &Rect) -> IRect {
    let l = r.x.round() as i32;
    let t = r.y.round() as i32;
    let rr = r.right().round() as i32;
    let b = r.bottom().round() as i32;
    IRect::new(l, t, (rr - l).max(0), (b - t).max(0))
}

struct Target {
    pixmap: Pixmap,
    origin: (i32, i32),
    id: u32,
}

struct State {
    transform: Transform,
    clip: IRect,
    alpha: f32,
    target: usize,
    /// Set for a layer drawn offscreen: composited on pop.
    offscreen: Option<OffscreenPop>,
}

struct OffscreenPop {
    alpha: f32,
    rounded: Option<(Rect, Radii, Transform)>,
}

struct Painter<'a> {
    targets: Vec<Target>,
    next_target_id: u32,
    masks: Vec<((u32, IRect), Mask)>,
    shadows: &'a mut HashMap<ShadowKey, KeptShadow>,
    /// The renderer's frame number (marks the shadow images drawn).
    frame: u64,
    light: Light,
    caches: &'a HashMap<u64, LayerCache>,
    uses: &'a HashMap<usize, CacheUse>,
    /// Per cached layer: the window px of it not under an opaque cached layer.
    shown: &'a HashMap<usize, Vec<IRect>>,
}

impl Painter<'_> {
    fn replay(&mut self, ops: &[(u64, Op)], placed: &[Placed], layers: &HashMap<usize, LayerInfo>, area: IRect, base: Transform) {
        let mut stack = vec![State { transform: base, clip: area, alpha: 1.0, target: 0, offscreen: None }];
        let mut i = 0;
        while i < ops.len() {
            let op = &ops[i].1;
            let Some(state) = stack.last() else { break };
            match op {
                Op::Push(layer) if layer.cache.is_some() => {
                    // A cached layer: its image, copied where the layer is now.
                    if let Some(u) = self.uses.get(&i).copied() {
                        let clip = state.clip.intersect(&u.clip);
                        let alpha = state.alpha * layer.alpha;
                        if !u.bounds.is_empty() && u.bounds.intersects(&clip) && alpha > 0.0 {
                            self.draw_cached(&u, state.target, clip, alpha, state.transform.pre_concat(layer.transform));
                        }
                        i = u.end + 1;
                    } else {
                        i = matching_pop(ops, i) + 1;
                    }
                    continue;
                }
                Op::Push(layer) => {
                    let info = layers.get(&i).copied().unwrap_or_default();
                    let skip_to = info.end;
                    let t = state.transform.pre_concat(layer.transform);
                    let mut clip = state.clip;
                    if let Some((r, _)) = &layer.clip {
                        clip = clip.intersect(&snap_rect(&map_rect(&t, r)));
                    }
                    let content = info.bounds.intersect(&clip);
                    if layer.alpha <= 0.0 || content.is_empty() || info.ops == 0 {
                        // Nothing of it shows here: skip to its pop.
                        i = skip_to.max(i) + 1;
                        continue;
                    }
                    let rounded = layer.clip.as_ref().filter(|(_, radii)| !radii.is_zero());
                    let needs_offscreen = layer.offscreen || rounded.is_some() || (layer.alpha < 1.0 && info.ops > 1);
                    if needs_offscreen {
                        let Some(pixmap) = Pixmap::new(content.w as u32, content.h as u32) else {
                            i = skip_to.max(i) + 1;
                            continue;
                        };
                        let id = self.next_target_id;
                        self.next_target_id += 1;
                        self.targets.push(Target { pixmap, origin: (content.x, content.y), id });
                        stack.push(State {
                            transform: t,
                            clip: content,
                            alpha: 1.0,
                            target: self.targets.len() - 1,
                            offscreen: Some(OffscreenPop { alpha: layer.alpha * state.alpha, rounded: rounded.map(|(r, radii)| (*r, *radii, t)) }),
                        });
                    } else {
                        let next = State { transform: t, clip, alpha: state.alpha * layer.alpha, target: state.target, offscreen: None };
                        stack.push(next);
                    }
                }
                Op::Pop => {
                    if stack.len() > 1
                        && let Some(done) = stack.pop()
                        && let Some(pop) = done.offscreen
                    {
                        self.composite(done.target, pop);
                    }
                }
                _ => {
                    let p = placed[i];
                    if !p.bounds.is_empty() && p.bounds.intersects(&state.clip) {
                        let state = State { transform: state.transform, clip: state.clip, alpha: state.alpha, target: state.target, offscreen: None };
                        self.draw(op, &state, p.spills || !state.clip.contains_rect(&p.bounds));
                    }
                }
            }
            i += 1;
        }
        // Unbalanced pushes: composite what's open.
        while stack.len() > 1 {
            if let Some(done) = stack.pop()
                && let Some(pop) = done.offscreen
            {
                self.composite(done.target, pop);
            }
        }
    }

    /// Draws cached layer [u]'s image (layer → window [t]) into target [target] within [clip].
    fn draw_cached(&mut self, u: &CacheUse, target: usize, clip: IRect, alpha: f32, t: Transform) {
        let Some(image) = self.caches.get(&u.key).and_then(|c| c.renderer.frame.as_ref()) else {
            return;
        };
        let Some(origin) = self.targets.get(target).map(|t| t.origin) else {
            return;
        };
        let t = t.pre_translate(u.origin.0 as f32, u.origin.1 as f32);
        if is_translate(&t) {
            let (x, y) = (t.tx.round() as i32, t.ty.round() as i32);
            let shown = self.shown.get(&u.index);
            if let Some(dst) = self.targets.get_mut(target) {
                match shown {
                    // Only what isn't covered by an opaque layer drawn after it.
                    Some(rects) => {
                        for r in rects {
                            blit(&mut dst.pixmap, origin, image, (x, y), clip.intersect(r), alpha, u.spec.opaque);
                        }
                    }
                    None => blit(&mut dst.pixmap, origin, image, (x, y), clip, alpha, u.spec.opaque),
                }
            }
            return;
        }
        // Scaled, not turned (a tab's page settling in): filtered by hand.
        if t.kx == 0.0 && t.ky == 0.0 && t.sx > 0.0 && t.sy > 0.0 {
            let shown = self.shown.get(&u.index);
            if let Some(dst) = self.targets.get_mut(target) {
                match shown {
                    Some(rects) => {
                        for r in rects {
                            blit_scaled(&mut dst.pixmap, origin, image, &t, clip.intersect(r), alpha, u.spec.opaque);
                        }
                    }
                    None => blit_scaled(&mut dst.pixmap, origin, image, &t, clip, alpha, u.spec.opaque),
                }
            }
            return;
        }
        // Anything else: through tiny-skia, with a mask when clipped.
        let to_target = t.post_translate(-origin.0 as f32, -origin.1 as f32);
        let clip_local = IRect::new(clip.x - origin.0, clip.y - origin.1, clip.w, clip.h);
        let full =
            self.targets.get(target).map(|t| clip_local.contains_rect(&IRect::new(0, 0, t.pixmap.width() as i32, t.pixmap.height() as i32))).unwrap_or(true);
        let mask_index = if full { None } else { self.mask_for(target, clip_local) };
        let mask = mask_index.and_then(|i| self.masks.get(i)).map(|(_, m)| m);
        let Some(dst) = self.targets.get_mut(target) else {
            return;
        };
        let paint = PixmapPaint { opacity: alpha.clamp(0.0, 1.0), quality: tiny_skia::FilterQuality::Bilinear, ..Default::default() };
        dst.pixmap.draw_pixmap(0, 0, image.as_ref(), &paint, to_target, mask);
    }

    fn composite(&mut self, index: usize, pop: OffscreenPop) {
        if index == 0 || index >= self.targets.len() {
            return;
        }
        let mut target = self.targets.remove(index);
        if let Some((rect, radii, t)) = pop.rounded {
            let to_target = t.post_translate(-target.origin.0 as f32, -target.origin.1 as f32);
            if round_corners(&mut target.pixmap, &rect, &radii, &to_target) {
                // Done by hand: only the corners change.
            } else if let (Some(path), Some(mut mask)) = (rrect_path(rect, radii), Mask::new(target.pixmap.width(), target.pixmap.height())) {
                mask.fill_path(&path, FillRule::Winding, true, to_target);
                target.pixmap.apply_mask(&mask);
            }
        }
        let parent_index = index - 1;
        let Some(parent) = self.targets.get_mut(parent_index) else {
            return;
        };
        // On whole pixels, both premultiplied: the fast copy.
        let clip = IRect::new(parent.origin.0, parent.origin.1, parent.pixmap.width() as i32, parent.pixmap.height() as i32);
        blit(&mut parent.pixmap, parent.origin, &target.pixmap, target.origin, clip, pop.alpha, false);
    }

    /// The index in `masks` of a mask that keeps drawing inside [clip_local] on [target].
    fn mask_for(&mut self, target: usize, clip_local: IRect) -> Option<usize> {
        let id = self.targets.get(target)?.id;
        let found = self.masks.iter().position(|(k, _)| *k == (id, clip_local));
        let index = match found {
            Some(i) => i,
            None => {
                let t = self.targets.get(target)?;
                let mut mask = Mask::new(t.pixmap.width(), t.pixmap.height())?;
                let rect = clip_local.to_rect().to_skia()?;
                mask.fill_path(&tiny_skia::PathBuilder::from_rect(rect), FillRule::Winding, false, Transform::identity());
                if self.masks.len() > 8 {
                    self.masks.remove(0);
                }
                self.masks.push(((id, clip_local), mask));
                self.masks.len() - 1
            }
        };
        Some(index)
    }

    fn draw(&mut self, op: &Op, state: &State, needs_clip: bool) {
        let Some(origin) = self.targets.get(state.target).map(|t| t.origin) else {
            return;
        };
        let to_target = state.transform.post_translate(-origin.0 as f32, -origin.1 as f32);
        let clip_local = IRect::new(state.clip.x - origin.0, state.clip.y - origin.1, state.clip.w, state.clip.h);
        let full = self
            .targets
            .get(state.target)
            .map(|t| clip_local.contains_rect(&IRect::new(0, 0, t.pixmap.width() as i32, t.pixmap.height() as i32)))
            .unwrap_or(true);
        let use_mask = needs_clip && !full;
        // Text is clipped by hand; everything else through a mask when it spills.
        if let Op::Text { paragraph, at, color, align, width } = op {
            let color = color.mul_alpha(state.alpha);
            if let Some(target) = self.targets.get_mut(state.target) {
                if is_translate(&to_target) {
                    text::draw_glyphs(&mut target.pixmap, paragraph, at.x + to_target.tx, at.y + to_target.ty, color, clip_local, *align, *width);
                } else {
                    text::draw_outlines(&mut target.pixmap, paragraph, at.x, at.y, color, to_target, *align, *width);
                }
            }
            return;
        }
        if let Op::Shadow { rect, elevation, ambient, spot } = op {
            self.draw_shadow(state, rect, *elevation, *ambient, *spot, clip_local, use_mask);
            return;
        }
        // A plain gradient rectangle: drawn straight, clipped by hand (gradient.rs).
        if let Op::Fill { rect, radii, fill: fill @ (Fill::Linear { .. } | Fill::Radial { .. }), blend: Blend::SrcOver } = op
            && radii.is_zero()
            && let Some(target) = self.targets.get_mut(state.target)
            && crate::gradient::fill_rect(&mut target.pixmap, rect, fill, state.alpha, &to_target, clip_local)
        {
            return;
        }
        // A plain solid rectangle on whole pixels (backgrounds): filled by hand, clipped.
        if let Op::Fill { rect, radii, fill: Fill::Solid(color), blend: Blend::SrcOver } = op
            && radii.is_zero()
            && let Some(target) = self.targets.get_mut(state.target)
            && fill_solid(&mut target.pixmap, rect, color.mul_alpha(state.alpha), &to_target, clip_local)
        {
            return;
        }
        // An image on whole pixels at its own size: copied, clipped.
        if let Op::Image { image, rect, radii, alpha } = op
            && radii.is_zero()
            && is_translate(&to_target)
            && let Some(target) = self.targets.get_mut(state.target)
        {
            let (tx, ty) = (rect.x + to_target.tx, rect.y + to_target.ty);
            let exact = (rect.w - image.width() as f32).abs() < 0.01
                && (rect.h - image.height() as f32).abs() < 0.01
                && (tx - tx.round()).abs() < 0.01
                && (ty - ty.round()).abs() < 0.01;
            if exact {
                blit(&mut target.pixmap, (0, 0), &image.pixmap, (tx.round() as i32, ty.round() as i32), clip_local, alpha * state.alpha, false);
                return;
            }
        }
        // The mask is borrowed beside the target (no copy of it per op).
        let mask_index = if use_mask { self.mask_for(state.target, clip_local) } else { None };
        let mask = mask_index.and_then(|i| self.masks.get(i)).map(|(_, m)| m);
        let Some(target) = self.targets.get_mut(state.target) else {
            return;
        };
        let pixmap = &mut target.pixmap;
        match op {
            Op::Fill { rect, radii, fill, blend } => {
                let Some(mut paint) = fill.to_paint(state.alpha) else {
                    return;
                };
                paint.blend_mode = blend.to_skia();
                if radii.is_zero() && to_target.kx == 0.0 && to_target.ky == 0.0 {
                    if let Some(r) = rect.to_skia() {
                        pixmap.fill_rect(r, &paint, to_target, mask);
                    }
                } else if let Some(path) = rrect_path(*rect, *radii) {
                    pixmap.fill_path(&path, &paint, FillRule::Winding, to_target, mask);
                }
            }
            Op::Stroke { rect, radii, width, fill } => {
                let Some(paint) = fill.to_paint(state.alpha) else {
                    return;
                };
                if let Some(path) = rrect_path(*rect, *radii) {
                    let stroke = tiny_skia::Stroke { width: *width, ..Default::default() };
                    pixmap.stroke_path(&path, &paint, &stroke, to_target, mask);
                }
            }
            Op::Path { path, fill, stroke, .. } => {
                let Some(paint) = fill.to_paint(state.alpha) else {
                    return;
                };
                match stroke {
                    Some(width) => {
                        let s = tiny_skia::Stroke {
                            width: *width,
                            line_cap: tiny_skia::LineCap::Round,
                            line_join: tiny_skia::LineJoin::Round,
                            ..Default::default()
                        };
                        pixmap.stroke_path(path, &paint, &s, to_target, mask);
                    }
                    None => pixmap.fill_path(path, &paint, FillRule::Winding, to_target, mask),
                }
            }
            Op::Image { image, rect, radii, alpha } => {
                let alpha = alpha * state.alpha;
                let (iw, ih) = (image.width() as f32, image.height() as f32);
                let tx = rect.x * to_target.sx + to_target.tx;
                let ty = rect.y * to_target.sy + to_target.ty;
                let exact = radii.is_zero()
                    && is_translate(&to_target)
                    && (rect.w - iw).abs() < 0.01
                    && (rect.h - ih).abs() < 0.01
                    && (tx - tx.round()).abs() < 0.01
                    && (ty - ty.round()).abs() < 0.01;
                if exact {
                    // A copy on whole pixels (the clip is a rect: no mask needed).
                    blit(pixmap, (0, 0), &image.pixmap, (tx.round() as i32, ty.round() as i32), clip_local, alpha, false);
                } else if let Some(path) = rrect_path(*rect, *radii) {
                    let to_rect = Transform::from_row(rect.w / iw, 0.0, 0.0, rect.h / ih, rect.x, rect.y);
                    let shader = tiny_skia::Pattern::new(image.pixmap.as_ref(), tiny_skia::SpreadMode::Pad, tiny_skia::FilterQuality::Bilinear, alpha, to_rect);
                    let paint = tiny_skia::Paint { shader, anti_alias: true, ..Default::default() };
                    pixmap.fill_path(&path, &paint, FillRule::Winding, to_target, mask);
                }
            }
            _ => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_shadow(&mut self, state: &State, shape: &Radii2, elevation: f32, ambient: Color, spot: Color, clip_local: IRect, use_mask: bool) {
        let Some(origin) = self.targets.get(state.target).map(|t| t.origin) else {
            return;
        };
        let mask_index = if use_mask { self.mask_for(state.target, clip_local) } else { None };
        for (part, color) in shadow_layers(&state.transform, shape, elevation, ambient, spot, self.light) {
            let Some((pixmap, x, y)) = shadow_pixmap(self.shadows, &part, color, self.frame) else {
                continue;
            };
            let mask = mask_index.and_then(|i| self.masks.get(i)).map(|(_, m)| m);
            let Some(target) = self.targets.get_mut(state.target) else {
                return;
            };
            let paint = PixmapPaint { opacity: state.alpha.clamp(0.0, 1.0), ..Default::default() };
            target.pixmap.draw_pixmap(x - origin.0, y - origin.1, pixmap.as_ref().as_ref(), &paint, Transform::identity(), mask);
        }
    }
}

/// One shadow layer in window coordinates: the outer edge of its penumbra, and its width.
#[derive(Clone, Copy, Debug)]
struct ShadowPart {
    outer: Rect,
    radii: Radii,
    blur: f32,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct ShadowKey {
    size: (u32, u32),
    frac: (u8, u8),
    radii: [u32; 4],
    blur: u32,
    color: u32,
}

/// Ambient and spot parts (SkShadowUtils' rrect shadows: AmbientBlurRadius/AmbientRecipAlpha,
/// GetSpotParams).
fn shadow_parts(t: &Transform, shape: &Radii2, elevation: f32, light: Light) -> [Option<ShadowPart>; 2] {
    if elevation <= 0.0 {
        return [None, None];
    }
    let rect = map_rect(t, &shape.rect);
    let radii = shape.radii.scaled(t.sx);
    let z = elevation * t.sx;
    // Ambient.
    let inset = (z * 64.0 / 128.0).min(300.0 * 64.0 / 128.0);
    let recip = 1.0 + (z / 128.0).max(0.0);
    let ambient_blur = inset * recip;
    let ambient = ShadowPart { outer: rect.inset(-inset), radii: Radii(radii.0.map(|r| r + inset)), blur: ambient_blur.max(0.5) };
    // Spot.
    let pin = |v: f32, lo: f32, hi: f32| v.clamp(lo, hi);
    let z_ratio = pin(z / (light.z - z).max(1e-3), 0.0, 0.95);
    let blur = light.radius * z_ratio;
    let scale = pin(light.z / (light.z - z).max(1e-3), 1.0, 1.95);
    let c = rect.center();
    let (dx, dy) = (-z_ratio * (light.x - c.x), -z_ratio * (light.y - c.y));
    let sw = rect.w * scale;
    let sh = rect.h * scale;
    let scaled = Rect::new(c.x - sw / 2.0 + dx, c.y - sh / 2.0 + dy, sw, sh);
    let spot = ShadowPart { outer: scaled.inset(-blur / 2.0), radii: Radii(radii.0.map(|r| r * scale + blur / 2.0)), blur: blur.max(0.5) };
    [Some(ambient), Some(spot)]
}

fn shadow_bounds(t: &Transform, shape: &Radii2, elevation: f32, light: Light) -> Option<Rect> {
    let parts = shadow_parts(t, shape, elevation, light);
    let mut out: Option<Rect> = None;
    for p in parts.iter().flatten() {
        let r = p.outer.inset(-1.0);
        out = Some(match out {
            Some(o) => o.union(&r),
            None => r,
        });
    }
    out
}

/// A shadow image kept, and the renderer frame it was last drawn in.
struct KeptShadow {
    pixmap: Rc<Pixmap>,
    drawn: u64,
}

/// The parts of a shadow drawn ([Op::Shadow] seen through [t]), each with its colour.
fn shadow_layers(t: &Transform, shape: &Radii2, elevation: f32, ambient: Color, spot: Color, light: Light) -> impl Iterator<Item = (ShadowPart, Color)> {
    let parts = shadow_parts(t, shape, elevation, light);
    let colors = [ambient.mul_alpha(AMBIENT_ALPHA), spot.mul_alpha(SPOT_ALPHA)];
    parts.into_iter().zip(colors).filter_map(|(part, color)| Some((part?, color)).filter(|(_, c)| !c.is_transparent()))
}

/// Where a shadow part's image goes (window px) and what it's kept under.
struct ShadowPlace {
    key: ShadowKey,
    x0: f32,
    y0: f32,
    fx: f32,
    fy: f32,
    w: u32,
    h: u32,
}

fn shadow_place(part: &ShadowPart, color: Color) -> ShadowPlace {
    let x0 = part.outer.x.floor();
    let y0 = part.outer.y.floor();
    let fx = part.outer.x - x0;
    let fy = part.outer.y - y0;
    let w = (part.outer.right() - x0).ceil().max(1.0) as u32;
    let h = (part.outer.bottom() - y0).ceil().max(1.0) as u32;
    let key = ShadowKey {
        size: (w, h),
        frac: ((fx * 8.0) as u8, (fy * 8.0) as u8),
        radii: part.radii.0.map(|r| (r * 4.0) as u32),
        blur: (part.blur * 4.0) as u32,
        color: color.0,
    };
    ShadowPlace { key, x0, y0, fx, fy, w, h }
}

/// The shadow part as a pixmap and where its top-left goes (window px), marked as drawn in
/// [frame].
fn shadow_pixmap(cache: &mut HashMap<ShadowKey, KeptShadow>, part: &ShadowPart, color: Color, frame: u64) -> Option<(Rc<Pixmap>, i32, i32)> {
    let ShadowPlace { key, x0, y0, fx, fy, w, h } = shadow_place(part, color);
    if let Some(kept) = cache.get_mut(&key) {
        kept.drawn = frame;
        return Some((kept.pixmap.clone(), x0 as i32, y0 as i32));
    }
    let pixmap = Rc::new(build_shadow(w, h, fx, fy, part, color)?);
    cache.insert(key, KeptShadow { pixmap: pixmap.clone(), drawn: frame });
    Some((pixmap, x0 as i32, y0 as i32))
}

/// Shadow images this big are made in bands of rows on several threads (a Now playing cover's
/// is ~120 000 pixels: ~2.5 ms on one core, in the frames of a panel sliding in).
const SHADOW_THREADED_PX: u32 = 60_000;

fn build_shadow(w: u32, h: u32, fx: f32, fy: f32, part: &ShadowPart, color: Color) -> Option<Pixmap> {
    let mut pixmap = Pixmap::new(w, h)?;
    let (ow, oh) = (part.outer.w, part.outer.h);
    let blur = part.blur;
    let (r, g, b, a) = (color.red(), color.green(), color.blue(), color.alpha());
    let shade = |t: f32| -> [u8; 4] {
        let k = ((-(1.0 - t) * (1.0 - t) * 4.0).exp() - 0.018).max(0.0);
        let alpha = a * k;
        [(r * alpha * 255.0 + 0.5) as u8, (g * alpha * 255.0 + 0.5) as u8, (b * alpha * 255.0 + 0.5) as u8, (alpha * 255.0 + 0.5) as u8]
    };
    // Well inside (past the blur and the corners, with a pixel to spare) the edge is more than
    // the blur away: every pixel there is the same, the shade at t = 1. Only the band along the
    // edges needs the distance (most of a big shadow's pixels are inside).
    let corner = part.radii.0.iter().fold(0.0f32, |m, r| m.max(*r)).min(ow / 2.0).min(oh / 2.0).max(0.0);
    let inset = blur + corner + 1.0;
    let inside = shade(1.0);
    let radii = part.radii;
    // Rows [y0, y0 + rows.len() / w / 4): each pixel on its own, so any split gives the same.
    let fill_rows = |rows: &mut [u8], y0: u32| {
        for (n, row) in rows.chunks_exact_mut(w as usize * 4).enumerate() {
            let y = (y0 + n as u32) as f32 + 0.5 - fy;
            let inner_row = y >= inset && y <= oh - inset;
            for (px, pixel) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let x = px as f32 + 0.5 - fx;
                if inner_row && x >= inset && x <= ow - inset {
                    *pixel = inside;
                    continue;
                }
                let d = rrect_sdf(x, y, ow, oh, &radii);
                if d >= 0.0 {
                    continue;
                }
                *pixel = shade((-d / blur).clamp(0.0, 1.0));
            }
        }
    };
    let data = pixmap.data_mut();
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).clamp(1, 4) as u32;
    if threads == 1 || w * h < SHADOW_THREADED_PX {
        fill_rows(data, 0);
    } else {
        let band_rows = h.div_ceil(threads);
        std::thread::scope(|scope| {
            for (i, band) in data.chunks_mut((band_rows * w * 4) as usize).enumerate() {
                let fill_rows = &fill_rows;
                scope.spawn(move || fill_rows(band, i as u32 * band_rows));
            }
        });
    }
    Some(pixmap)
}

/// Signed distance from (x, y) to the edge of a w×h rounded rect at the origin
/// (negative inside).
fn rrect_sdf(x: f32, y: f32, w: f32, h: f32, radii: &Radii) -> f32 {
    let cx = w / 2.0;
    let cy = h / 2.0;
    let px = x - cx;
    let py = y - cy;
    let [tl, tr, br, bl] = radii.0;
    let r = if px >= 0.0 {
        if py >= 0.0 { br } else { tr }
    } else if py >= 0.0 {
        bl
    } else {
        tl
    };
    let r = r.min(cx).min(cy).max(0.0);
    let qx = px.abs() - (cx - r);
    let qy = py.abs() - (cy - r);
    let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    outside + qx.max(qy).min(0.0) - r
}

/// Whether this CPU has AVX2 (checked once): the copies below then run twice as wide.
fn wide_simd() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        static WIDE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *WIDE.get_or_init(|| std::arch::is_x86_feature_detected!("avx2"))
    }
    #[cfg(not(target_arch = "x86_64"))]
    false
}

/// [f] compiled for AVX2 where the CPU has it, else for the baseline.
macro_rules! with_wide_simd {
    ($name:ident($($arg:ident: $ty:ty),*) $body:block) => {
        #[cfg(target_arch = "x86_64")]
        #[target_feature(enable = "avx2")]
        fn wide($($arg: $ty),*) $body
        fn narrow($($arg: $ty),*) $body
        #[cfg(target_arch = "x86_64")]
        if wide_simd() {
            // SAFETY: the CPU has AVX2 (checked above).
            return unsafe { wide($($arg),*) };
        }
        return narrow($($arg),*);
    };
}

/// Rounds [pixmap]'s content to [rect] (mapped by [t]) with [radii], if the rect lands on whole
/// pixels unscaled and the pixmap lies inside it (a rounded clip's offscreen): only the corner
/// squares are touched, each pixel scaled by how much of it the arc covers. False (nothing
/// done) otherwise.
fn round_corners(pixmap: &mut Pixmap, rect: &Rect, radii: &Radii, t: &Transform) -> bool {
    if t.kx != 0.0 || t.ky != 0.0 || (t.sx - 1.0).abs() > 1e-4 || (t.sy - 1.0).abs() > 1e-4 {
        return false;
    }
    let (l, top, r, b) = (rect.x + t.tx, rect.y + t.ty, rect.right() + t.tx, rect.bottom() + t.ty);
    let whole = |v: f32| (v - v.round()).abs() < 1e-3;
    let (w, h) = (pixmap.width() as f32, pixmap.height() as f32);
    if !(whole(l) && whole(top) && whole(r) && whole(b)) || l > 0.5 || top > 0.5 || r < w - 0.5 || b < h - 0.5 {
        return false;
    }
    let [tl, tr, br, bl] = radii.0;
    // Each corner: its circle's centre and which way is outward.
    let corners = [(tl, l + tl, top + tl, -1.0, -1.0), (tr, r - tr, top + tr, 1.0, -1.0), (br, r - br, b - br, 1.0, 1.0), (bl, l + bl, b - bl, -1.0, 1.0)];
    let (pw, ph) = (pixmap.width() as i32, pixmap.height() as i32);
    let data = pixmap.data_mut();
    for (radius, cx, cy, sx, sy) in corners {
        if radius <= 0.0 {
            continue;
        }
        // The corner square, in pixels.
        let (x0, x1) = if sx < 0.0 { (cx - radius, cx) } else { (cx, cx + radius) };
        let (y0, y1) = if sy < 0.0 { (cy - radius, cy) } else { (cy, cy + radius) };
        let (x0, x1) = ((x0.floor() as i32).max(0), (x1.ceil() as i32).min(pw));
        let (y0, y1) = ((y0.floor() as i32).max(0), (y1.ceil() as i32).min(ph));
        for y in y0..y1 {
            let dy = y as f32 + 0.5 - cy;
            for x in x0..x1 {
                let dx = x as f32 + 0.5 - cx;
                let coverage = (radius - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0.0, 1.0);
                if coverage >= 1.0 {
                    continue;
                }
                let k = (coverage * 256.0) as u16;
                let i = ((y * pw + x) * 4) as usize;
                for c in &mut data[i..i + 4] {
                    *c = ((*c as u16 * k) >> 8) as u8;
                }
            }
        }
    }
    true
}

/// Fills [rect] (mapped by [t], axis-aligned) with [color] inside [clip], if it lands on whole
/// pixels; false (nothing drawn) otherwise.
fn fill_solid(pixmap: &mut Pixmap, rect: &Rect, color: Color, t: &Transform, clip: IRect) -> bool {
    if t.kx != 0.0 || t.ky != 0.0 || t.sx <= 0.0 || t.sy <= 0.0 {
        return false;
    }
    let (l, r, top, b) = (rect.x * t.sx + t.tx, rect.right() * t.sx + t.tx, rect.y * t.sy + t.ty, rect.bottom() * t.sy + t.ty);
    let whole = |v: f32| (v - v.round()).abs() < 1e-3;
    if !(whole(l) && whole(r) && whole(top) && whole(b)) {
        return false;
    }
    let (x0, y0) = (l.round() as i32, top.round() as i32);
    let area = IRect::new(x0, y0, r.round() as i32 - x0, b.round() as i32 - y0).intersect(&clip).intersect(&IRect::new(
        0,
        0,
        pixmap.width() as i32,
        pixmap.height() as i32,
    ));
    if area.is_empty() || color.is_transparent() {
        return true;
    }
    let c = color.to_skia().premultiply().to_color_u8();
    let px = [c.red(), c.green(), c.blue(), c.alpha()];
    let w = pixmap.width() as usize;
    let data = pixmap.data_mut();
    let n = area.w as usize * 4;
    let opaque = px[3] == 255;
    let row_of: Vec<u8> = px.iter().copied().cycle().take(n).collect();
    for y in area.y..area.bottom() {
        let d0 = (y as usize * w + area.x as usize) * 4;
        let row = &mut data[d0..d0 + n];
        if opaque {
            row.copy_from_slice(&row_of);
        } else {
            blend_row(row, &row_of, 256, false);
        }
    }
    true
}

/// One row of [blit]: [src] onto [dst] (RGBA bytes) at alpha [a] (of 256). Per channel in
/// 16 bits, plain loops the compiler turns into SIMD.
fn blend_row(dst: &mut [u8], src: &[u8], a: u32, opaque: bool) {
    with_wide_simd!(blend(dst: &mut [u8], src: &[u8], a: u32, opaque: bool) { blend_row_body(dst, src, a, opaque) });
}

#[inline(always)]
fn blend_row_body(dst: &mut [u8], src: &[u8], a: u32, opaque: bool) {
    if opaque && a >= 256 {
        dst.copy_from_slice(src);
    } else if opaque {
        // Opaque source at alpha a: src × a + dst × (1 − a).
        let (a, k) = (a as u16, (256 - a) as u16);
        for (d, s) in dst.iter_mut().zip(src) {
            *d = ((*s as u16 * a + *d as u16 * k + 128) >> 8) as u8;
        }
    } else {
        // Premultiplied source over: src × a + dst × (1 − src alpha × a). In 32 bits: with a
        // below full, the sum can pass 16.
        for (d, s) in dst.as_chunks_mut::<4>().0.iter_mut().zip(src.as_chunks::<4>().0) {
            // 256 × (1 − src alpha × a), rounded (× 257 / 65536 ≈ / 255).
            let k = 256 - ((s[3] as u32 * a * 257 + 32768) >> 16);
            for c in 0..4 {
                d[c] = ((s[c] as u32 * a + d[c] as u32 * k + 128) >> 8).min(255) as u8;
            }
        }
    }
}

/// Draws [src] (premultiplied) with its top left at window px [at] into [dst] (whose top left
/// is at window px [origin]), only within [clip], at [alpha]. [opaque]: every source pixel is
/// opaque, so at full alpha it's a plain copy.
fn blit(dst: &mut Pixmap, origin: (i32, i32), src: &Pixmap, at: (i32, i32), clip: IRect, alpha: f32, opaque: bool) {
    let (dw, dh) = (dst.width() as i32, dst.height() as i32);
    let (sw, sh) = (src.width() as i32, src.height() as i32);
    let area = IRect::new(at.0, at.1, sw, sh).intersect(&clip).intersect(&IRect::new(origin.0, origin.1, dw, dh));
    let a = (alpha.clamp(0.0, 1.0) * 256.0).round() as u32;
    if area.is_empty() || a == 0 {
        return;
    }
    let (src_data, dst_data) = (src.data(), dst.data_mut());
    let n = area.w as usize * 4;
    for y in area.y..area.bottom() {
        let s0 = (((y - at.1) * sw + (area.x - at.0)) * 4) as usize;
        let d0 = (((y - origin.1) * dw + (area.x - origin.0)) * 4) as usize;
        blend_row(&mut dst_data[d0..d0 + n], &src_data[s0..s0 + n], a, opaque);
    }
}

/// [src] scaled by [t] (image px → window px: scale and offset only), bilinear, drawn as [blit]
/// does. The image's edges are hard (pages on black). Nearly unscaled (under a pixel across
/// the image), it's copied on whole pixels.
fn blit_scaled(dst: &mut Pixmap, origin: (i32, i32), src: &Pixmap, t: &Transform, clip: IRect, alpha: f32, opaque: bool) {
    let (dw, dh) = (dst.width() as i32, dst.height() as i32);
    let (sw, sh) = (src.width() as i32, src.height() as i32);
    if sw < 2 || sh < 2 {
        return;
    }
    let landed = map_rect(t, &Rect::new(0.0, 0.0, sw as f32, sh as f32));
    if (landed.w - sw as f32).abs() < 1.0 && (landed.h - sh as f32).abs() < 1.0 {
        blit(dst, origin, src, (landed.x.round() as i32, landed.y.round() as i32), clip, alpha, opaque);
        return;
    }
    let (l, tp) = (landed.x.round() as i32, landed.y.round() as i32);
    let landed = IRect::new(l, tp, landed.right().round() as i32 - l, landed.bottom().round() as i32 - tp);
    let area = landed.intersect(&clip).intersect(&IRect::new(origin.0, origin.1, dw, dh));
    let a = (alpha.clamp(0.0, 1.0) * 256.0).round() as u32;
    if area.is_empty() || a == 0 {
        return;
    }
    // Each target pixel's centre in the image, less half a pixel: the left/top one of the
    // four nearest pixels and how far toward the next (of 256). Columns are the same on
    // every row: worked out once.
    let (inv_x, inv_y) = (1.0 / t.sx, 1.0 / t.sy);
    let sample = |v: f32, size: i32| -> (usize, u16) {
        let v = v.clamp(0.0, (size - 1) as f32 - 1.0 / 256.0);
        let i = v.floor();
        (i as usize, ((v - i) * 256.0) as u16)
    };
    let columns: Vec<(usize, u16)> = (area.x..area.right()).map(|x| sample((x as f32 + 0.5 - t.tx) * inv_x - 0.5, sw)).collect();
    let stride = sw as usize * 4;
    // Per row: the two source rows blended first (contiguous: SIMD), then across into a row
    // of the result, then that row drawn as [blit] draws one. A page-sized area is split into
    // bands of rows on a few threads (the sampling across can't use SIMD).
    let (first, last) = (columns.first().map_or(0, |c| c.0) * 4, (columns.last().map_or(0, |c| c.0) + 2) * 4);
    let src_data = src.data();
    let row_bytes = dw as usize * 4;
    let rows = &mut dst.data_mut()[(area.y - origin.1) as usize * row_bytes..(area.bottom() - origin.1) as usize * row_bytes];
    let band = |y_first: i32, rows: &mut [u8]| {
        let mut blended = vec![0u8; last];
        let mut across = vec![0u8; area.w as usize * 4];
        for (r, out) in rows.chunks_exact_mut(row_bytes).enumerate() {
            let y = y_first + r as i32;
            let (y0, fy) = sample((y as f32 + 0.5 - t.ty) * inv_y - 0.5, sh);
            let (row0, row1) = (&src_data[y0 * stride + first..y0 * stride + last], &src_data[(y0 + 1) * stride + first..(y0 + 1) * stride + last]);
            scale_row(&mut blended[first..last], row0, row1, fy, &mut across, &columns, first / 4);
            let d0 = (area.x - origin.0) as usize * 4;
            blend_row(&mut out[d0..d0 + across.len()], &across, a, opaque);
        }
    };
    let threads = if area.area() > 200_000 { std::thread::available_parallelism().map_or(1, |n| n.get()).clamp(1, 4) } else { 1 };
    if threads == 1 {
        band(area.y, rows);
        return;
    }
    let per = (area.h as usize).div_ceil(threads);
    std::thread::scope(|scope| {
        for (i, chunk) in rows.chunks_mut(per * row_bytes).enumerate() {
            let band = &band;
            scope.spawn(move || band(area.y + (i * per) as i32, chunk));
        }
    });
}

/// One row of [blit_scaled]: rows [row0] and [row1] (from pixel [skip] on) blended by [fy]
/// into [blended], then sampled across at [columns] into [across].
fn scale_row(blended: &mut [u8], row0: &[u8], row1: &[u8], fy: u16, across: &mut [u8], columns: &[(usize, u16)], skip: usize) {
    with_wide_simd!(scale(blended: &mut [u8], row0: &[u8], row1: &[u8], fy: u16, across: &mut [u8], columns: &[(usize, u16)], skip: usize) {
        let gy = 256 - fy;
        for ((b, p0), p1) in blended.iter_mut().zip(row0).zip(row1) {
            *b = ((*p0 as u16 * gy + *p1 as u16 * fy + 128) >> 8) as u8;
        }
        let pairs = blended.as_chunks::<4>().0;
        for (c, &(x0, fx)) in across.as_chunks_mut::<4>().0.iter_mut().zip(columns) {
            let (p, q, gx) = (&pairs[x0 - skip], &pairs[x0 - skip + 1], 256 - fx);
            for k in 0..4 {
                c[k] = ((p[k] as u16 * gx + q[k] as u16 * fx + 128) >> 8) as u8;
            }
        }
    });
}

/// Copies [src] into [dst] at (x, y).
fn copy_into(dst: &mut Pixmap, src: &Pixmap, x: i32, y: i32) {
    let dw = dst.width() as i32;
    let dh = dst.height() as i32;
    let sw = src.width() as i32;
    let sh = src.height() as i32;
    let x0 = x.max(0);
    let y0 = y.max(0);
    let x1 = (x + sw).min(dw);
    let y1 = (y + sh).min(dh);
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let row_bytes = ((x1 - x0) * 4) as usize;
    let src_data = src.data();
    let dst_data = dst.data_mut();
    for row in y0..y1 {
        let s = (((row - y) * sw + (x0 - x)) * 4) as usize;
        let d = ((row * dw + x0) * 4) as usize;
        dst_data[d..d + row_bytes].copy_from_slice(&src_data[s..s + row_bytes]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A glow drawn from its kept image looks like its fills drawn straight onto the page.
    #[test]
    fn fills_image_looks_like_the_fills() {
        use crate::geom::Point;
        use crate::paint::{Blend, Fill, Layer, fills_image};
        let (w, h) = (400u32, 260u32);
        let light = Light::for_window(w as f32, h as f32, 1.0);
        let accent = Color(0xFF_E0_40_80);
        let stops = |a: Color, b: Color| -> Rc<[(f32, Color)]> { Rc::from(vec![(0.0, a), (1.0, b)]) };
        let all = Rect::new(0.0, 0.0, w as f32, h as f32);
        let fills = vec![
            (
                all,
                Fill::Radial {
                    center: Point::new(48.0, 5.0),
                    radius: 460.0,
                    stops: Rc::from(vec![(0.0, accent.with_alpha(0.4)), (0.5, accent.with_alpha(0.12)), (1.0, Color::TRANSPARENT)]),
                },
            ),
            (all, Fill::Radial { center: Point::new(380.0, 26.0), radius: 280.0, stops: stops(accent.with_alpha(0.2), Color::TRANSPARENT) }),
            (all, Fill::Linear { from: Point::new(0.0, 143.0), to: Point::new(0.0, 260.0), stops: stops(Color::TRANSPARENT, Color::BLACK) }),
        ];
        let image = fills_image(1, w as f32, h as f32, &fills).unwrap();
        assert!(Rc::ptr_eq(&image, &fills_image(1, w as f32, h as f32, &fills).unwrap()), "the same fills give the same image");
        for alpha in [1.0, 0.45] {
            let mut layer = Layer::identity();
            layer.alpha = alpha;
            let background = (1, Op::Fill { rect: all, radii: Radii::ZERO, fill: Fill::Solid(Color(0xFF_10_10_10)), blend: Blend::SrcOver });
            let mut straight = vec![background.clone(), (2, Op::Push(Box::new(layer.clone())))];
            for (n, (rect, fill)) in fills.iter().enumerate() {
                straight.push((10 + n as u64, Op::Fill { rect: *rect, radii: Radii::ZERO, fill: fill.clone(), blend: Blend::SrcOver }));
            }
            straight.push((3, Op::Pop));
            let as_image = vec![
                background,
                (2, Op::Push(Box::new(layer))),
                (10, Op::Image { image: image.clone(), rect: all, radii: Radii::ZERO, alpha: 1.0 }),
                (3, Op::Pop),
            ];
            let (mut a, mut b) = (Renderer::new(Color::BLACK), Renderer::new(Color::BLACK));
            a.render(&DisplayList { ops: straight }, w, h, light, true);
            b.render(&DisplayList { ops: as_image }, w, h, light, true);
            let worst = a.frame().unwrap().data().iter().zip(b.frame().unwrap().data()).map(|(x, y)| x.abs_diff(*y)).max().unwrap();
            assert!(worst <= 2, "alpha {alpha}: off by {worst}");
        }
        crate::paint::release_fill_images();
    }

    /// Shadow images kept are those of the shadows on screen: one whose colour fades frame by
    /// frame holds only its current image, one that stays keeps its image even in frames that
    /// don't paint it, and what's painted is what a fresh renderer paints.
    #[test]
    fn shadow_images_kept_are_the_ones_on_screen() {
        let (w, h) = (420u32, 320u32);
        let light = Light::for_window(w as f32, h as f32, 1.0);
        let shadow =
            |rect: Rect, elevation: f32, color: Color| Op::Shadow { rect: Radii2 { rect, radii: Radii::all(12.0) }, elevation, ambient: color, spot: color };
        let still = Rect::new(16.0, 16.0, 80.0, 50.0);
        let fading = Rect::new(260.0, 160.0, 110.0, 110.0);
        let scene = |step: u32, with_fading: bool| {
            let mut ops = vec![
                (
                    1,
                    Op::Fill {
                        rect: Rect::new(0.0, 0.0, w as f32, h as f32),
                        radii: Radii::ZERO,
                        fill: Fill::Solid(Color(0xFF_10_10_10)),
                        blend: Blend::SrcOver,
                    },
                ),
                (2, shadow(still, 10.0, Color::BLACK)),
            ];
            if with_fading {
                let red = 0x40 + step * 9;
                ops.push((3, shadow(fading, 24.0, Color(0xFF_00_20_30 | (red << 16)))));
            }
            DisplayList { ops }
        };
        let still_keys: Vec<ShadowKey> =
            shadow_layers(&Transform::identity(), &Radii2 { rect: still, radii: Radii::all(12.0) }, 10.0, Color::BLACK, Color::BLACK, light)
                .map(|(part, color)| shadow_place(&part, color).key)
                .collect();
        let images_of = |r: &Renderer, _: Rect| -> Vec<Rc<Pixmap>> { still_keys.iter().filter_map(|k| r.shadows.get(k)).map(|s| s.pixmap.clone()).collect() };
        let mut r = Renderer::new(Color::BLACK);
        r.render(&scene(0, true), w, h, light, true);
        assert_eq!(r.shadows.len(), 4, "two parts each");
        let still_images = images_of(&r, still);
        assert_eq!(still_images.len(), 2);
        for step in 1..40 {
            r.render(&scene(step, true), w, h, light, false);
            assert!(!r.damage.iter().any(|d| d.intersects(&IRect::new(0, 0, 130, 100))), "the still shadow isn't painted again");
            let recent = (step as usize + 1).min(SHADOW_FRAMES_KEPT as usize);
            assert!(r.shadows.len() <= SHADOWS_KEPT, "step {step}: never more than {SHADOWS_KEPT}");
            if 2 + 2 * recent <= SHADOWS_KEPT {
                assert_eq!(r.shadows.len(), 2 + 2 * recent, "step {step}: the fading shadow's last few images, and the still one's");
            }
            let now = images_of(&r, still);
            assert!(now.len() == 2 && now.iter().zip(&still_images).all(|(a, b)| Rc::ptr_eq(a, b)), "the still shadow's images are kept, not made again");
        }
        let mut fresh = Renderer::new(Color::BLACK);
        fresh.render(&scene(39, true), w, h, light, true);
        assert_eq!(r.frame().unwrap().data(), fresh.frame().unwrap().data(), "painted bit by bit as a fresh renderer paints it");
        r.trim();
        assert_eq!(r.shadows.len(), 4, "quiet: only the images on screen");
        r.render(&scene(39, false), w, h, light, false);
        r.trim();
        assert_eq!(r.shadows.len(), 2, "a shadow that left takes its images with it");
    }

    /// Once the window settles, off-screen page images stay only for pages you can go back to,
    /// and those keep only their own image (not the row images inside); pages on screen keep
    /// everything, and nothing on screen changes.
    #[test]
    fn settle_keeps_only_pages_you_can_go_back_to() {
        use crate::paint::{Blend, Layer};
        let (w, h) = (200u32, 120u32);
        let light = Light::for_window(w as f32, h as f32, 1.0);
        let all = Rect::new(0.0, 0.0, w as f32, h as f32);
        let fill = |key: u64, rect: Rect, color: u32| (key, Op::Fill { rect, radii: Radii::ZERO, fill: Fill::Solid(Color(color)), blend: Blend::SrcOver });
        let push = |key: u64, w: u32, h: u32, opaque: bool, owner: u64| {
            let spec = CacheSpec { w, h, opaque, pad: 0, slid: (0, 0), owner };
            (key, Op::Push(Box::new(Layer { cache: Some(spec), ..Layer::identity() })))
        };
        // A page (owner [page]) with one row kept as an image inside it.
        let page = |key: u64, page: u64, color: u32| {
            vec![
                push(key, w, h, true, page),
                fill(key + 1, all, color),
                push(key + 2, 120, 30, false, 0),
                fill(key + 3, Rect::new(0.0, 0.0, 120.0, 30.0), 0xFF_E0_E0_E0),
                (key + 4, Op::Pop),
                (key + 5, Op::Pop),
            ]
        };
        let mut r = Renderer::new(Color::BLACK);
        r.render(&DisplayList { ops: page(100, 1, 0xFF_30_10_10) }, w, h, light, true);
        r.render(&DisplayList { ops: page(200, 2, 0xFF_10_30_10) }, w, h, light, false);
        r.render(&DisplayList { ops: page(300, 3, 0xFF_10_10_30) }, w, h, light, false);
        assert_eq!(r.caches.len(), 3, "pages 1 and 2 are kept off screen ({PAGES_KEPT} kept)");
        assert!(r.caches.values().all(|c| c.renderer.caches.len() == 1), "each with its row image");
        let shown = r.frame().unwrap().data().to_vec();
        // Page 1 was closed; 2 is under the one showing.
        keep_layers_of([2, 3]);
        r.settle();
        assert!(!r.caches.contains_key(&100), "a page you can't go back to lets its image go");
        assert_eq!(r.caches[&200].renderer.caches.len(), 0, "a page kept off screen keeps only its own image");
        assert!(r.caches[&200].renderer.frame().is_some());
        assert_eq!(r.caches[&300].renderer.caches.len(), 1, "the page on screen keeps everything");
        assert_eq!(r.frame().unwrap().data(), &shown[..], "nothing on screen changes");
        r.render(&DisplayList { ops: page(300, 3, 0xFF_10_10_30) }, w, h, light, false);
        assert!(r.damage.is_empty(), "and the next frame paints nothing");
        // Going back to page 2 shows it as it was.
        r.render(&DisplayList { ops: page(200, 2, 0xFF_10_30_10) }, w, h, light, false);
        let mut fresh = Renderer::new(Color::BLACK);
        fresh.render(&DisplayList { ops: page(200, 2, 0xFF_10_30_10) }, w, h, light, true);
        assert_eq!(r.frame().unwrap().data(), fresh.frame().unwrap().data());
        OWNERS_KEPT.with(|k| *k.borrow_mut() = None);
    }

    /// Shadow images are bit for bit what working out every pixel gives (the inside is filled
    /// without it).
    #[test]
    fn shadow_inside_is_exact() {
        let slow = |w: u32, h: u32, fx: f32, fy: f32, part: &ShadowPart, color: Color| -> Vec<u8> {
            let (ow, oh, blur) = (part.outer.w, part.outer.h, part.blur);
            let (r, g, b, a) = (color.red(), color.green(), color.blue(), color.alpha());
            let mut data = vec![0u8; (w * h * 4) as usize];
            for py in 0..h {
                let y = py as f32 + 0.5 - fy;
                for px in 0..w {
                    let x = px as f32 + 0.5 - fx;
                    let d = rrect_sdf(x, y, ow, oh, &part.radii);
                    if d >= 0.0 {
                        continue;
                    }
                    let t = (-d / blur).clamp(0.0, 1.0);
                    let k = ((-(1.0 - t) * (1.0 - t) * 4.0).exp() - 0.018).max(0.0);
                    let alpha = a * k;
                    let i = ((py * w + px) * 4) as usize;
                    data[i] = (r * alpha * 255.0 + 0.5) as u8;
                    data[i + 1] = (g * alpha * 255.0 + 0.5) as u8;
                    data[i + 2] = (b * alpha * 255.0 + 0.5) as u8;
                    data[i + 3] = (alpha * 255.0 + 0.5) as u8;
                }
            }
            data
        };
        let light = Light::for_window(1876.0, 1036.0, 1.0);
        let mut checked = 0;
        for (x, y, w, h, radius, elevation) in [
            (1560.0, 24.0, 292.0, 292.0, 14.0, 30.0),
            (1536.0, 0.0, 340.0, 948.0, 0.0, 24.0),
            (300.0, 400.0, 220.0, 48.0, 24.0, 18.0),
            (40.5, 60.25, 3.0, 3.0, 1.5, 10.0),
            (700.3, 500.7, 180.0, 260.0, 90.0, 32.0),
            (10.0, 10.0, 60.0, 30.0, 400.0, 14.0),
        ] {
            let shape = Radii2 { rect: Rect::new(x, y, w, h), radii: Radii([radius, radius * 0.5, radius, 0.0]) };
            for color in [Color::BLACK, Color(0xFF_E0_40_80), Color(0x80_20_90_FF)] {
                for (part, c) in shadow_layers(&Transform::identity(), &shape, elevation, color, color, light) {
                    let ShadowPlace { w, h, fx, fy, .. } = shadow_place(&part, c);
                    let fast = build_shadow(w, h, fx, fy, &part, c).unwrap();
                    assert!(fast.data() == slow(w, h, fx, fy, &part, c).as_slice(), "{w}x{h} at ({x}, {y}) r {radius}: not the same");
                    checked += 1;
                }
            }
        }
        assert_eq!(checked, 36);
    }

    #[test]
    fn blit_matches_exact_blending() {
        // Every source alpha and colour over bright and dark, at full and part alpha: within a
        // step of the exact result, never wrapping.
        let mut src = Pixmap::new(256, 1).unwrap();
        for (i, p) in src.data_mut().as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let a = i as u8;
            p.copy_from_slice(&[a, a / 2, a, a]);
        }
        for under in [0u8, 255] {
            for alpha in [1.0f32, 0.7, 0.3] {
                let mut dst = Pixmap::new(256, 1).unwrap();
                dst.data_mut().fill(under);
                blit(&mut dst, (0, 0), &src, (0, 0), IRect::new(0, 0, 256, 1), alpha, false);
                let a = (alpha * 256.0).round() / 256.0;
                for (i, (s, d)) in src.data().as_chunks::<4>().0.iter().zip(dst.data().as_chunks::<4>().0).enumerate() {
                    let sa = s[3] as f32 / 255.0 * a;
                    for c in 0..4 {
                        let exact = s[c] as f32 * a + under as f32 * (1.0 - sa);
                        assert!((d[c] as f32 - exact).abs() <= 1.6, "alpha {alpha} over {under} at {i}: {} vs {exact}", d[c]);
                    }
                }
            }
        }
    }

    #[test]
    fn scaled_blit_keeps_flat_colour_and_edges() {
        let mut src = Pixmap::new(100, 60).unwrap();
        src.fill(tiny_skia::Color::from_rgba8(200, 40, 90, 255));
        let mut dst = Pixmap::new(140, 100).unwrap();
        let t = Transform::from_row(0.97, 0.0, 0.0, 0.97, 10.0, 8.0);
        blit_scaled(&mut dst, (0, 0), &src, &t, IRect::new(0, 0, 140, 100), 1.0, true);
        let px = |x: usize, y: usize| &dst.data()[(y * 140 + x) * 4..(y * 140 + x) * 4 + 4];
        assert_eq!(px(50, 30), &[200, 40, 90, 255]);
        assert_eq!(px(5, 5), &[0, 0, 0, 0], "nothing outside where it lands");
        assert_eq!(px(10, 8)[3], 255, "the first pixel is drawn");
        // It lands on 10..107 × 8..66.
        assert_eq!(px(107, 40), &[0, 0, 0, 0]);
        assert_eq!(px(50, 66), &[0, 0, 0, 0]);
        assert_eq!(px(106, 65)[3], 255);
    }

    #[test]
    fn round_corners_cut_only_the_corners() {
        let mut p = Pixmap::new(40, 40).unwrap();
        p.fill(tiny_skia::Color::WHITE);
        assert!(round_corners(&mut p, &Rect::new(0.0, 0.0, 40.0, 40.0), &Radii::all(10.0), &Transform::identity()));
        let alpha = |x: usize, y: usize| p.data()[(y * 40 + x) * 4 + 3];
        assert_eq!(alpha(0, 0), 0);
        assert_eq!(alpha(39, 39), 0);
        assert_eq!(alpha(20, 0), 255);
        assert_eq!(alpha(20, 20), 255);
        assert_eq!(alpha(3, 3), 255);
        assert!(alpha(2, 3) > 0 && alpha(2, 3) < 255, "the arc is smooth");
        // Scaled or off whole pixels: left to the mask.
        assert!(!round_corners(&mut p, &Rect::new(0.5, 0.0, 39.0, 40.0), &Radii::all(10.0), &Transform::identity()));
    }

    #[test]
    fn subtract_leaves_the_rest() {
        let left = subtract(IRect::new(0, 0, 100, 100), IRect::new(25, 25, 50, 50));
        assert_eq!(left.iter().map(|r| r.area()).sum::<i64>() as i32, 100 * 100 - 50 * 50);
        assert!(left.iter().all(|r| !r.intersects(&IRect::new(25, 25, 50, 50))));
        assert_eq!(subtract(IRect::new(0, 0, 10, 10), IRect::new(0, 0, 10, 10)).len(), 0);
    }

    #[test]
    #[ignore]
    fn bench_blits() {
        let (w, h) = (1332u32, 992u32);
        let mut src = Pixmap::new(w, h).unwrap();
        src.fill(tiny_skia::Color::from_rgba8(40, 20, 30, 255));
        let mut dst = Pixmap::new(w, h).unwrap();
        let t = Transform::from_row(0.98, 0.0, 0.0, 0.98, 13.0, 9.0);
        for name in ["scaled", "copy", "alpha"] {
            let start = std::time::Instant::now();
            for _ in 0..20 {
                match name {
                    "scaled" => blit_scaled(&mut dst, (0, 0), &src, &t, IRect::new(0, 0, w as i32, h as i32), 0.9, true),
                    "copy" => blit(&mut dst, (0, 0), &src, (3, 2), IRect::new(0, 0, w as i32, h as i32), 1.0, true),
                    _ => blit(&mut dst, (0, 0), &src, (3, 2), IRect::new(0, 0, w as i32, h as i32), 0.5, true),
                }
            }
            eprintln!("{name}: {:.2} ms", start.elapsed().as_secs_f64() * 1000.0 / 20.0);
        }
    }

    #[test]
    fn merges_touching_rects() {
        let m = merge(vec![IRect::new(0, 0, 10, 10), IRect::new(12, 0, 10, 10), IRect::new(500, 500, 4, 4)]);
        assert_eq!(m.len(), 2);
    }

    #[test]
    fn sdf_signs() {
        let radii = Radii::all(4.0);
        assert!(rrect_sdf(5.0, 5.0, 10.0, 10.0, &radii) < 0.0);
        assert!(rrect_sdf(-1.0, 5.0, 10.0, 10.0, &radii) > 0.0);
        // In the rounded corner's cut-off.
        assert!(rrect_sdf(0.3, 0.3, 10.0, 10.0, &radii) > 0.0);
    }
}
