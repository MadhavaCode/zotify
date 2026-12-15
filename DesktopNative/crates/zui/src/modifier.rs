//! Modifiers, in Compose's order rules: a chain applied outside-in. Layout modifiers (size,
//! padding, offset…) each wrap what follows; a drawing or input modifier works on the area of
//! the next layout modifier after it (or the content when none follows), so
//! `background().padding()` paints behind the padding and `padding().background()` inside it.

use std::rc::Rc;

use crate::color::Color;
use crate::geom::{Constraints, Point, Rect};
use crate::input::{Cursor, KeyEvent, PointerEvent};
use crate::paint::{Blend, Brush, Shape};
use crate::record::DrawScope;

/// Alignment as Compose's BiasAlignment: -1 start/top, 0 center, 1 end/bottom.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Align {
    pub h: f32,
    pub v: f32,
}

impl Align {
    pub const TOP_START: Align = Align { h: -1.0, v: -1.0 };
    pub const TOP_CENTER: Align = Align { h: 0.0, v: -1.0 };
    pub const TOP_END: Align = Align { h: 1.0, v: -1.0 };
    pub const CENTER_START: Align = Align { h: -1.0, v: 0.0 };
    pub const CENTER: Align = Align { h: 0.0, v: 0.0 };
    pub const CENTER_END: Align = Align { h: 1.0, v: 0.0 };
    pub const BOTTOM_START: Align = Align { h: -1.0, v: 1.0 };
    pub const BOTTOM_CENTER: Align = Align { h: 0.0, v: 1.0 };
    pub const BOTTOM_END: Align = Align { h: 1.0, v: 1.0 };

    /// BiasAlignment.align: where a w×h box sits in a space.
    pub fn offset(&self, w: i32, h: i32, space_w: i32, space_h: i32) -> (i32, i32) {
        (align1(self.h, w, space_w), align1(self.v, h, space_h))
    }
}

/// One-axis bias alignment: round((space - size) / 2 × (1 + bias)).
pub fn align1(bias: f32, size: i32, space: i32) -> i32 {
    let center = (space - size) as f32 / 2.0;
    (center * (1.0 + bias)).round() as i32
}

/// What a graphics layer does, read when the frame is drawn (graphicsLayer { }).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayerValues {
    pub alpha: f32,
    pub scale_x: f32,
    pub scale_y: f32,
    pub translation_x: f32,
    pub translation_y: f32,
    /// TransformOrigin (fractions of the size).
    pub origin: (f32, f32),
    pub clip: bool,
    pub shape: Shape,
    /// CompositingStrategy.Offscreen.
    pub offscreen: bool,
    /// shadowElevation (dp): a shadow of [shape] under the layer, moved and scaled with it.
    pub shadow_elevation: f32,
    /// Kept as an image between frames (paint::CacheSpec): for big content that moves or
    /// fades as a whole (a page sliding), so a frame copies it instead of painting it again.
    pub cache: bool,
    /// With [cache]: the content covers its whole area (painted over black).
    pub opaque: bool,
    /// With [cache]: whose image it is ([Modifier::cached_layer_of]).
    pub cache_owner: u64,
}

impl Default for LayerValues {
    fn default() -> Self {
        LayerValues {
            alpha: 1.0,
            scale_x: 1.0,
            scale_y: 1.0,
            translation_x: 0.0,
            translation_y: 0.0,
            origin: (0.5, 0.5),
            clip: false,
            shape: Shape::Rect,
            offscreen: false,
            shadow_elevation: 0.0,
            cache: false,
            opaque: false,
            cache_owner: 0,
        }
    }
}

pub type LayerFn = Rc<dyn Fn(&mut LayerValues, (f32, f32))>;
pub type DrawFn = Rc<dyn Fn(&mut DrawScope)>;
pub type PointerFn = Rc<dyn Fn(&mut PointerEvent)>;
pub type KeyFn = Rc<dyn Fn(&KeyEvent) -> bool>;
pub type PlacedFn = Rc<dyn Fn(Rect)>;
pub type SizeFn = Rc<dyn Fn(i32, i32)>;
/// A layout modifier in two steps: the constraints for what's inside, then (from the
/// incoming constraints and the inside's size) this one's size and where the inside goes.
#[derive(Clone)]
pub struct MeasureFn {
    pub inner: Rc<dyn Fn(Constraints) -> Constraints>,
    pub place: Rc<dyn Fn(Constraints, (i32, i32)) -> ((i32, i32), (i32, i32))>,
}

/// Sizes, in dp. NaN = unspecified.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SizeSpec {
    pub min_w: f32,
    pub max_w: f32,
    pub min_h: f32,
    pub max_h: f32,
    /// Respect the incoming constraints (size/width/height); false for required*.
    pub enforce: bool,
}

#[derive(Clone)]
pub enum Mod {
    Size(SizeSpec),
    /// fillMaxWidth/Height/Size(fraction).
    Fill {
        horizontal: bool,
        vertical: bool,
        fraction: f32,
    },
    /// wrapContentWidth/Height: the content may be smaller, aligned in the space.
    Wrap {
        horizontal: bool,
        vertical: bool,
        align: Align,
        unbounded: bool,
    },
    Padding {
        l: f32,
        t: f32,
        r: f32,
        b: f32,
    },
    /// Placement offset, dp (offset(x, y)).
    Offset {
        x: f32,
        y: f32,
    },
    /// Placement offset in px, read at layout (offset { IntOffset }).
    OffsetPx(Rc<dyn Fn() -> (i32, i32)>),
    AspectRatio(f32),
    /// A layout modifier: measure the inside with the given function → (size, offset of the
    /// inside).
    Layout(MeasureFn),
    Weight {
        weight: f32,
        fill: bool,
    },
    /// Alignment of this child in a Box (or one axis in a Row/Column: the other is ignored).
    AlignSelf(Align),
    MatchParentSize,
    ZIndex(f32),
    Background {
        brush: Brush,
        shape: Shape,
        alpha: f32,
    },
    Border {
        width: f32,
        brush: Brush,
        shape: Shape,
    },
    Shadow {
        elevation: f32,
        shape: Shape,
        ambient: Color,
        spot: Color,
    },
    Layer(LayerFn),
    DrawBehind(DrawFn),
    /// Draws after the content (drawWithContent { drawContent(); … }).
    DrawOver(DrawFn),
    Pointer {
        handler: PointerFn,
        initial: bool,
    },
    Cursor(Cursor),
    Key {
        handler: KeyFn,
        preview: bool,
    },
    /// Makes the node focusable; the id is the focus target's stable id.
    Focusable {
        id: u64,
        on_focus: Option<Rc<dyn Fn(bool)>>,
    },
    OnPlaced(PlacedFn),
    OnSize(SizeFn),
    /// For tests and tours: find this node by name.
    Tag(Rc<str>),
    /// Modifier.animateItem on a lazy item's root.
    AnimateItem(crate::lazy::ItemAnimation),
}

impl std::fmt::Debug for Mod {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let name = match self {
            Mod::Size(s) => return write!(f, "Size({s:?})"),
            Mod::Fill { .. } => "Fill",
            Mod::Wrap { .. } => "Wrap",
            Mod::Padding { l, t, r, b } => return write!(f, "Padding({l},{t},{r},{b})"),
            Mod::Offset { .. } => "Offset",
            Mod::OffsetPx(_) => "OffsetPx",
            Mod::AspectRatio(_) => "AspectRatio",
            Mod::Layout(_) => "Layout",
            Mod::Weight { .. } => "Weight",
            Mod::AlignSelf(_) => "AlignSelf",
            Mod::MatchParentSize => "MatchParentSize",
            Mod::ZIndex(_) => "ZIndex",
            Mod::Background { .. } => "Background",
            Mod::Border { .. } => "Border",
            Mod::Shadow { .. } => "Shadow",
            Mod::Layer(_) => "Layer",
            Mod::DrawBehind(_) => "DrawBehind",
            Mod::DrawOver(_) => "DrawOver",
            Mod::Pointer { .. } => "Pointer",
            Mod::Cursor(_) => "Cursor",
            Mod::Key { .. } => "Key",
            Mod::Focusable { .. } => "Focusable",
            Mod::OnPlaced(_) => "OnPlaced",
            Mod::OnSize(_) => "OnSize",
            Mod::Tag(t) => return write!(f, "Tag({t})"),
            Mod::AnimateItem(_) => "AnimateItem",
        };
        f.write_str(name)
    }
}

impl Mod {
    /// Whether this one takes part in measuring (wraps what follows).
    pub fn is_layout(&self) -> bool {
        matches!(
            self,
            Mod::Size(_)
                | Mod::Fill { .. }
                | Mod::Wrap { .. }
                | Mod::Padding { .. }
                | Mod::Offset { .. }
                | Mod::OffsetPx(_)
                | Mod::AspectRatio(_)
                | Mod::Layout(_)
        )
    }
}

/// A modifier chain.
#[derive(Clone, Default, Debug)]
pub struct Modifier {
    pub mods: Vec<Mod>,
}

const NAN: f32 = f32::NAN;

impl Modifier {
    pub fn new() -> Modifier {
        Modifier { mods: Vec::new() }
    }

    pub fn then(mut self, other: Modifier) -> Modifier {
        self.mods.extend(other.mods);
        self
    }

    pub fn push(mut self, m: Mod) -> Modifier {
        self.mods.push(m);
        self
    }

    /// Adds [m] only when [cond].
    pub fn then_if(self, cond: bool, m: impl FnOnce(Modifier) -> Modifier) -> Modifier {
        if cond { m(self) } else { self }
    }

    pub fn is_empty(&self) -> bool {
        self.mods.is_empty()
    }

    // Size

    fn size_spec(self, min_w: f32, max_w: f32, min_h: f32, max_h: f32, enforce: bool) -> Modifier {
        self.push(Mod::Size(SizeSpec { min_w, max_w, min_h, max_h, enforce }))
    }
    pub fn size(self, dp: f32) -> Modifier {
        self.size_spec(dp, dp, dp, dp, true)
    }
    pub fn size2(self, w: f32, h: f32) -> Modifier {
        self.size_spec(w, w, h, h, true)
    }
    pub fn width(self, dp: f32) -> Modifier {
        self.size_spec(dp, dp, NAN, NAN, true)
    }
    pub fn height(self, dp: f32) -> Modifier {
        self.size_spec(NAN, NAN, dp, dp, true)
    }
    /// widthIn(min, max): NaN for either = unspecified.
    pub fn width_in(self, min: f32, max: f32) -> Modifier {
        self.size_spec(min, max, NAN, NAN, true)
    }
    pub fn height_in(self, min: f32, max: f32) -> Modifier {
        self.size_spec(NAN, NAN, min, max, true)
    }
    pub fn size_in(self, min_w: f32, min_h: f32, max_w: f32, max_h: f32) -> Modifier {
        self.size_spec(min_w, max_w, min_h, max_h, true)
    }
    pub fn required_size(self, w: f32, h: f32) -> Modifier {
        self.size_spec(w, w, h, h, false)
    }
    pub fn required_width(self, w: f32) -> Modifier {
        self.size_spec(w, w, NAN, NAN, false)
    }
    pub fn required_height(self, h: f32) -> Modifier {
        self.size_spec(NAN, NAN, h, h, false)
    }
    pub fn fill_max_width(self) -> Modifier {
        self.push(Mod::Fill { horizontal: true, vertical: false, fraction: 1.0 })
    }
    pub fn fill_max_width_fraction(self, fraction: f32) -> Modifier {
        self.push(Mod::Fill { horizontal: true, vertical: false, fraction })
    }
    pub fn fill_max_height(self) -> Modifier {
        self.push(Mod::Fill { horizontal: false, vertical: true, fraction: 1.0 })
    }
    pub fn fill_max_size(self) -> Modifier {
        self.push(Mod::Fill { horizontal: true, vertical: true, fraction: 1.0 })
    }
    pub fn wrap_content_width(self, align: Align) -> Modifier {
        self.push(Mod::Wrap { horizontal: true, vertical: false, align, unbounded: false })
    }
    pub fn wrap_content_height(self, align: Align) -> Modifier {
        self.push(Mod::Wrap { horizontal: false, vertical: true, align, unbounded: false })
    }
    pub fn wrap_content_size(self, align: Align) -> Modifier {
        self.push(Mod::Wrap { horizontal: true, vertical: true, align, unbounded: false })
    }
    pub fn aspect_ratio(self, ratio: f32) -> Modifier {
        self.push(Mod::AspectRatio(ratio))
    }

    // Padding and offset

    pub fn padding(self, dp: f32) -> Modifier {
        self.push(Mod::Padding { l: dp, t: dp, r: dp, b: dp })
    }
    pub fn padding_hv(self, horizontal: f32, vertical: f32) -> Modifier {
        self.push(Mod::Padding { l: horizontal, t: vertical, r: horizontal, b: vertical })
    }
    pub fn padding_h(self, horizontal: f32) -> Modifier {
        self.padding_hv(horizontal, 0.0)
    }
    pub fn padding_v(self, vertical: f32) -> Modifier {
        self.padding_hv(0.0, vertical)
    }
    /// padding(start, top, end, bottom).
    pub fn padding4(self, start: f32, top: f32, end: f32, bottom: f32) -> Modifier {
        self.push(Mod::Padding { l: start, t: top, r: end, b: bottom })
    }
    pub fn padding_start(self, dp: f32) -> Modifier {
        self.padding4(dp, 0.0, 0.0, 0.0)
    }
    pub fn padding_end(self, dp: f32) -> Modifier {
        self.padding4(0.0, 0.0, dp, 0.0)
    }
    pub fn padding_top(self, dp: f32) -> Modifier {
        self.padding4(0.0, dp, 0.0, 0.0)
    }
    pub fn padding_bottom(self, dp: f32) -> Modifier {
        self.padding4(0.0, 0.0, 0.0, dp)
    }
    pub fn padding_values(self, p: PaddingValues) -> Modifier {
        self.padding4(p.start, p.top, p.end, p.bottom)
    }
    pub fn offset(self, x: f32, y: f32) -> Modifier {
        self.push(Mod::Offset { x, y })
    }
    pub fn offset_px(self, f: impl Fn() -> (i32, i32) + 'static) -> Modifier {
        self.push(Mod::OffsetPx(Rc::new(f)))
    }
    /// Modifier.layout: [inner] gives the inside's constraints; [place] this one's size and
    /// the inside's offset.
    pub fn layout(
        self,
        inner: impl Fn(Constraints) -> Constraints + 'static,
        place: impl Fn(Constraints, (i32, i32)) -> ((i32, i32), (i32, i32)) + 'static,
    ) -> Modifier {
        self.push(Mod::Layout(MeasureFn { inner: Rc::new(inner), place: Rc::new(place) }))
    }

    // Parent data

    pub fn weight(self, weight: f32) -> Modifier {
        self.push(Mod::Weight { weight, fill: true })
    }
    pub fn weight_fill(self, weight: f32, fill: bool) -> Modifier {
        self.push(Mod::Weight { weight, fill })
    }
    pub fn align(self, align: Align) -> Modifier {
        self.push(Mod::AlignSelf(align))
    }
    pub fn match_parent_size(self) -> Modifier {
        self.push(Mod::MatchParentSize)
    }
    pub fn z_index(self, z: f32) -> Modifier {
        self.push(Mod::ZIndex(z))
    }

    // Drawing

    pub fn background(self, color: Color) -> Modifier {
        self.push(Mod::Background { brush: Brush::Solid(color), shape: Shape::Rect, alpha: 1.0 })
    }
    pub fn background_shape(self, color: Color, shape: Shape) -> Modifier {
        self.push(Mod::Background { brush: Brush::Solid(color), shape, alpha: 1.0 })
    }
    pub fn background_brush(self, brush: Brush, shape: Shape) -> Modifier {
        self.push(Mod::Background { brush, shape, alpha: 1.0 })
    }
    pub fn border(self, width: f32, color: Color, shape: Shape) -> Modifier {
        self.push(Mod::Border { width, brush: Brush::Solid(color), shape })
    }
    pub fn shadow(self, elevation: f32, shape: Shape) -> Modifier {
        self.shadow_colored(elevation, shape, Color::BLACK, Color::BLACK)
    }
    /// Modifier.shadow's shadow only. Compose's shadow also clips to [shape] by default
    /// (`clip` = elevation > 0): follow it with `.clip(shape)` (or `.clip_to_bounds()`).
    pub fn shadow_colored(self, elevation: f32, shape: Shape, ambient: Color, spot: Color) -> Modifier {
        if elevation <= 0.0 {
            return self;
        }
        self.push(Mod::Shadow { elevation, shape, ambient, spot })
    }
    pub fn clip(self, shape: Shape) -> Modifier {
        self.push(Mod::Layer(Rc::new(move |l: &mut LayerValues, _| {
            l.clip = true;
            l.shape = shape;
        })))
    }
    pub fn clip_to_bounds(self) -> Modifier {
        self.clip(Shape::Rect)
    }
    pub fn graphics_layer(self, f: impl Fn(&mut LayerValues, (f32, f32)) + 'static) -> Modifier {
        self.push(Mod::Layer(Rc::new(f)))
    }
    /// Keeps what's inside as an image between frames (LayerValues::cache): moving or fading
    /// it then copies the image instead of painting it again. [opaque]: it covers its area.
    pub fn cached_layer(self, opaque: bool) -> Modifier {
        self.cached_layer_of(opaque, 0)
    }
    /// [cached_layer] whose image belongs to [owner] (e.g. a page): off screen, it's kept only
    /// while [owner] is one of [crate::render::keep_layers_of]'s.
    pub fn cached_layer_of(self, opaque: bool, owner: u64) -> Modifier {
        self.push(Mod::Layer(Rc::new(move |l: &mut LayerValues, _| {
            l.cache = true;
            l.opaque = opaque;
            l.cache_owner = owner;
        })))
    }
    pub fn alpha(self, alpha: f32) -> Modifier {
        self.push(Mod::Layer(Rc::new(move |l: &mut LayerValues, _| l.alpha = alpha)))
    }
    pub fn draw_behind(self, f: impl Fn(&mut DrawScope) + 'static) -> Modifier {
        self.push(Mod::DrawBehind(Rc::new(f)))
    }
    pub fn draw_over(self, f: impl Fn(&mut DrawScope) + 'static) -> Modifier {
        self.push(Mod::DrawOver(Rc::new(f)))
    }

    // Input

    pub fn pointer_input(self, f: impl Fn(&mut PointerEvent) + 'static) -> Modifier {
        self.push(Mod::Pointer { handler: Rc::new(f), initial: false })
    }
    /// Sees events before the children do (PointerEventPass.Initial).
    pub fn pointer_input_initial(self, f: impl Fn(&mut PointerEvent) + 'static) -> Modifier {
        self.push(Mod::Pointer { handler: Rc::new(f), initial: true })
    }
    pub fn cursor(self, cursor: Cursor) -> Modifier {
        self.push(Mod::Cursor(cursor))
    }
    /// A keyboard focus target ([id]); [on_focus] hears it gaining and losing focus.
    pub fn focusable(self, id: u64, on_focus: impl Fn(bool) + 'static) -> Modifier {
        self.push(Mod::Focusable { id, on_focus: Some(Rc::new(on_focus)) })
    }

    pub fn on_key(self, f: impl Fn(&KeyEvent) -> bool + 'static) -> Modifier {
        self.push(Mod::Key { handler: Rc::new(f), preview: false })
    }
    pub fn on_preview_key(self, f: impl Fn(&KeyEvent) -> bool + 'static) -> Modifier {
        self.push(Mod::Key { handler: Rc::new(f), preview: true })
    }
    pub fn on_placed(self, f: impl Fn(Rect) + 'static) -> Modifier {
        self.push(Mod::OnPlaced(Rc::new(f)))
    }
    pub fn on_size_changed(self, f: impl Fn(i32, i32) + 'static) -> Modifier {
        self.push(Mod::OnSize(Rc::new(f)))
    }
    pub fn animate_item(self, animation: crate::lazy::ItemAnimation) -> Modifier {
        self.push(Mod::AnimateItem(animation))
    }
    pub fn tag(self, name: &str) -> Modifier {
        self.push(Mod::Tag(Rc::from(name)))
    }

    /// Blending for what this layer's content draws over (used with offscreen layers).
    pub fn blend_over(self, rect_brush: Brush, blend: Blend) -> Modifier {
        self.draw_over(move |d| {
            let (w, h) = (d.size.0, d.size.1);
            d.rect_brush(&rect_brush, Rect::new(0.0, 0.0, w, h), blend);
        })
    }

    // Parent data queries

    pub fn weight_of(&self) -> Option<(f32, bool)> {
        self.mods.iter().rev().find_map(|m| match m {
            Mod::Weight { weight, fill } => Some((*weight, *fill)),
            _ => None,
        })
    }
    pub fn align_of(&self) -> Option<Align> {
        self.mods.iter().find_map(|m| match m {
            Mod::AlignSelf(a) => Some(*a),
            _ => None,
        })
    }
    pub fn z_of(&self) -> f32 {
        self.mods
            .iter()
            .find_map(|m| match m {
                Mod::ZIndex(z) => Some(*z),
                _ => None,
            })
            .unwrap_or(0.0)
    }
    pub fn matches_parent_size(&self) -> bool {
        self.mods.iter().any(|m| matches!(m, Mod::MatchParentSize))
    }
    pub fn tag_of(&self) -> Option<&str> {
        self.mods.iter().find_map(|m| match m {
            Mod::Tag(t) => Some(&**t),
            _ => None,
        })
    }
}

/// PaddingValues (dp).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PaddingValues {
    pub start: f32,
    pub top: f32,
    pub end: f32,
    pub bottom: f32,
}

impl PaddingValues {
    pub fn all(dp: f32) -> PaddingValues {
        PaddingValues { start: dp, top: dp, end: dp, bottom: dp }
    }
    pub fn hv(horizontal: f32, vertical: f32) -> PaddingValues {
        PaddingValues { start: horizontal, top: vertical, end: horizontal, bottom: vertical }
    }
    pub fn new(start: f32, top: f32, end: f32, bottom: f32) -> PaddingValues {
        PaddingValues { start, top, end, bottom }
    }
}

/// Arrangement along the main axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Arrangement {
    Start,
    End,
    Center,
    SpaceBetween,
    SpaceEvenly,
    SpaceAround,
    /// spacedBy(dp, alignment): the group aligned by the bias when there's room left (NaN: no
    /// alignment, as plain spacedBy(dp)).
    SpacedBy(f32, f32),
}

impl Arrangement {
    pub fn spaced_by(dp: f32) -> Arrangement {
        Arrangement::SpacedBy(dp, f32::NAN)
    }
    pub fn spacing_dp(&self) -> f32 {
        match self {
            Arrangement::SpacedBy(dp, _) => *dp,
            _ => 0.0,
        }
    }

    /// Arrangement.arrange: positions for [sizes] in [total] px; [spacing] = spacing in px.
    pub fn arrange(&self, total: i32, sizes: &[i32], spacing: i32) -> Vec<i32> {
        let n = sizes.len();
        let mut out = vec![0; n];
        let consumed: i32 = sizes.iter().sum();
        match *self {
            Arrangement::Start => {
                let mut x = 0;
                for (i, s) in sizes.iter().enumerate() {
                    out[i] = x;
                    x += s;
                }
            }
            Arrangement::End => {
                let mut x = total - consumed;
                for (i, s) in sizes.iter().enumerate() {
                    out[i] = x;
                    x += s;
                }
            }
            Arrangement::Center => {
                let mut current = (total - consumed) as f32 / 2.0;
                for (i, s) in sizes.iter().enumerate() {
                    out[i] = current.round() as i32;
                    current += *s as f32;
                }
            }
            Arrangement::SpaceBetween => {
                if n == 0 {
                    return out;
                }
                let gap = if n > 1 { (total - consumed) as f32 / (n - 1) as f32 } else { 0.0 };
                let mut current = 0.0f32;
                for (i, s) in sizes.iter().enumerate() {
                    out[i] = current.round() as i32;
                    current += *s as f32 + gap;
                }
            }
            Arrangement::SpaceEvenly => {
                let gap = (total - consumed) as f32 / (n + 1) as f32;
                let mut current = gap;
                for (i, s) in sizes.iter().enumerate() {
                    out[i] = current.round() as i32;
                    current += *s as f32 + gap;
                }
            }
            Arrangement::SpaceAround => {
                let gap = if n > 0 { (total - consumed) as f32 / n as f32 } else { 0.0 };
                let mut current = gap / 2.0;
                for (i, s) in sizes.iter().enumerate() {
                    out[i] = current.round() as i32;
                    current += *s as f32 + gap;
                }
            }
            Arrangement::SpacedBy(_, bias) => {
                let mut occupied = 0;
                let mut last_space = 0;
                for (i, s) in sizes.iter().enumerate() {
                    out[i] = occupied.min(total - s);
                    last_space = spacing.min(total - out[i] - s);
                    occupied = out[i] + s + last_space;
                }
                let occupied = occupied - last_space;
                if !bias.is_nan() && occupied < total {
                    let shift = align1(bias, occupied, total);
                    for v in out.iter_mut() {
                        *v += shift;
                    }
                }
            }
        }
        out
    }
}

/// A point in a node's local coordinates (for pointer events).
pub type LocalPoint = Point;
