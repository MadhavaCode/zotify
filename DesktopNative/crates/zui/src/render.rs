//! Turns a frame's display list into pixels, repainting only what changed.
//!
//! Every drawing op has a key (the node that drew it and its order there). Each frame, an op
//! whose window bounds or content differ from last frame's op with the same key (or that is
//! new or gone) marks its old and new bounds as damaged. Only damaged areas are painted again:
//! each into a scratch buffer (all ops replayed, culled to the area), then copied into the
//! window image.

use std::collections::HashMap;
use std::rc::Rc;

use tiny_skia::{FillRule, Mask, Pixmap, PixmapPaint, Transform};

use crate::color::Color;
use crate::geom::{IRect, Rect};
use crate::paint::{Blend, DisplayList, Fill, Hasher, Op, Radii, Radii2, is_translate, map_rect, rrect_path};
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

const AMBIENT_ALPHA: f32 = 0.039;
const SPOT_ALPHA: f32 = 0.19;

pub struct Renderer {
    frame: Option<Pixmap>,
    prev: HashMap<u64, Entry>,
    shadows: HashMap<ShadowKey, Rc<Pixmap>>,
    pub background: Color,
    /// Damage of the last frame, for the presenter.
    pub damage: Vec<IRect>,
}

impl Default for Renderer {
    fn default() -> Self {
        Self::new(Color::BLACK)
    }
}

impl Renderer {
    pub fn new(background: Color) -> Renderer {
        Renderer { frame: None, prev: HashMap::new(), shadows: HashMap::new(), background, damage: Vec::new() }
    }

    /// The window image (premultiplied RGBA).
    pub fn frame(&self) -> Option<&Pixmap> {
        self.frame.as_ref()
    }

    /// Forgets everything (the window closed): memory back, next frame paints in full.
    pub fn release(&mut self) {
        self.frame = None;
        self.prev = HashMap::new();
        self.shadows = HashMap::new();
        self.damage = Vec::new();
    }

    /// Paints [list] into the window image (w×h px). Returns the damaged rects.
    pub fn render(&mut self, list: &DisplayList, w: u32, h: u32, light: Light, force_full: bool) -> &[IRect] {
        let window = IRect::new(0, 0, w as i32, h as i32);
        let resized = self.frame.as_ref().is_none_or(|f| f.width() != w || f.height() != h);
        if resized {
            self.frame = Pixmap::new(w.max(1), h.max(1));
        }
        let (placed, layers, entries) = flatten(list, window, light);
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
        let damage = merge(damage.into_iter().map(|r| r.intersect(&window)).filter(|r| !r.is_empty()).collect());
        for rect in &damage {
            let Some(mut scratch) = Pixmap::new(rect.w as u32, rect.h as u32) else {
                continue;
            };
            scratch.fill(self.background.to_skia());
            let mut painter = Painter {
                targets: vec![Target { pixmap: scratch, origin: (rect.x, rect.y), id: 0 }],
                next_target_id: 1,
                masks: Vec::new(),
                shadows: &mut self.shadows,
                light,
            };
            painter.replay(list, &placed, &layers, *rect);
            let scratch = painter.targets.swap_remove(0).pixmap;
            if let Some(frame) = self.frame.as_mut() {
                copy_into(frame, &scratch, rect.x, rect.y);
            }
        }
        if self.shadows.len() > 48 {
            self.shadows.clear();
        }
        self.damage = damage;
        &self.damage
    }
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

/// First pass: every op's window bounds (clipped) and content hash; layers' extents.
fn flatten(list: &DisplayList, window: IRect, light: Light) -> (Vec<Placed>, HashMap<usize, LayerInfo>, HashMap<u64, Entry>) {
    struct Frame {
        transform: Transform,
        clip: IRect,
        chain: u64,
        visible: bool,
    }
    let mut placed = vec![Placed::default(); list.ops.len()];
    let mut layers: HashMap<usize, LayerInfo> = HashMap::new();
    let mut entries: HashMap<u64, Entry> = HashMap::with_capacity(list.ops.len());
    let mut stack = vec![Frame { transform: Transform::identity(), clip: window, chain: 0, visible: true }];
    // Layer stack for accumulating bounds/op counts.
    let mut open: Vec<usize> = Vec::new();
    for (i, (key, op)) in list.ops.iter().enumerate() {
        let top = stack.last().map(|f| (f.transform, f.clip, f.chain, f.visible)).unwrap_or((Transform::identity(), window, 0, true));
        let (transform, clip, chain, visible) = top;
        match op {
            Op::Push(layer) => {
                let t = transform.pre_concat(layer.transform);
                let mut c = clip;
                if let Some((r, _)) = &layer.clip {
                    c = c.intersect(&snap_rect(&map_rect(&t, r)));
                }
                let mut h = Hasher(chain);
                op.content_hash(&mut h);
                stack.push(Frame { transform: t, clip: c, chain: h.0, visible: visible && layer.alpha > 0.0 });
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
                if !visible {
                    continue;
                }
                let local = match op {
                    Op::Shadow { rect, elevation, .. } => shadow_bounds(&transform, rect, *elevation, light),
                    _ => op.bounds().map(|b| map_rect(&transform, &b)),
                };
                let Some(win) = local else { continue };
                let unclipped = win.round_out();
                let bounds = unclipped.intersect(&clip);
                if bounds.is_empty() {
                    continue;
                }
                placed[i] = Placed { bounds, spills: !clip.contains_rect(&unclipped) };
                if let Some(index) = open.last()
                    && let Some(info) = layers.get_mut(index)
                {
                    info.bounds = info.bounds.union(&bounds);
                    info.ops += 1;
                }
                let mut h = Hasher(chain);
                op.content_hash(&mut h);
                h.transform(&transform);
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
    (placed, layers, entries)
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
    shadows: &'a mut HashMap<ShadowKey, Rc<Pixmap>>,
    light: Light,
}

impl Painter<'_> {
    fn replay(&mut self, list: &DisplayList, placed: &[Placed], layers: &HashMap<usize, LayerInfo>, area: IRect) {
        let mut stack = vec![State { transform: Transform::identity(), clip: area, alpha: 1.0, target: 0, offscreen: None }];
        let mut i = 0;
        while i < list.ops.len() {
            let op = &list.ops[i].1;
            let Some(state) = stack.last() else { break };
            match op {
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

    fn composite(&mut self, index: usize, pop: OffscreenPop) {
        if index == 0 || index >= self.targets.len() {
            return;
        }
        let mut target = self.targets.remove(index);
        if let Some((rect, radii, t)) = pop.rounded {
            let to_target = t.post_translate(-target.origin.0 as f32, -target.origin.1 as f32);
            if let (Some(path), Some(mut mask)) = (rrect_path(rect, radii), Mask::new(target.pixmap.width(), target.pixmap.height())) {
                mask.fill_path(&path, FillRule::Winding, true, to_target);
                target.pixmap.apply_mask(&mask);
            }
        }
        let parent_index = index - 1;
        let Some(parent) = self.targets.get_mut(parent_index) else {
            return;
        };
        let paint = PixmapPaint { opacity: pop.alpha.clamp(0.0, 1.0), ..Default::default() };
        parent.pixmap.draw_pixmap(
            target.origin.0 - parent.origin.0,
            target.origin.1 - parent.origin.1,
            target.pixmap.as_ref(),
            &paint,
            Transform::identity(),
            None,
        );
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
                    let paint = PixmapPaint { opacity: alpha, ..Default::default() };
                    pixmap.draw_pixmap(tx.round() as i32, ty.round() as i32, image.pixmap.as_ref(), &paint, Transform::identity(), mask);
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
        let parts = shadow_parts(&state.transform, shape, elevation, self.light);
        let colors = [ambient.mul_alpha(AMBIENT_ALPHA), spot.mul_alpha(SPOT_ALPHA)];
        let mask_index = if use_mask { self.mask_for(state.target, clip_local) } else { None };
        for (part, color) in parts.iter().zip(colors) {
            let Some(part) = part else { continue };
            if color.is_transparent() {
                continue;
            }
            let Some((pixmap, x, y)) = shadow_pixmap(self.shadows, part, color) else {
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

/// The shadow part as a pixmap and where its top-left goes (window px).
fn shadow_pixmap(cache: &mut HashMap<ShadowKey, Rc<Pixmap>>, part: &ShadowPart, color: Color) -> Option<(Rc<Pixmap>, i32, i32)> {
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
    if let Some(p) = cache.get(&key) {
        return Some((p.clone(), x0 as i32, y0 as i32));
    }
    let pixmap = Rc::new(build_shadow(w, h, fx, fy, part, color)?);
    cache.insert(key, pixmap.clone());
    Some((pixmap, x0 as i32, y0 as i32))
}

fn build_shadow(w: u32, h: u32, fx: f32, fy: f32, part: &ShadowPart, color: Color) -> Option<Pixmap> {
    let mut pixmap = Pixmap::new(w, h)?;
    let (ow, oh) = (part.outer.w, part.outer.h);
    let blur = part.blur;
    let (r, g, b, a) = (color.red(), color.green(), color.blue(), color.alpha());
    let data = pixmap.data_mut();
    // Rows and columns well inside the corners have a constant profile along one axis; the
    // signed distance is cheap enough to evaluate everywhere at these sizes.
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
        let image = fills_image(w as f32, h as f32, &fills).unwrap();
        assert!(Rc::ptr_eq(&image, &fills_image(w as f32, h as f32, &fills).unwrap()), "the same fills give the same image");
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
