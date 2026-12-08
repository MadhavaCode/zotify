//! The node tree a frame builds, and its layout (Compose's measure and place rules).

use std::rc::Rc;

use crate::color::Color;
use crate::geom::{Constraints, INF, IRect, round_px};
use crate::lazy::LazyNode;
use crate::modifier::{Align, Arrangement, Mod, Modifier, align1};
use crate::paint::Image;
pub use crate::text::Overflow;
use crate::text::{self, Paragraph, TextStyle};
use crate::vector::Vector;

pub type NodeId = usize;

/// TextAlign.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TextAlign {
    #[default]
    Start,
    Center,
    End,
}

#[derive(Clone, Debug)]
pub struct TextSpec {
    pub text: Rc<str>,
    pub style: TextStyle,
    pub color: Color,
    pub max_lines: usize,
    pub overflow: Overflow,
    pub soft_wrap: bool,
    pub align: TextAlign,
    /// TextAutoSize.StepBased(min sp, step sp): the largest size (from the style's) that fits.
    pub auto_size: Option<(f32, f32)>,
}

/// How an image fills its box (ContentScale).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ContentScale {
    #[default]
    Crop,
    Fit,
    FillBounds,
}

#[derive(Clone, Debug)]
pub enum Painter {
    Bitmap(Rc<Image>),
    /// A vector icon, tinted.
    Vector(Rc<Vector>, Color),
}

#[derive(Clone, Debug)]
pub struct ImageSpec {
    pub painter: Painter,
    pub scale: ContentScale,
    pub alpha: f32,
}

/// What a custom layout sees: measure children, then place them.
pub struct CustomLayout<'a> {
    tree: &'a mut Tree,
    children: Vec<NodeId>,
}

impl CustomLayout<'_> {
    pub fn count(&self) -> usize {
        self.children.len()
    }
    pub fn measure(&mut self, index: usize, c: Constraints) -> (i32, i32) {
        match self.children.get(index).copied() {
            Some(id) => self.tree.measure(id, c),
            None => (0, 0),
        }
    }
    pub fn place(&mut self, index: usize, x: i32, y: i32) {
        if let Some(id) = self.children.get(index).copied() {
            self.tree.nodes[id].pos = (x, y);
        }
    }
    /// Places a child [slide] px away from where it rests (a transition sliding it).
    pub fn place_slid(&mut self, index: usize, x: i32, y: i32, slide: (i32, i32)) {
        if let Some(id) = self.children.get(index).copied() {
            self.tree.nodes[id].pos = (x, y);
            self.tree.nodes[id].slide = slide;
        }
    }
    pub fn scale(&self) -> f32 {
        self.tree.scale
    }
}

pub type CustomFn = Rc<dyn Fn(&mut CustomLayout, Constraints) -> (i32, i32)>;

#[derive(Clone)]
pub enum Kind {
    Box { align: Align, propagate_min: bool },
    Row { arrangement: Arrangement, align: f32 },
    Column { arrangement: Arrangement, align: f32 },
    Text(TextSpec),
    Image(ImageSpec),
    Spacer,
    Custom(CustomFn),
    Lazy(Rc<LazyNode>),
}

impl std::fmt::Debug for Kind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Kind::Box { .. } => f.write_str("Box"),
            Kind::Row { .. } => f.write_str("Row"),
            Kind::Column { .. } => f.write_str("Column"),
            Kind::Text(t) => write!(f, "Text({:?})", t.text),
            Kind::Image(_) => f.write_str("Image"),
            Kind::Spacer => f.write_str("Spacer"),
            Kind::Custom(_) => f.write_str("Custom"),
            Kind::Lazy(_) => f.write_str("Lazy"),
        }
    }
}

pub struct Node {
    /// Stable identity across frames (call site + keys).
    pub key: u64,
    pub modifier: Modifier,
    pub kind: Kind,
    pub children: Vec<NodeId>,
    pub parent: Option<NodeId>,
    // Layout results.
    pub size: (i32, i32),
    /// Relative to the parent's content origin.
    pub pos: (i32, i32),
    /// How much of [pos] is a transition sliding it away from where it rests.
    pub slide: (i32, i32),
    /// For each modifier: the rect it works on (node-local).
    pub rects: Vec<IRect>,
    /// Where the content and children go (node-local).
    pub content: IRect,
    pub paragraph: Option<Rc<Paragraph>>,
    pub constraints: Constraints,
}

impl Node {
    pub fn new(key: u64, modifier: Modifier, kind: Kind, parent: Option<NodeId>) -> Node {
        Node {
            key,
            modifier,
            kind,
            children: Vec::new(),
            parent,
            size: (0, 0),
            pos: (0, 0),
            slide: (0, 0),
            rects: Vec::new(),
            content: IRect::ZERO,
            paragraph: None,
            constraints: Constraints::fixed(0, 0),
        }
    }
}

#[derive(Default)]
pub struct Tree {
    pub nodes: Vec<Node>,
    pub scale: f32,
    /// Set during layout when something built from layout results needs building again
    /// (a lazy list needs other items, BoxWithConstraints saw new constraints).
    pub rebuild: bool,
}

/// One modifier level while measuring: its real size, the shift that centers it when it
/// broke its constraints (Placeable's apparent-to-real offset), and where its inside goes.
#[derive(Clone, Copy, Default)]
struct Level {
    size: (i32, i32),
    shift: (i32, i32),
    inner: (i32, i32),
}

impl Tree {
    pub fn clear(&mut self) {
        self.nodes.clear();
        self.rebuild = false;
    }

    pub fn px(&self, dp: f32) -> i32 {
        round_px(dp * self.scale)
    }

    fn px_or(&self, dp: f32, unspecified: i32) -> i32 {
        if dp.is_nan() { unspecified } else { self.px(dp).max(0) }
    }

    /// Measures node [id] with [c]; returns its size (within [c]).
    pub fn measure(&mut self, id: NodeId, c: Constraints) -> (i32, i32) {
        let count = self.nodes[id].modifier.mods.len();
        let mut levels = vec![Level::default(); count + 1];
        let size = self.measure_level(id, 0, c, &mut levels);
        // Level i's real box starts at its placeable's origin plus its shift; the next level's
        // placeable sits at that plus the inner offset.
        let mut rects = Vec::with_capacity(count + 1);
        let (mut px, mut py) = (0, 0);
        for level in &levels {
            let x = px + level.shift.0;
            let y = py + level.shift.1;
            rects.push(IRect::new(x, y, level.size.0, level.size.1));
            px = x + level.inner.0;
            py = y + level.inner.1;
        }
        let node = &mut self.nodes[id];
        node.constraints = c;
        // A modifier works on the next layout level at or after it; a layout modifier on its
        // own level.
        let mods = &node.modifier.mods;
        let mut out = vec![IRect::ZERO; count];
        let mut next = rects[count];
        for i in (0..count).rev() {
            if mods[i].is_layout() {
                next = rects[i];
            }
            out[i] = next;
        }
        node.content = rects[count];
        node.rects = out;
        node.size = size;
        size
    }

    /// Measures level [i] (modifier i, or the content past the last) and returns its size as
    /// the level above sees it (within [c]).
    fn measure_level(&mut self, id: NodeId, i: usize, c: Constraints, levels: &mut [Level]) -> (i32, i32) {
        let m = match self.nodes[id].modifier.mods.get(i) {
            Some(m) => m.clone(),
            None => {
                let size = self.measure_content(id, c);
                return finish_level(levels, i, c, size, (0, 0));
            }
        };
        let (size, inner) = match m {
            Mod::Size(spec) => {
                let max_w = self.px_or(spec.max_w, INF);
                let max_h = self.px_or(spec.max_h, INF);
                let min_w = if spec.min_w.is_nan() { 0 } else { self.px(spec.min_w).min(max_w).max(0) };
                let min_h = if spec.min_h.is_nan() { 0 } else { self.px(spec.min_h).min(max_h).max(0) };
                let min_w = if min_w == INF { 0 } else { min_w };
                let min_h = if min_h == INF { 0 } else { min_h };
                let target = Constraints { min_w, max_w, min_h, max_h };
                let wrapped = if spec.enforce {
                    c.constrain_constraints(&target)
                } else {
                    let rmin_w = if !spec.min_w.is_nan() { target.min_w } else { c.min_w.min(target.max_w) };
                    let rmax_w = if !spec.max_w.is_nan() { target.max_w } else { c.max_w.max(target.min_w) };
                    let rmin_h = if !spec.min_h.is_nan() { target.min_h } else { c.min_h.min(target.max_h) };
                    let rmax_h = if !spec.max_h.is_nan() { target.max_h } else { c.max_h.max(target.min_h) };
                    Constraints { min_w: rmin_w, max_w: rmax_w, min_h: rmin_h, max_h: rmax_h }
                };
                let s = self.measure_level(id, i + 1, wrapped, levels);
                (s, (0, 0))
            }
            Mod::Fill { horizontal, vertical, fraction } => {
                let (min_w, max_w) = if c.has_bounded_width() && horizontal {
                    let w = ((c.max_w as f32 * fraction).round() as i32).clamp(c.min_w, c.max_w);
                    (w, w)
                } else {
                    (c.min_w, c.max_w)
                };
                let (min_h, max_h) = if c.has_bounded_height() && vertical {
                    let h = ((c.max_h as f32 * fraction).round() as i32).clamp(c.min_h, c.max_h);
                    (h, h)
                } else {
                    (c.min_h, c.max_h)
                };
                let s = self.measure_level(id, i + 1, Constraints { min_w, max_w, min_h, max_h }, levels);
                (s, (0, 0))
            }
            Mod::Wrap { horizontal, vertical, align, unbounded } => {
                let wrapped = Constraints {
                    min_w: if horizontal { 0 } else { c.min_w },
                    min_h: if vertical { 0 } else { c.min_h },
                    max_w: if horizontal && unbounded { INF } else { c.max_w },
                    max_h: if vertical && unbounded { INF } else { c.max_h },
                };
                let s = self.measure_level(id, i + 1, wrapped, levels);
                let w = s.0.clamp(c.min_w, c.max_w);
                let h = s.1.clamp(c.min_h, c.max_h);
                let (ox, oy) = align.offset(s.0, s.1, w, h);
                let ox = if horizontal { ox } else { 0 };
                let oy = if vertical { oy } else { 0 };
                ((w, h), (ox, oy))
            }
            Mod::Padding { l, t, r, b } => {
                let (pl, pt, pr, pb) = (self.px(l), self.px(t), self.px(r), self.px(b));
                let hz = pl + pr;
                let vt = pt + pb;
                let s = self.measure_level(id, i + 1, c.offset(-hz, -vt), levels);
                ((c.constrain_w(s.0 + hz), c.constrain_h(s.1 + vt)), (pl, pt))
            }
            Mod::Offset { x, y } => {
                let s = self.measure_level(id, i + 1, c, levels);
                (s, (self.px(x), self.px(y)))
            }
            Mod::OffsetPx(f) => {
                let s = self.measure_level(id, i + 1, c, levels);
                (s, f())
            }
            Mod::AspectRatio(ratio) => {
                let found = aspect_size(&c, ratio);
                let inner_c = match found {
                    Some((w, h)) => Constraints::fixed(w, h),
                    None => c,
                };
                let s = self.measure_level(id, i + 1, inner_c, levels);
                (s, (0, 0))
            }
            Mod::Layout(f) => {
                let inner_c = (f.inner)(c);
                let s = self.measure_level(id, i + 1, inner_c, levels);
                (f.place)(c, s)
            }
            _ => {
                let s = self.measure_level(id, i + 1, c, levels);
                (s, (0, 0))
            }
        };
        finish_level(levels, i, c, size, inner)
    }

    fn measure_content(&mut self, id: NodeId, c: Constraints) -> (i32, i32) {
        let kind = self.nodes[id].kind.clone();
        match kind {
            Kind::Box { align, propagate_min } => self.measure_box(id, c, align, propagate_min),
            Kind::Row { arrangement, align } => self.measure_row_column(id, c, arrangement, align, true),
            Kind::Column { arrangement, align } => self.measure_row_column(id, c, arrangement, align, false),
            Kind::Text(spec) => self.measure_text(id, c, &spec),
            Kind::Image(spec) => {
                let (iw, ih) = match &spec.painter {
                    Painter::Bitmap(img) => (img.width() as f32, img.height() as f32),
                    Painter::Vector(v, _) => (v.width_dp * self.scale, v.height_dp * self.scale),
                };
                painter_size(&c, iw, ih)
            }
            Kind::Spacer => {
                let w = if c.has_fixed_width() { c.max_w } else { 0 };
                let h = if c.has_fixed_height() { c.max_h } else { 0 };
                (w, h)
            }
            Kind::Custom(f) => {
                let children = self.nodes[id].children.clone();
                let mut ctx = CustomLayout { tree: self, children };
                f(&mut ctx, c)
            }
            Kind::Lazy(lazy) => crate::lazy::measure(self, id, &lazy, c),
        }
    }

    fn measure_box(&mut self, id: NodeId, c: Constraints, align: Align, propagate_min: bool) -> (i32, i32) {
        let children = self.nodes[id].children.clone();
        if children.is_empty() {
            return (c.min_w, c.min_h);
        }
        let child_c = if propagate_min { c } else { Constraints { min_w: 0, min_h: 0, ..c } };
        if children.len() == 1 {
            let child = children[0];
            let (w, h, s) = if self.nodes[child].modifier.matches_parent_size() {
                let s = self.measure(child, Constraints::fixed(c.min_w, c.min_h));
                (c.min_w, c.min_h, s)
            } else {
                let s = self.measure(child, child_c);
                (c.min_w.max(s.0), c.min_h.max(s.1), s)
            };
            let a = self.nodes[child].modifier.align_of().unwrap_or(align);
            self.nodes[child].pos = a.offset(s.0, s.1, w, h);
            return (w, h);
        }
        let mut w = c.min_w;
        let mut h = c.min_h;
        let mut match_parent = Vec::new();
        let mut sizes = Vec::with_capacity(children.len());
        for &child in &children {
            if self.nodes[child].modifier.matches_parent_size() {
                match_parent.push(child);
                sizes.push((child, (0, 0)));
                continue;
            }
            let s = self.measure(child, child_c);
            w = w.max(s.0);
            h = h.max(s.1);
            sizes.push((child, s));
        }
        for child in match_parent {
            let mc = Constraints { min_w: if w != INF { w } else { 0 }, max_w: w, min_h: if h != INF { h } else { 0 }, max_h: h };
            let s = self.measure(child, mc);
            if let Some(entry) = sizes.iter_mut().find(|(id, _)| *id == child) {
                entry.1 = s;
            }
        }
        for (child, s) in sizes {
            let a = self.nodes[child].modifier.align_of().unwrap_or(align);
            self.nodes[child].pos = a.offset(s.0, s.1, w, h);
        }
        (w, h)
    }

    /// RowColumnMeasurePolicy.measure.
    fn measure_row_column(&mut self, id: NodeId, c: Constraints, arrangement: Arrangement, cross_bias: f32, row: bool) -> (i32, i32) {
        let children = self.nodes[id].children.clone();
        let (main_min, main_max, cross_min, cross_max) = if row { (c.min_w, c.max_w, c.min_h, c.max_h) } else { (c.min_h, c.max_h, c.min_w, c.max_w) };
        let make = |main_lo: i32, main_hi: i32, cross_lo: i32, cross_hi: i32| {
            if row {
                Constraints { min_w: main_lo, max_w: main_hi, min_h: cross_lo, max_h: cross_hi }
            } else {
                Constraints { min_w: cross_lo, max_w: cross_hi, min_h: main_lo, max_h: main_hi }
            }
        };
        let main_of = |s: (i32, i32)| if row { s.0 } else { s.1 };
        let cross_of = |s: (i32, i32)| if row { s.1 } else { s.0 };
        let spacing = self.px(arrangement.spacing_dp());
        let n = children.len();
        let weights: Vec<Option<(f32, bool)>> = children.iter().map(|ch| self.nodes[*ch].modifier.weight_of().filter(|(w, _)| *w > 0.0)).collect();
        let mut sizes = vec![(0, 0); n];
        let mut total_weight = 0.0f32;
        let mut weighted_count: i64 = 0;
        let mut fixed_space: i64 = 0;
        let mut cross_space = 0;
        let mut space_after_last_no_weight: i64 = 0;
        for (index, &child) in children.iter().enumerate() {
            if let Some((weight, _)) = weights[index] {
                total_weight += weight;
                weighted_count += 1;
                continue;
            }
            let remaining: i64 = if main_max == INF { i64::MAX / 4 } else { main_max as i64 - fixed_space };
            let child_max = if main_max == INF { INF } else { remaining.max(0) as i32 };
            let s = self.measure(child, make(0, child_max, 0, cross_max));
            let main = main_of(s) as i64;
            space_after_last_no_weight = (spacing as i64).min((remaining - main).max(0));
            fixed_space += main + space_after_last_no_weight;
            cross_space = cross_space.max(cross_of(s));
            sizes[index] = s;
        }
        let mut weighted_space: i64 = 0;
        if weighted_count == 0 {
            fixed_space -= space_after_last_no_weight;
        } else {
            let target = if main_max != INF { main_max } else { main_min } as i64;
            let spacing_total = spacing as i64 * (weighted_count - 1);
            let remaining_to_target = (target - fixed_space - spacing_total).max(0);
            let unit = remaining_to_target as f32 / total_weight;
            let mut remainder = remaining_to_target;
            for w in weights.iter() {
                let weight = w.map(|(w, _)| w).unwrap_or(0.0);
                remainder -= (unit * weight).round() as i64;
            }
            for (index, &child) in children.iter().enumerate() {
                let Some((weight, fill)) = weights[index] else {
                    continue;
                };
                let unit_sign = remainder.signum();
                remainder -= unit_sign;
                let main = ((unit * weight).round() as i64 + unit_sign).max(0).min(INF as i64) as i32;
                let lo = if fill && main != INF { main } else { 0 };
                let s = self.measure(child, make(lo, main, 0, cross_max));
                weighted_space += main_of(s) as i64;
                cross_space = cross_space.max(cross_of(s));
                sizes[index] = s;
            }
            let upper = if main_max == INF { i64::MAX / 4 } else { main_max as i64 - fixed_space };
            weighted_space = (weighted_space + spacing_total).clamp(0, upper.max(0));
        }
        let main_size = ((fixed_space + weighted_space).max(0) as i32).max(main_min);
        let cross_size = cross_space.max(cross_min);
        let mains: Vec<i32> = sizes.iter().map(|s| main_of(*s)).collect();
        let positions = arrangement.arrange(main_size, &mains, spacing);
        for (index, &child) in children.iter().enumerate() {
            let s = sizes[index];
            let bias = match self.nodes[child].modifier.align_of() {
                Some(a) => {
                    if row {
                        a.v
                    } else {
                        a.h
                    }
                }
                None => cross_bias,
            };
            let cross_pos = align1(bias, cross_of(s), cross_size);
            self.nodes[child].pos = if row { (positions[index], cross_pos) } else { (cross_pos, positions[index]) };
        }
        let _ = cross_max;
        if row { (main_size, cross_size) } else { (cross_size, main_size) }
    }

    fn measure_text(&mut self, id: NodeId, c: Constraints, spec: &TextSpec) -> (i32, i32) {
        let scale = self.scale;
        let width_matters = spec.soft_wrap || spec.overflow == Overflow::Ellipsis;
        let layout_at = |style: &TextStyle| -> (Rc<Paragraph>, i32) {
            let intrinsic = text::layout(&spec.text, style, scale, None, usize::MAX, Overflow::Clip, false);
            let max_w = if width_matters && c.has_bounded_width() { c.max_w } else { INF };
            let final_w = if c.min_w == max_w { max_w } else { (intrinsic.width.ceil() as i32).clamp(c.min_w, max_w) };
            let para = if (final_w as f32) + 0.01 >= intrinsic.width && spec.max_lines >= intrinsic.lines.len() {
                intrinsic
            } else {
                text::layout(&spec.text, style, scale, Some(final_w as f32), spec.max_lines, spec.overflow, spec.soft_wrap)
            };
            (para, final_w)
        };
        let (para, w) = match spec.auto_size {
            None => layout_at(&spec.style),
            Some((min_sp, step)) => {
                // Largest size in steps of [step] from min to the style's size that fits.
                let max_sp = spec.style.size;
                let steps = ((max_sp - min_sp) / step).floor().max(0.0) as i32;
                let fits = |sp: f32| -> Option<(Rc<Paragraph>, i32)> {
                    let style = TextStyle { size: sp, ..spec.style };
                    let (p, w) = layout_at(&style);
                    let over_w = p.width > w as f32 + 0.01 || p.overflowed;
                    let over_h = c.has_bounded_height() && p.height.ceil() as i32 > c.max_h;
                    if over_w || over_h { None } else { Some((p, w)) }
                };
                if let Some(found) = fits(max_sp) {
                    found
                } else {
                    let (mut lo, mut hi) = (0, steps);
                    let mut best = None;
                    while lo <= hi {
                        let mid = (lo + hi) / 2;
                        match fits(min_sp + mid as f32 * step) {
                            Some(found) => {
                                best = Some(found);
                                lo = mid + 1;
                            }
                            None => hi = mid - 1,
                        }
                    }
                    best.unwrap_or_else(|| layout_at(&TextStyle { size: min_sp, ..spec.style }))
                }
            }
        };
        let w = if w == INF { para.width.ceil() as i32 } else { w };
        let h = c.constrain_h(para.height.ceil() as i32);
        let w = c.constrain_w(w);
        self.nodes[id].paragraph = Some(para);
        (w, h)
    }

    /// Lays out the whole tree in a window of w×h px.
    pub fn layout(&mut self, root: NodeId, w: i32, h: i32) {
        if self.nodes.is_empty() {
            return;
        }
        self.measure(root, Constraints::fixed(w, h));
        self.nodes[root].pos = (0, 0);
    }
}

/// Records a level; a size that breaks [c] is coerced into it and the real box centered.
fn finish_level(levels: &mut [Level], i: usize, c: Constraints, size: (i32, i32), inner: (i32, i32)) -> (i32, i32) {
    let (cw, ch) = c.constrain(size.0, size.1);
    levels[i] = Level { size, shift: ((cw - size.0) / 2, (ch - size.1) / 2), inner };
    (cw, ch)
}

/// ContentPainterModifier sizing: the painter's size scaled to fit the constraints.
fn painter_size(c: &Constraints, iw: f32, ih: f32) -> (i32, i32) {
    if c.has_fixed_width() && c.has_fixed_height() {
        return (c.max_w, c.max_h);
    }
    if iw <= 0.0 || ih <= 0.0 {
        return (c.min_w, c.min_h);
    }
    let w = if c.has_fixed_width() { c.max_w as f32 } else { iw };
    let h = if c.has_fixed_height() { c.max_h as f32 } else { ih };
    let (cw, ch) = c.constrain(w.round() as i32, h.round() as i32);
    // Keep the aspect ratio when one side was limited.
    let sx = cw as f32 / iw;
    let sy = ch as f32 / ih;
    let s = sx.min(sy);
    if (sx - sy).abs() < 1e-4 || c.has_fixed_width() || c.has_fixed_height() { (cw, ch) } else { c.constrain((iw * s).round() as i32, (ih * s).round() as i32) }
}

/// AspectRatioNode.findSize.
fn aspect_size(c: &Constraints, ratio: f32) -> Option<(i32, i32)> {
    let satisfied = |w: i32, h: i32| w >= c.min_w && w <= c.max_w && h >= c.min_h && h <= c.max_h;
    let try_max_w = |enforce: bool| {
        if c.max_w != INF {
            let h = (c.max_w as f32 / ratio).round() as i32;
            if h > 0 && (!enforce || satisfied(c.max_w, h)) {
                return Some((c.max_w, h));
            }
        }
        None
    };
    let try_max_h = |enforce: bool| {
        if c.max_h != INF {
            let w = (c.max_h as f32 * ratio).round() as i32;
            if w > 0 && (!enforce || satisfied(w, c.max_h)) {
                return Some((w, c.max_h));
            }
        }
        None
    };
    let try_min_w = |enforce: bool| {
        let h = (c.min_w as f32 / ratio).round() as i32;
        if h > 0 && (!enforce || satisfied(c.min_w, h)) {
            return Some((c.min_w, h));
        }
        None
    };
    let try_min_h = |enforce: bool| {
        let w = (c.min_h as f32 * ratio).round() as i32;
        if w > 0 && (!enforce || satisfied(w, c.min_h)) {
            return Some((w, c.min_h));
        }
        None
    };
    try_max_w(true)
        .or_else(|| try_max_h(true))
        .or_else(|| try_min_w(true))
        .or_else(|| try_min_h(true))
        .or_else(|| try_max_w(false))
        .or_else(|| try_max_h(false))
        .or_else(|| try_min_w(false))
        .or_else(|| try_min_h(false))
}
