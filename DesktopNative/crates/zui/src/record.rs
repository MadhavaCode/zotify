//! Walks the laid-out tree in paint order and records the display list, plus what input needs
//! (pointer handlers with their window transforms, cursors, key handlers, focus targets) and
//! the placement callbacks to run after the frame.

use std::rc::Rc;

use tiny_skia::{Path, PathBuilder, Transform};

use crate::color::Color;
use crate::geom::{IRect, Point, Rect};
use crate::input::{Cursor, Hit, KeyTarget};
use crate::lazy::LazyNode;
use crate::modifier::{LayerValues, Mod, PlacedFn, SizeFn};
use crate::paint::{Blend, Brush, DisplayList, Fill, Hasher, Image, Layer, Op, Radii, Radii2, rrect_path};
use crate::text::Paragraph;
use crate::tree::{ContentScale, Kind, NodeId, Painter, TextAlign, Tree};

/// Drawing inside a modifier's area (drawBehind / drawWithContent / Canvas).
pub struct DrawScope<'a> {
    pub size: (f32, f32),
    pub density: f32,
    origin: (f32, f32),
    out: &'a mut Recorder,
    key: u64,
}

impl DrawScope<'_> {
    pub fn dp(&self, v: f32) -> f32 {
        v * self.density
    }

    fn push(&mut self, op: Op) {
        let key = self.out.next_key(self.key);
        self.out.list.push(key, op);
    }

    fn at(&self, r: Rect) -> Rect {
        r.translate(self.origin.0, self.origin.1)
    }

    pub fn rect(&mut self, color: Color, rect: Rect) {
        if color.is_transparent() {
            return;
        }
        let rect = self.at(rect);
        self.push(Op::Fill { rect, radii: Radii::ZERO, fill: Fill::Solid(color), blend: Blend::SrcOver });
    }

    pub fn rect_alpha(&mut self, color: Color, rect: Rect, alpha: f32) {
        self.rect(color.mul_alpha(alpha), rect);
    }

    /// The whole area.
    pub fn fill(&mut self, color: Color) {
        let (w, h) = self.size;
        self.rect(color, Rect::new(0.0, 0.0, w, h));
    }

    /// A brush rect; the brush is placed over the whole draw area (as Compose does).
    pub fn rect_brush(&mut self, brush: &Brush, rect: Rect, blend: Blend) {
        let fill = brush.resolve(self.size.0, self.size.1).translate(self.origin.0, self.origin.1);
        if fill.is_invisible() && blend == Blend::SrcOver {
            return;
        }
        let rect = self.at(rect);
        self.push(Op::Fill { rect, radii: Radii::ZERO, fill, blend });
    }

    pub fn round_rect(&mut self, color: Color, rect: Rect, radius: f32) {
        if color.is_transparent() {
            return;
        }
        let rect = self.at(rect);
        self.push(Op::Fill { rect, radii: Radii::all(radius), fill: Fill::Solid(color), blend: Blend::SrcOver });
    }

    pub fn circle(&mut self, color: Color, center: Point, radius: f32) {
        if color.is_transparent() || radius <= 0.0 {
            return;
        }
        let rect = self.at(Rect::new(center.x - radius, center.y - radius, radius * 2.0, radius * 2.0));
        self.push(Op::Fill { rect, radii: Radii::all(radius), fill: Fill::Solid(color), blend: Blend::SrcOver });
    }

    pub fn circle_brush(&mut self, brush: &Brush, center: Point, radius: f32) {
        if radius <= 0.0 {
            return;
        }
        let fill = brush.resolve(self.size.0, self.size.1).translate(self.origin.0, self.origin.1);
        let rect = self.at(Rect::new(center.x - radius, center.y - radius, radius * 2.0, radius * 2.0));
        self.push(Op::Fill { rect, radii: Radii::all(radius), fill, blend: Blend::SrcOver });
    }

    /// drawLine (butt caps).
    pub fn line(&mut self, color: Color, from: Point, to: Point, width: f32) {
        if from.x == to.x || from.y == to.y {
            // Axis-aligned: a rectangle, exactly as a butt-capped stroke covers.
            let (half_w, half_h) = if from.x == to.x { (width / 2.0, 0.0) } else { (0.0, width / 2.0) };
            let r = Rect::from_ltrb(from.x.min(to.x) - half_w, from.y.min(to.y) - half_h, from.x.max(to.x) + half_w, from.y.max(to.y) + half_h);
            self.rect(color, r);
            return;
        }
        let mut b = PathBuilder::new();
        b.move_to(from.x + self.origin.0, from.y + self.origin.1);
        b.line_to(to.x + self.origin.0, to.y + self.origin.1);
        if let Some(path) = b.finish() {
            let bounds = Rect::from_ltrb(from.x.min(to.x), from.y.min(to.y), from.x.max(to.x), from.y.max(to.y));
            self.push(Op::Path { path: Rc::new(path), fill: Fill::Solid(color), stroke: Some(width), bounds: self.at(bounds) });
        }
    }

    /// An arc (degrees, 0 = 3 o'clock, clockwise) stroked with round caps.
    pub fn arc(&mut self, color: Color, oval: Rect, start_deg: f32, sweep_deg: f32, width: f32) {
        if sweep_deg.abs() < 0.01 {
            return;
        }
        let oval = self.at(oval);
        let c = oval.center();
        let (rx, ry) = (oval.w / 2.0, oval.h / 2.0);
        let segments = ((sweep_deg.abs() / 15.0).ceil() as usize).max(2);
        let mut b = PathBuilder::new();
        for i in 0..=segments {
            let a = (start_deg + sweep_deg * i as f32 / segments as f32).to_radians();
            let p = (c.x + rx * a.cos(), c.y + ry * a.sin());
            if i == 0 {
                b.move_to(p.0, p.1);
            } else {
                b.line_to(p.0, p.1);
            }
        }
        if let Some(path) = b.finish() {
            self.push(Op::Path { path: Rc::new(path), fill: Fill::Solid(color), stroke: Some(width), bounds: oval });
        }
    }

    pub fn path(&mut self, path: Rc<Path>, color: Color) {
        let b = path.bounds();
        let bounds = Rect::new(b.x() + self.origin.0, b.y() + self.origin.1, b.width(), b.height());
        let path = if self.origin != (0.0, 0.0) {
            match (*path).clone().transform(Transform::from_translate(self.origin.0, self.origin.1)) {
                Some(p) => Rc::new(p),
                None => return,
            }
        } else {
            path
        };
        self.push(Op::Path { path, fill: Fill::Solid(color), stroke: None, bounds });
    }

    pub fn text(&mut self, paragraph: Rc<Paragraph>, at: Point, color: Color) {
        let at = Point::new(at.x + self.origin.0, at.y + self.origin.1);
        let width = paragraph.width;
        self.push(Op::Text { paragraph, at, color, align: 0.0, width });
    }

    pub fn image(&mut self, image: Rc<Image>, rect: Rect, radius: f32, alpha: f32) {
        let rect = self.at(rect);
        self.push(Op::Image { image, rect, radii: Radii::all(radius), alpha });
    }

    /// Draws [f] inside a layer (alpha, transform about the area's origin).
    pub fn layer(&mut self, layer: Layer, f: impl FnOnce(&mut DrawScope)) {
        let t = Transform::from_translate(self.origin.0, self.origin.1).pre_concat(layer.transform);
        let key = self.out.next_key(self.key);
        self.out.list.push(key, Op::Push(Box::new(Layer { transform: t, ..layer })));
        let saved = self.origin;
        self.origin = (0.0, 0.0);
        f(self);
        self.origin = saved;
        let key = self.out.next_key(self.key);
        self.out.list.push(key, Op::Pop);
    }
}

/// A focus target found in the tree.
#[derive(Clone)]
pub struct FocusTarget {
    pub id: u64,
    pub node_key: u64,
    pub on_focus: Option<Rc<dyn Fn(bool)>>,
    pub rect: Rect,
    pub depth_path: Rc<[u64]>,
}

/// Everything one frame records.
#[derive(Default)]
pub struct Recorder {
    pub list: DisplayList,
    pub hits: Vec<Hit>,
    pub cursors: Vec<(Rect, IRect, Cursor, Rc<[u64]>)>,
    pub keys: Vec<KeyTarget>,
    pub focusables: Vec<FocusTarget>,
    pub placed: Vec<(PlacedFn, Rect)>,
    pub sized: Vec<(SizeFn, u64, (i32, i32))>,
    pub tags: Vec<(Rc<str>, Rect)>,
    pub texts: Vec<(Rc<str>, Rect)>,
    seq: std::collections::HashMap<u64, u32>,
}

/// The recorder's position: the window transform of the current layer frame, an offset
/// within it, and the window-space clip (for hit testing).
#[derive(Clone)]
struct Frame {
    layer_to_window: Transform,
    offset: (f32, f32),
    clip: Rect,
    path: Rc<[u64]>,
    /// How far transitions have slid this frame's content from where it rests (since the
    /// nearest cached layer).
    slide: (f32, f32),
}

impl Frame {
    fn to_window(&self) -> Transform {
        self.layer_to_window.pre_translate(self.offset.0, self.offset.1)
    }
}

impl Recorder {
    pub fn clear(&mut self) {
        self.list.clear();
        self.hits.clear();
        self.cursors.clear();
        self.keys.clear();
        self.focusables.clear();
        self.placed.clear();
        self.sized.clear();
        self.tags.clear();
        self.texts.clear();
        self.seq.clear();
    }

    fn next_key(&mut self, node_key: u64) -> u64 {
        let n = self.seq.entry(node_key).or_insert(0);
        *n += 1;
        let mut h = Hasher(node_key);
        h.u(*n as u64);
        h.0
    }

    /// Records the tree from [root] in a window of [w]×[h] px.
    pub fn record(&mut self, tree: &Tree, root: NodeId, w: f32, h: f32) {
        self.clear();
        if tree.nodes.is_empty() {
            return;
        }
        let frame = Frame {
            layer_to_window: Transform::identity(),
            offset: (0.0, 0.0),
            clip: Rect::new(0.0, 0.0, w, h),
            path: Rc::from(Vec::<u64>::new()),
            slide: (0.0, 0.0),
        };
        self.node(tree, root, &frame);
    }

    fn node(&mut self, tree: &Tree, id: NodeId, parent: &Frame) {
        let node = &tree.nodes[id];
        let mut path: Vec<u64> = parent.path.to_vec();
        path.push(node.key);
        let frame = Frame {
            layer_to_window: parent.layer_to_window,
            offset: (parent.offset.0 + node.pos.0 as f32, parent.offset.1 + node.pos.1 as f32),
            clip: parent.clip,
            path: Rc::from(path),
            slide: (parent.slide.0 + node.slide.0 as f32, parent.slide.1 + node.slide.1 as f32),
        };
        self.mods(tree, id, 0, &frame);
    }

    fn mods(&mut self, tree: &Tree, id: NodeId, i: usize, frame: &Frame) {
        let node = &tree.nodes[id];
        let Some(m) = node.modifier.mods.get(i) else {
            self.content(tree, id, frame);
            return;
        };
        let rect = node.rects.get(i).copied().unwrap_or(node.content).to_rect();
        let local = rect.translate(frame.offset.0, frame.offset.1);
        let scale = tree.scale;
        match m {
            Mod::Shadow { elevation, shape, ambient, spot } => {
                let radii = shape.radii(rect.w, rect.h, scale);
                let key = self.next_key(node.key);
                self.list.push(key, Op::Shadow { rect: Radii2 { rect: local, radii }, elevation: elevation * scale, ambient: *ambient, spot: *spot });
                self.mods(tree, id, i + 1, frame);
            }
            Mod::Background { brush, shape, alpha } => {
                let radii = shape.radii(rect.w, rect.h, scale);
                let fill = brush.resolve(rect.w, rect.h).translate(local.x, local.y);
                let fill = if *alpha < 1.0 {
                    match fill {
                        Fill::Solid(c) => Fill::Solid(c.mul_alpha(*alpha)),
                        other => other,
                    }
                } else {
                    fill
                };
                if !fill.is_invisible() {
                    let key = self.next_key(node.key);
                    self.list.push(key, Op::Fill { rect: local, radii, fill, blend: Blend::SrcOver });
                }
                self.mods(tree, id, i + 1, frame);
            }
            Mod::Border { width, brush, shape } => {
                let wpx = width * scale;
                let radii = shape.radii(rect.w, rect.h, scale);
                let half = wpx / 2.0;
                let inner = local.inset(half);
                let radii = Radii(radii.0.map(|r| (r - half).max(0.0)));
                let fill = brush.resolve(rect.w, rect.h).translate(local.x, local.y);
                if !fill.is_invisible() && wpx > 0.0 {
                    let key = self.next_key(node.key);
                    self.list.push(key, Op::Stroke { rect: inner, radii, width: wpx, fill });
                }
                self.mods(tree, id, i + 1, frame);
            }
            Mod::Layer(f) => {
                let mut v = LayerValues::default();
                f(&mut v, (rect.w, rect.h));
                if v.alpha <= 0.0 && !v.offscreen {
                    // Invisible: nothing inside is drawn or hit.
                    return;
                }
                let pivot = (local.x + v.origin.0 * rect.w, local.y + v.origin.1 * rect.h);
                let local_t = Transform::from_translate(pivot.0 + v.translation_x, pivot.1 + v.translation_y)
                    .pre_scale(v.scale_x, v.scale_y)
                    .pre_translate(-pivot.0, -pivot.1);
                let radii = v.shape.radii(rect.w, rect.h, scale);
                if v.shadow_elevation > 0.0 {
                    // The layer's shadow: under its content, with its transform, never clipped.
                    let key = self.next_key(node.key);
                    let t = Transform::from_translate(0.0, 0.0).pre_concat(local_t);
                    self.list.push(key, Op::Push(Box::new(Layer { transform: t, alpha: v.alpha.min(1.0), ..Layer::identity() })));
                    let key = self.next_key(node.key);
                    self.list.push(
                        key,
                        Op::Shadow { rect: Radii2 { rect: local, radii }, elevation: v.shadow_elevation * scale, ambient: Color::BLACK, spot: Color::BLACK },
                    );
                    let key = self.next_key(node.key);
                    self.list.push(key, Op::Pop);
                }
                if v.cache && rect.w >= 1.0 && rect.h >= 1.0 {
                    // Kept as an image: the content is recorded from the layer's own origin, so
                    // it stays the same however the layer moves; the transform places it.
                    let pivot = (v.origin.0 * rect.w, v.origin.1 * rect.h);
                    let t = Transform::from_translate(local.x, local.y)
                        .pre_translate(pivot.0 + v.translation_x, pivot.1 + v.translation_y)
                        .pre_scale(v.scale_x, v.scale_y)
                        .pre_translate(-pivot.0, -pivot.1);
                    let own = Rect::new(0.0, 0.0, rect.w, rect.h);
                    let clip = if v.clip { Some((own, radii)) } else { None };
                    let slid = (frame.slide.0.round() as i32, frame.slide.1.round() as i32);
                    let cache =
                        crate::paint::CacheSpec { w: rect.w.ceil() as u32, h: rect.h.ceil() as u32, opaque: v.opaque, pad: 0, slid, owner: v.cache_owner };
                    let key = self.next_key(node.key);
                    self.list.push(key, Op::Push(Box::new(Layer { transform: t, alpha: v.alpha.min(1.0), clip, offscreen: false, cache: Some(cache) })));
                    let window_t = frame.layer_to_window.pre_concat(t);
                    let mut clip_w = frame.clip;
                    if v.clip {
                        clip_w = clip_w.intersect(&crate::paint::map_rect(&window_t, &own));
                    }
                    let inner = Frame { layer_to_window: window_t, offset: (-rect.x, -rect.y), clip: clip_w, path: frame.path.clone(), slide: (0.0, 0.0) };
                    self.mods(tree, id, i + 1, &inner);
                    let key = self.next_key(node.key);
                    self.list.push(key, Op::Pop);
                    return;
                }
                let clip = if v.clip { Some((local, radii)) } else { None };
                let plain = v.alpha >= 1.0 && !v.offscreen && clip.is_none() && is_identity(&local_t);
                if plain {
                    self.mods(tree, id, i + 1, frame);
                    return;
                }
                let key = self.next_key(node.key);
                // The layer works in the current layer frame; inside, offsets restart at its
                // origin (the transform carries them).
                let t = Transform::from_translate(0.0, 0.0).pre_concat(local_t);
                self.list.push(key, Op::Push(Box::new(Layer { transform: t, alpha: v.alpha.min(1.0), clip, offscreen: v.offscreen, cache: None })));
                let window_t = frame.layer_to_window.pre_concat(t);
                let mut clip_w = frame.clip;
                if let Some((r, _)) = clip {
                    clip_w = clip_w.intersect(&crate::paint::map_rect(&window_t, &r));
                }
                let inner = Frame { layer_to_window: window_t, offset: frame.offset, clip: clip_w, path: frame.path.clone(), slide: frame.slide };
                self.mods(tree, id, i + 1, &inner);
                let key = self.next_key(node.key);
                self.list.push(key, Op::Pop);
            }
            Mod::DrawBehind(f) => {
                let mut scope = DrawScope { size: (rect.w, rect.h), density: scale, origin: (local.x, local.y), out: self, key: node.key };
                f(&mut scope);
                self.mods(tree, id, i + 1, frame);
            }
            Mod::DrawOver(f) => {
                self.mods(tree, id, i + 1, frame);
                let mut scope = DrawScope { size: (rect.w, rect.h), density: scale, origin: (local.x, local.y), out: self, key: node.key };
                f(&mut scope);
            }
            Mod::Pointer { handler, initial } => {
                let to_window = frame.to_window().pre_translate(rect.x, rect.y);
                let window_rect = crate::paint::map_rect(&to_window, &Rect::new(0.0, 0.0, rect.w, rect.h)).intersect(&frame.clip);
                if !window_rect.is_empty()
                    && let Some(inv) = to_window.invert()
                {
                    self.hits.push(Hit {
                        node_key: node.key,
                        mod_index: i,
                        handler: handler.clone(),
                        initial: *initial,
                        to_local: inv,
                        size: (rect.w, rect.h),
                        clip: frame.clip,
                        depth_path: frame.path.clone(),
                    });
                }
                self.mods(tree, id, i + 1, frame);
            }
            Mod::Cursor(cursor) => {
                let to_window = frame.to_window();
                let window_rect = crate::paint::map_rect(&to_window, &rect).intersect(&frame.clip);
                self.cursors.push((window_rect, window_rect.round_out(), *cursor, frame.path.clone()));
                self.mods(tree, id, i + 1, frame);
            }
            Mod::Key { handler, preview } => {
                self.keys.push(KeyTarget { node_key: node.key, handler: handler.clone(), preview: *preview, depth_path: frame.path.clone() });
                self.mods(tree, id, i + 1, frame);
            }
            Mod::Focusable { id: fid, on_focus } => {
                let window_rect = crate::paint::map_rect(&frame.to_window(), &rect);
                self.focusables.push(FocusTarget {
                    id: *fid,
                    node_key: node.key,
                    on_focus: on_focus.clone(),
                    rect: window_rect,
                    depth_path: frame.path.clone(),
                });
                self.mods(tree, id, i + 1, frame);
            }
            Mod::OnPlaced(f) => {
                let window_rect = crate::paint::map_rect(&frame.to_window(), &rect);
                self.placed.push((f.clone(), window_rect));
                self.mods(tree, id, i + 1, frame);
            }
            Mod::OnSize(f) => {
                self.sized.push((f.clone(), node.key ^ (i as u64).wrapping_mul(0x9E37_79B9), (rect.w as i32, rect.h as i32)));
                self.mods(tree, id, i + 1, frame);
            }
            Mod::Tag(t) => {
                let window_rect = crate::paint::map_rect(&frame.to_window(), &rect);
                self.tags.push((t.clone(), window_rect));
                self.mods(tree, id, i + 1, frame);
            }
            _ => self.mods(tree, id, i + 1, frame),
        }
    }

    fn content(&mut self, tree: &Tree, id: NodeId, frame: &Frame) {
        let node = &tree.nodes[id];
        let c = node.content.to_rect().translate(frame.offset.0, frame.offset.1);
        match &node.kind {
            Kind::Text(spec) => {
                if let Some(p) = &node.paragraph {
                    let align = match spec.align {
                        TextAlign::Start => 0.0,
                        TextAlign::Center => 0.5,
                        TextAlign::End => 1.0,
                    };
                    let key = self.next_key(node.key);
                    self.list.push(key, Op::Text { paragraph: p.clone(), at: Point::new(c.x, c.y), color: spec.color, align, width: c.w });
                    let window_rect = crate::paint::map_rect(&frame.layer_to_window, &c);
                    self.texts.push((spec.text.clone(), window_rect));
                }
            }
            Kind::Image(spec) => self.image(node.key, spec, c),
            Kind::Lazy(lazy) => self.lazy(tree, id, lazy, frame, c),
            _ => {
                let child_frame =
                    Frame { layer_to_window: frame.layer_to_window, offset: (c.x, c.y), clip: frame.clip, path: frame.path.clone(), slide: frame.slide };
                let mut children: Vec<NodeId> = node.children.clone();
                // zIndex: stable sort, higher drawn later.
                if children.iter().any(|ch| tree.nodes[*ch].modifier.z_of() != 0.0) {
                    children.sort_by(|a, b| tree.nodes[*a].modifier.z_of().partial_cmp(&tree.nodes[*b].modifier.z_of()).unwrap_or(std::cmp::Ordering::Equal));
                }
                for child in children {
                    self.node(tree, child, &child_frame);
                }
            }
        }
    }

    fn image(&mut self, key: u64, spec: &crate::tree::ImageSpec, c: Rect) {
        if c.is_empty() {
            return;
        }
        match &spec.painter {
            Painter::Bitmap(image) => {
                let (iw, ih) = (image.width() as f32, image.height() as f32);
                let (sx, sy) = match spec.scale {
                    ContentScale::FillBounds => (c.w / iw, c.h / ih),
                    ContentScale::Crop => {
                        let s = (c.w / iw).max(c.h / ih);
                        (s, s)
                    }
                    ContentScale::Fit => {
                        let s = (c.w / iw).min(c.h / ih);
                        (s, s)
                    }
                };
                let (dw, dh) = (iw * sx, ih * sy);
                let dest = Rect::new(c.x + (c.w - dw) / 2.0, c.y + (c.h - dh) / 2.0, dw, dh);
                let overflow = dest.w > c.w + 0.01 || dest.h > c.h + 0.01;
                if overflow {
                    let k = self.next_key(key);
                    self.list.push(k, Op::Push(Box::new(Layer { clip: Some((c, Radii::ZERO)), ..Layer::identity() })));
                }
                let k = self.next_key(key);
                self.list.push(k, Op::Image { image: image.clone(), rect: dest, radii: Radii::ZERO, alpha: spec.alpha });
                if overflow {
                    let k = self.next_key(key);
                    self.list.push(k, Op::Pop);
                }
            }
            Painter::Vector(vector, tint) => {
                let color = tint.mul_alpha(spec.alpha);
                if color.is_transparent() {
                    return;
                }
                let t = Transform::from_row(c.w / vector.viewport_w, 0.0, 0.0, c.h / vector.viewport_h, c.x, c.y);
                for path in &vector.paths {
                    let Some(placed) = (**path).clone().transform(t) else {
                        continue;
                    };
                    let b = placed.bounds();
                    let bounds = Rect::new(b.x(), b.y(), b.width(), b.height());
                    let k = self.next_key(key);
                    self.list.push(k, Op::Path { path: Rc::new(placed), fill: Fill::Solid(color), stroke: None, bounds });
                }
            }
        }
    }

    fn lazy(&mut self, tree: &Tree, id: NodeId, lazy: &Rc<LazyNode>, frame: &Frame, c: Rect) {
        let node = &tree.nodes[id];
        // Clip the main axis to the list; the cross axis gets room for shadows (Compose's
        // clipScrollableContainer).
        let extra = 30.0 * tree.scale;
        let clip = if lazy.vertical { Rect::new(c.x - extra, c.y, c.w + 2.0 * extra, c.h) } else { Rect::new(c.x, c.y - extra, c.w, c.h + 2.0 * extra) };
        let key = self.next_key(node.key);
        self.list.push(key, Op::Push(Box::new(Layer { clip: Some((clip, Radii::ZERO)), ..Layer::identity() })));
        let clip_w = frame.clip.intersect(&crate::paint::map_rect(&frame.layer_to_window, &clip));
        let placed = lazy.placed.borrow();
        let state = &lazy.state;
        let mut snapshots = Vec::new();
        // Items draw in order, except that an item root's zIndex lifts it over the others
        // (a LazyColumn's items are siblings: a held row draws over its neighbours).
        let mut items: Vec<(usize, NodeId)> = lazy.built.borrow().clone();
        let z = |child: &NodeId| tree.nodes[*child].children.first().map_or(0.0, |root| tree.nodes[*root].modifier.z_of());
        if items.iter().any(|(_, child)| z(child) != 0.0) {
            items.sort_by(|a, b| z(&a.1).partial_cmp(&z(&b.1)).unwrap_or(std::cmp::Ordering::Equal));
        }
        let mut drawn = std::collections::HashSet::new();
        // The window went quiet since: faded-in items are drawn straight again.
        if state.settled_at.get() != crate::lazy::settled_count() {
            state.settled_at.set(crate::lazy::settled_count());
            state.cached_items.borrow_mut().clear();
        }
        for (index, child) in items.iter() {
            let Some((alpha, shift)) = placed.get(child).copied() else {
                continue;
            };
            let ch = &tree.nodes[*child];
            let x = c.x + ch.pos.0 as f32 + shift.0;
            let y = c.y + ch.pos.1 as f32 + shift.1;
            let t = Transform::from_translate(x, y);
            let k = self.next_key(ch.key);
            // An item that fades (arriving, as rows do when a page's songs come in) is kept as
            // an image from then on while it's drawn: each frame copies it at its alpha, and
            // the fade's end changes nothing on screen.
            let item_key = lazy.keys.get(*index).copied().unwrap_or(*index as u64);
            if alpha < 1.0 && state.cached_items.borrow_mut().insert(item_key) {
                crate::lazy::item_image_made();
            }
            drawn.insert(item_key);
            let sticky = state.cached_items.borrow().contains(&item_key);
            let cache = (sticky && ch.size.0 > 0 && ch.size.1 > 0).then(|| crate::paint::CacheSpec {
                w: ch.size.0 as u32,
                h: ch.size.1 as u32,
                opaque: false,
                pad: (ITEM_IMAGE_PAD * tree.scale).ceil() as u32,
                slid: (frame.slide.0.round() as i32, frame.slide.1.round() as i32),
                owner: 0,
            });
            self.list.push(k, Op::Push(Box::new(Layer { transform: t, alpha, cache, ..Layer::identity() })));
            let start = self.list.ops.len();
            let inner = Frame {
                layer_to_window: frame.layer_to_window.pre_concat(t),
                offset: (-(ch.pos.0 as f32), -(ch.pos.1 as f32)),
                clip: clip_w,
                path: frame.path.clone(),
                slide: if cache.is_some() { (0.0, 0.0) } else { frame.slide },
            };
            self.node(tree, *child, &inner);
            let end = self.list.ops.len();
            let k = self.next_key(ch.key);
            self.list.push(k, Op::Pop);
            if let Some(anim) = lazy.item_animations.borrow().get(index)
                && anim.fade_out.is_some()
            {
                let ops: Vec<Op> = self.list.ops[start..end].iter().map(|(_, op)| op.clone()).collect();
                let main = if lazy.vertical { ch.pos.1 } else { ch.pos.0 };
                let cross = if lazy.vertical { ch.pos.0 } else { ch.pos.1 };
                let item_key = lazy.keys.get(*index).copied().unwrap_or(*index as u64);
                snapshots.push((item_key, (Rc::new(ops), main, cross, *anim)));
            }
        }
        drop(placed);
        state.cached_items.borrow_mut().retain(|k| drawn.contains(k));
        if !snapshots.is_empty() {
            let mut map = state.snapshots.borrow_mut();
            for (k, v) in snapshots {
                map.insert(k, v);
            }
        }
        // Items removed from the data, fading out.
        for d in state.disappearing.borrow().iter() {
            let (x, y) = if lazy.vertical { (d.cross as f32, d.offset as f32) } else { (d.offset as f32, d.cross as f32) };
            let t = Transform::from_translate(c.x + x, c.y + y);
            let mut h = Hasher(node.key);
            h.u(d.key);
            let base = h.0;
            let k = self.next_key(base);
            self.list.push(k, Op::Push(Box::new(Layer { transform: t, alpha: d.alpha.value(), ..Layer::identity() })));
            for op in d.ops.iter() {
                let k = self.next_key(base);
                self.list.push(k, op.clone());
            }
            let k = self.next_key(base);
            self.list.push(k, Op::Pop);
        }
        let key = self.next_key(node.key);
        self.list.push(key, Op::Pop);
    }
}

/// Room (dp) kept around a lazy item's image for shadows drawn past its edges.
const ITEM_IMAGE_PAD: f32 = 40.0;

fn is_identity(t: &Transform) -> bool {
    t.sx == 1.0 && t.sy == 1.0 && t.kx == 0.0 && t.ky == 0.0 && t.tx == 0.0 && t.ty == 0.0
}

/// A rounded-rect path in a draw scope's coordinates (for custom drawing).
pub fn rounded_path(rect: Rect, radius: f32) -> Option<Rc<Path>> {
    rrect_path(rect, Radii::all(radius)).map(Rc::new)
}
