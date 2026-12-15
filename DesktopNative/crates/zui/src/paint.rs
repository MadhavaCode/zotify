//! What gets drawn: shapes, brushes, images, and the display list a frame records.
//! [crate::render] turns a display list into pixels, repainting only what changed.

use std::rc::Rc;

use tiny_skia::{GradientStop, Path, PathBuilder, Pixmap, Point as SkPoint, SpreadMode, Transform};

use crate::color::Color;
use crate::geom::{IRect, Point, Rect};
use crate::text::Paragraph;

/// A corner size: dp, or a percentage of the shorter side (CornerSize(percent)).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Corner {
    Dp(f32),
    Percent(f32),
}

impl Corner {
    fn px(&self, min_side: f32, scale: f32) -> f32 {
        match *self {
            Corner::Dp(dp) => dp * scale,
            Corner::Percent(p) => min_side * p / 100.0,
        }
    }
}

/// Compose shapes Zotify uses: RectangleShape, RoundedCornerShape, CircleShape.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    Rect,
    /// top-start, top-end, bottom-end, bottom-start.
    Rounded([Corner; 4]),
}

impl Shape {
    pub const CIRCLE: Shape = Shape::Rounded([Corner::Percent(50.0); 4]);

    pub fn rounded(dp: f32) -> Shape {
        Shape::Rounded([Corner::Dp(dp); 4])
    }

    pub fn rounded4(top_start: f32, top_end: f32, bottom_end: f32, bottom_start: f32) -> Shape {
        Shape::Rounded([Corner::Dp(top_start), Corner::Dp(top_end), Corner::Dp(bottom_end), Corner::Dp(bottom_start)])
    }

    /// Corner radii in px for a w×h box (CornerBasedShape.createOutline: each at most half
    /// the shorter side).
    pub fn radii(&self, w: f32, h: f32, scale: f32) -> Radii {
        match self {
            Shape::Rect => Radii::ZERO,
            Shape::Rounded(corners) => {
                let min = w.min(h);
                let half = min / 2.0;
                let r = |c: &Corner| c.px(min, scale).clamp(0.0, half.max(0.0));
                Radii([r(&corners[0]), r(&corners[1]), r(&corners[2]), r(&corners[3])])
            }
        }
    }
}

/// Resolved corner radii in px: top-left, top-right, bottom-right, bottom-left.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Radii(pub [f32; 4]);

impl Radii {
    pub const ZERO: Radii = Radii([0.0; 4]);
    pub fn all(r: f32) -> Radii {
        Radii([r; 4])
    }
    pub fn is_zero(&self) -> bool {
        self.0.iter().all(|r| *r <= 0.0)
    }
    pub fn scaled(&self, s: f32) -> Radii {
        Radii(self.0.map(|r| r * s))
    }
    fn bits(&self) -> [u32; 4] {
        self.0.map(|r| r.to_bits())
    }
}

/// Kappa for quarter circles drawn as cubics.
const KAPPA: f32 = 0.552_284_8;

/// A rounded-rect path (corners as quarter ellipses).
pub fn rrect_path(rect: Rect, radii: Radii) -> Option<Path> {
    if rect.is_empty() {
        return None;
    }
    if radii.is_zero() {
        return Some(PathBuilder::from_rect(rect.to_skia()?));
    }
    let [tl, tr, br, bl] = radii.0;
    let (l, t, r, b) = (rect.x, rect.y, rect.right(), rect.bottom());
    let mut p = PathBuilder::new();
    p.move_to(l + tl, t);
    p.line_to(r - tr, t);
    if tr > 0.0 {
        p.cubic_to(r - tr + tr * KAPPA, t, r, t + tr - tr * KAPPA, r, t + tr);
    }
    p.line_to(r, b - br);
    if br > 0.0 {
        p.cubic_to(r, b - br + br * KAPPA, r - br + br * KAPPA, b, r - br, b);
    }
    p.line_to(l + bl, b);
    if bl > 0.0 {
        p.cubic_to(l + bl - bl * KAPPA, b, l, b - bl + bl * KAPPA, l, b - bl);
    }
    p.line_to(l, t + tl);
    if tl > 0.0 {
        p.cubic_to(l, t + tl - tl * KAPPA, l + tl - tl * KAPPA, t, l + tl, t);
    }
    p.close();
    p.finish()
}

/// A brush before it knows the size it fills (Compose's Brush).
#[derive(Clone, Debug, PartialEq)]
pub enum Brush {
    Solid(Color),
    /// Brush.linearGradient: start/end in px of the draw area; infinity = its far edge.
    Linear {
        colors: Vec<Color>,
        stops: Option<Vec<f32>>,
        start: Point,
        end: Point,
    },
    /// Brush.radialGradient: center None = the area's center; radius infinity = half its
    /// shorter side.
    Radial {
        colors: Vec<Color>,
        stops: Option<Vec<f32>>,
        center: Option<Point>,
        radius: f32,
    },
}

impl Brush {
    pub fn linear(colors: Vec<Color>) -> Brush {
        Brush::Linear { colors, stops: None, start: Point::ZERO, end: Point::new(f32::INFINITY, f32::INFINITY) }
    }
    pub fn vertical(colors: Vec<Color>, start_y: f32, end_y: f32) -> Brush {
        Brush::Linear { colors, stops: None, start: Point::new(0.0, start_y), end: Point::new(0.0, end_y) }
    }
    pub fn vertical_stops(stops: Vec<(f32, Color)>, start_y: f32, end_y: f32) -> Brush {
        let (s, c): (Vec<f32>, Vec<Color>) = stops.into_iter().unzip();
        Brush::Linear { colors: c, stops: Some(s), start: Point::new(0.0, start_y), end: Point::new(0.0, end_y) }
    }
    pub fn horizontal(colors: Vec<Color>, start_x: f32, end_x: f32) -> Brush {
        Brush::Linear { colors, stops: None, start: Point::new(start_x, 0.0), end: Point::new(end_x, 0.0) }
    }
    pub fn radial(colors: Vec<Color>, center: Option<Point>, radius: f32) -> Brush {
        Brush::Radial { colors, stops: None, center, radius }
    }

    /// The brush for an area of [size] whose top-left is (0, 0) (ShaderBrush.createShader).
    pub fn resolve(&self, w: f32, h: f32) -> Fill {
        match self {
            Brush::Solid(c) => Fill::Solid(*c),
            Brush::Linear { colors, stops, start, end } => {
                let fix = |v: f32, size: f32| if v.is_infinite() { size } else { v };
                Fill::Linear {
                    from: Point::new(fix(start.x, w), fix(start.y, h)),
                    to: Point::new(fix(end.x, w), fix(end.y, h)),
                    stops: color_stops(colors, stops.as_deref()),
                }
            }
            Brush::Radial { colors, stops, center, radius } => {
                let c = center.unwrap_or(Point::new(w / 2.0, h / 2.0));
                let r = if radius.is_infinite() { w.min(h) / 2.0 } else { *radius };
                Fill::Radial { center: c, radius: r, stops: color_stops(colors, stops.as_deref()) }
            }
        }
    }
}

fn color_stops(colors: &[Color], stops: Option<&[f32]>) -> Rc<[(f32, Color)]> {
    let n = colors.len();
    colors
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let at = match stops {
                Some(s) => s.get(i).copied().unwrap_or(1.0),
                None if n > 1 => i as f32 / (n - 1) as f32,
                None => 0.0,
            };
            (at, *c)
        })
        .collect()
}

/// A brush placed in drawing coordinates.
#[derive(Clone, Debug, PartialEq)]
pub enum Fill {
    Solid(Color),
    Linear { from: Point, to: Point, stops: Rc<[(f32, Color)]> },
    Radial { center: Point, radius: f32, stops: Rc<[(f32, Color)]> },
}

impl Fill {
    pub fn translate(&self, dx: f32, dy: f32) -> Fill {
        match self {
            Fill::Solid(c) => Fill::Solid(*c),
            Fill::Linear { from, to, stops } => {
                Fill::Linear { from: Point::new(from.x + dx, from.y + dy), to: Point::new(to.x + dx, to.y + dy), stops: stops.clone() }
            }
            Fill::Radial { center, radius, stops } => Fill::Radial { center: Point::new(center.x + dx, center.y + dy), radius: *radius, stops: stops.clone() },
        }
    }

    pub fn is_invisible(&self) -> bool {
        match self {
            Fill::Solid(c) => c.is_transparent(),
            Fill::Linear { stops, .. } | Fill::Radial { stops, .. } => stops.iter().all(|(_, c)| c.is_transparent()),
        }
    }

    /// The tiny-skia paint, with every colour's alpha times [alpha].
    pub fn to_paint(&self, alpha: f32) -> Option<tiny_skia::Paint<'static>> {
        let mut paint = tiny_skia::Paint { anti_alias: true, ..Default::default() };
        let sk_stops =
            |stops: &[(f32, Color)]| -> Vec<GradientStop> { stops.iter().map(|(at, c)| GradientStop::new(*at, c.mul_alpha(alpha).to_skia())).collect() };
        match self {
            Fill::Solid(c) => paint.set_color(c.mul_alpha(alpha).to_skia()),
            Fill::Linear { from, to, stops } => {
                if from == to {
                    paint.set_color(stops.last()?.1.mul_alpha(alpha).to_skia());
                } else {
                    paint.shader = tiny_skia::LinearGradient::new(
                        SkPoint::from_xy(from.x, from.y),
                        SkPoint::from_xy(to.x, to.y),
                        sk_stops(stops),
                        SpreadMode::Pad,
                        Transform::identity(),
                    )?;
                }
            }
            Fill::Radial { center, radius, stops } => {
                if *radius <= 0.0 {
                    return None;
                }
                let c = SkPoint::from_xy(center.x, center.y);
                paint.shader = tiny_skia::RadialGradient::new(c, 0.0, c, *radius, sk_stops(stops), SpreadMode::Pad, Transform::identity())?;
            }
        }
        Some(paint)
    }

    fn hash_into(&self, h: &mut Hasher) {
        match self {
            Fill::Solid(c) => {
                h.u(1);
                h.u(c.0 as u64);
            }
            Fill::Linear { from, to, stops } => {
                h.u(2);
                h.f(from.x);
                h.f(from.y);
                h.f(to.x);
                h.f(to.y);
                for (at, c) in stops.iter() {
                    h.f(*at);
                    h.u(c.0 as u64);
                }
            }
            Fill::Radial { center, radius, stops } => {
                h.u(3);
                h.f(center.x);
                h.f(center.y);
                h.f(*radius);
                for (at, c) in stops.iter() {
                    h.f(*at);
                    h.u(c.0 as u64);
                }
            }
        }
    }
}

/// Blend modes Zotify uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Blend {
    #[default]
    SrcOver,
    SrcAtop,
    DstIn,
    DstOut,
}

impl Blend {
    pub fn to_skia(self) -> tiny_skia::BlendMode {
        match self {
            Blend::SrcOver => tiny_skia::BlendMode::SourceOver,
            Blend::SrcAtop => tiny_skia::BlendMode::SourceAtop,
            Blend::DstIn => tiny_skia::BlendMode::DestinationIn,
            Blend::DstOut => tiny_skia::BlendMode::DestinationOut,
        }
    }
}

/// A decoded image (premultiplied RGBA) with an identity for change tracking.
pub struct Image {
    pub pixmap: Pixmap,
    pub id: u64,
}

impl Image {
    pub fn new(pixmap: Pixmap) -> Rc<Image> {
        thread_local!(static NEXT: std::cell::Cell<u64> = const { std::cell::Cell::new(1) });
        let id = NEXT.with(|n| {
            let v = n.get();
            n.set(v + 1);
            v
        });
        Rc::new(Image { pixmap, id })
    }
    pub fn width(&self) -> u32 {
        self.pixmap.width()
    }
    pub fn height(&self) -> u32 {
        self.pixmap.height()
    }
}

thread_local! {
    static FILL_IMAGES: std::cell::RefCell<Vec<(u64, Rc<Image>)>> = const { std::cell::RefCell::new(Vec::new()) };
}
/// How many painted fill images are kept: two pages' glows in a slide, the panel's, and the
/// sidebar's two (the page glow carried on, cross-fading between pages).
const FILL_IMAGES_KEPT: usize = 6;

/// [fills] (each a rect and what fills it, in a w×h px area) painted once into an image, and
/// the same image again while they stay the same. For big soft backgrounds drawn on every
/// frame otherwise (a page's glow: three page-wide gradients under each scroll and slide);
/// an image is a plain copy wherever it lands. The last six are kept until the window closes
/// (five can be on screen at once).
pub fn fills_image(w: f32, h: f32, fills: &[(Rect, Fill)]) -> Option<Rc<Image>> {
    let (pw, ph) = (w.round() as u32, h.round() as u32);
    if pw == 0 || ph == 0 {
        return None;
    }
    let mut hash = Hasher(0x0F11_1A6E);
    hash.u(((pw as u64) << 32) | ph as u64);
    for (rect, fill) in fills {
        hash.rect(rect);
        fill.hash_into(&mut hash);
    }
    let key = hash.0;
    let found = FILL_IMAGES.with(|kept| {
        let mut kept = kept.borrow_mut();
        let i = kept.iter().position(|(k, _)| *k == key)?;
        let hit = kept.remove(i);
        let image = hit.1.clone();
        kept.insert(0, hit);
        Some(image)
    });
    if found.is_some() {
        return found;
    }
    let image = Image::new(paint_fills(pw, ph, fills)?);
    FILL_IMAGES.with(|kept| {
        let mut kept = kept.borrow_mut();
        kept.insert(0, (key, image.clone()));
        kept.truncate(FILL_IMAGES_KEPT);
    });
    Some(image)
}

/// A fill's parts, to hand to another thread (a Fill shares its stops through an Rc).
#[derive(Clone)]
enum SentFill {
    Solid(Color),
    Linear(Point, Point, Vec<(f32, Color)>),
    Radial(Point, f32, Vec<(f32, Color)>),
}

impl SentFill {
    fn of(fill: &Fill) -> SentFill {
        match fill {
            Fill::Solid(c) => SentFill::Solid(*c),
            Fill::Linear { from, to, stops } => SentFill::Linear(*from, *to, stops.to_vec()),
            Fill::Radial { center, radius, stops } => SentFill::Radial(*center, *radius, stops.to_vec()),
        }
    }
    fn fill(&self) -> Fill {
        match self {
            SentFill::Solid(c) => Fill::Solid(*c),
            SentFill::Linear(from, to, stops) => Fill::Linear { from: *from, to: *to, stops: Rc::from(stops.as_slice()) },
            SentFill::Radial(center, radius, stops) => Fill::Radial { center: *center, radius: *radius, stops: Rc::from(stops.as_slice()) },
        }
    }
}

/// Paints [fills] into a new w×h image: in bands of rows on several threads (a page-wide
/// glow is about a million pixels of three gradients: ~15 ms on one core, the first time a
/// page shows, right as it starts sliding in).
fn paint_fills(w: u32, h: u32, fills: &[(Rect, Fill)]) -> Option<Pixmap> {
    let paint_band = |y0: u32, rows: u32, fills: &[(Rect, Fill)]| -> Option<Pixmap> {
        let mut band = Pixmap::new(w, rows)?;
        let to_band = Transform::from_translate(0.0, -(y0 as f32));
        let all = IRect::new(0, 0, w as i32, rows as i32);
        for (rect, fill) in fills {
            if !crate::gradient::fill_rect(&mut band, rect, fill, 1.0, &to_band, all)
                && let (Some(paint), Some(r)) = (fill.to_paint(1.0), rect.to_skia())
            {
                band.fill_rect(r, &paint, to_band, None);
            }
        }
        Some(band)
    };
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).clamp(1, 6) as u32;
    if threads == 1 || (w as u64 * h as u64) < 200_000 {
        return paint_band(0, h, fills);
    }
    let rows = h.div_ceil(threads);
    let sent: Vec<(Rect, SentFill)> = fills.iter().map(|(r, f)| (*r, SentFill::of(f))).collect();
    let bands: Vec<Option<Vec<u8>>> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..threads)
            .map(|i| {
                let (y0, sent) = (i * rows, &sent);
                scope.spawn(move || {
                    let n = rows.min(h.saturating_sub(y0));
                    if n == 0 {
                        return Some(Vec::new());
                    }
                    let fills: Vec<(Rect, Fill)> = sent.iter().map(|(r, f)| (*r, f.fill())).collect();
                    paint_band(y0, n, &fills).map(|b| b.take())
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().ok().flatten()).collect()
    });
    let mut data = Vec::with_capacity(w as usize * h as usize * 4);
    for band in bands {
        data.extend_from_slice(&band?);
    }
    Pixmap::from_vec(data, tiny_skia::IntSize::from_wh(w, h)?)
}

/// Bytes in the kept fill images, and how many.
pub fn fill_images_memory() -> (usize, usize) {
    FILL_IMAGES.with(|kept| {
        let kept = kept.borrow();
        (kept.iter().map(|(_, i)| (i.width() * i.height() * 4) as usize).sum(), kept.len())
    })
}

/// Lets the kept fill images go (the window closed).
pub fn release_fill_images() {
    FILL_IMAGES.with(|kept| kept.borrow_mut().clear());
}

impl std::fmt::Debug for Image {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Image#{}({}x{})", self.id, self.pixmap.width(), self.pixmap.height())
    }
}

/// A graphics layer: transform (scale about a pivot, then translation), alpha, clip.
#[derive(Clone, Debug, PartialEq)]
pub struct Layer {
    /// Local → parent.
    pub transform: Transform,
    pub alpha: f32,
    /// Clip to this rect (local coordinates), with rounded corners.
    pub clip: Option<(Rect, Radii)>,
    /// Draw into an offscreen buffer first (CompositingStrategy.Offscreen, or needed for a
    /// rounded clip / blending children).
    pub offscreen: bool,
    /// Kept as an image between frames (see [CacheSpec]).
    pub cache: Option<CacheSpec>,
}

/// A layer kept as an image between frames, as a compositor keeps a window: its content is
/// painted into its own image (local px, from the layer's origin), which repaints only what
/// changed inside; moving or fading the layer only copies the image. [opaque]: the content
/// covers its whole area (painted over black), so what's under it needn't be painted. [pad]:
/// up to how many px around the area the image also keeps, where the content draws past its
/// edges (shadows); 0 clips the content to the area.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CacheSpec {
    pub w: u32,
    pub h: u32,
    pub opaque: bool,
    pub pad: u32,
    /// How far (parent px) a transition has slid it from where it rests: its content is lit
    /// from there, so its shadows don't change (repaint) while it slides.
    pub slid: (i32, i32),
}

impl Layer {
    pub fn identity() -> Layer {
        Layer { transform: Transform::identity(), alpha: 1.0, clip: None, offscreen: false, cache: None }
    }
}

/// One recorded drawing step. Coordinates are local to the innermost layer.
#[derive(Clone, Debug)]
pub enum Op {
    Fill {
        rect: Rect,
        radii: Radii,
        fill: Fill,
        blend: Blend,
    },
    /// A rounded-rect outline: the stroke is centered on [rect]'s edge.
    Stroke {
        rect: Rect,
        radii: Radii,
        width: f32,
        fill: Fill,
    },
    Path {
        path: Rc<Path>,
        fill: Fill,
        stroke: Option<f32>,
        bounds: Rect,
    },
    /// [align]: 0 start, 0.5 center, 1 end, of each line within [width].
    Text {
        paragraph: Rc<Paragraph>,
        at: Point,
        color: Color,
        align: f32,
        width: f32,
    },
    Image {
        image: Rc<Image>,
        rect: Rect,
        radii: Radii,
        alpha: f32,
    },
    Shadow {
        rect: Radii2,
        elevation: f32,
        ambient: Color,
        spot: Color,
    },
    Push(Box<Layer>),
    Pop,
}

/// A shadow's shape (rect + radii).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Radii2 {
    pub rect: Rect,
    pub radii: Radii,
}

/// The ops one frame records, each with a stable key (node and order) for damage tracking.
#[derive(Default)]
pub struct DisplayList {
    pub ops: Vec<(u64, Op)>,
}

impl DisplayList {
    pub fn clear(&mut self) {
        self.ops.clear();
    }
    pub fn push(&mut self, key: u64, op: Op) {
        self.ops.push((key, op));
    }
}

/// FNV-style hasher for op contents.
pub struct Hasher(pub u64);

impl Default for Hasher {
    fn default() -> Self {
        Hasher(0xcbf2_9ce4_8422_2325)
    }
}

impl Hasher {
    pub fn u(&mut self, v: u64) {
        self.0 = (self.0 ^ v).wrapping_mul(0x0000_0100_0000_01b3);
        self.0 ^= self.0 >> 29;
    }
    pub fn f(&mut self, v: f32) {
        self.u(v.to_bits() as u64);
    }
    pub fn rect(&mut self, r: &Rect) {
        self.f(r.x);
        self.f(r.y);
        self.f(r.w);
        self.f(r.h);
    }
    pub fn radii(&mut self, r: &Radii) {
        for b in r.bits() {
            self.u(b as u64);
        }
    }
    pub fn transform(&mut self, t: &Transform) {
        for v in [t.sx, t.kx, t.ky, t.sy, t.tx, t.ty] {
            self.f(v);
        }
    }
    pub fn str(&mut self, s: &str) {
        for chunk in s.as_bytes().chunks(8) {
            let mut b = [0u8; 8];
            b[..chunk.len()].copy_from_slice(chunk);
            self.u(u64::from_le_bytes(b));
        }
        self.u(s.len() as u64);
    }
}

impl Op {
    /// Hash of what this op draws (its own content, not where its layers put it).
    pub fn content_hash(&self, h: &mut Hasher) {
        match self {
            Op::Fill { rect, radii, fill, blend } => {
                h.u(10);
                h.rect(rect);
                h.radii(radii);
                fill.hash_into(h);
                h.u(*blend as u64);
            }
            Op::Stroke { rect, radii, width, fill } => {
                h.u(11);
                h.rect(rect);
                h.radii(radii);
                h.f(*width);
                fill.hash_into(h);
            }
            Op::Path { path, fill, stroke, bounds } => {
                h.u(12);
                for p in path.points() {
                    h.f(p.x);
                    h.f(p.y);
                }
                h.u(path.verbs().len() as u64);
                h.rect(bounds);
                fill.hash_into(h);
                h.f(stroke.unwrap_or(-1.0));
            }
            Op::Text { paragraph, at, color, align, width } => {
                h.u(13);
                h.f(*align);
                h.f(*width);
                h.str(&paragraph.text);
                h.u(Rc::as_ptr(paragraph) as usize as u64);
                h.f(at.x);
                h.f(at.y);
                h.u(color.0 as u64);
            }
            Op::Image { image, rect, radii, alpha } => {
                h.u(14);
                h.u(image.id);
                h.rect(rect);
                h.radii(radii);
                h.f(*alpha);
            }
            Op::Shadow { rect, elevation, ambient, spot } => {
                h.u(15);
                h.rect(&rect.rect);
                h.radii(&rect.radii);
                h.f(*elevation);
                h.u(ambient.0 as u64);
                h.u(spot.0 as u64);
            }
            Op::Push(layer) => {
                h.u(16);
                h.transform(&layer.transform);
                h.f(layer.alpha);
                if let Some((r, radii)) = &layer.clip {
                    h.rect(r);
                    h.radii(radii);
                }
                h.u(layer.offscreen as u64);
                if let Some(c) = layer.cache {
                    h.u(((c.w as u64) << 32) | c.h as u64);
                    h.u(1 + c.opaque as u64 + ((c.pad as u64) << 8));
                    h.u((((c.slid.0 as u32) as u64) << 32) | (c.slid.1 as u32) as u64);
                }
            }
            Op::Pop => h.u(17),
        }
    }

    /// Local bounds of what this op can touch (None for Push/Pop).
    pub fn bounds(&self) -> Option<Rect> {
        Some(match self {
            Op::Fill { rect, .. } => *rect,
            Op::Stroke { rect, width, .. } => rect.inset(-width / 2.0 - 1.0),
            Op::Path { bounds, stroke, .. } => bounds.inset(-stroke.unwrap_or(0.0) - 1.0),
            Op::Text { paragraph, at, width, .. } => {
                let pad = paragraph.style.size * paragraph.scale * 0.6;
                let w = paragraph.width.max(*width);
                Rect::new(at.x - pad, at.y - pad, w + 2.0 * pad, paragraph.height + 2.0 * pad)
            }
            Op::Image { rect, .. } => *rect,
            Op::Shadow { .. } => return None,
            Op::Push(_) | Op::Pop => return None,
        })
    }
}

/// Maps a local rect through [t] (axis-aligned bounding box).
pub fn map_rect(t: &Transform, r: &Rect) -> Rect {
    let pts = [(r.x, r.y), (r.right(), r.y), (r.x, r.bottom()), (r.right(), r.bottom())];
    let mut l = f32::INFINITY;
    let mut tp = f32::INFINITY;
    let mut rr = f32::NEG_INFINITY;
    let mut b = f32::NEG_INFINITY;
    for (x, y) in pts {
        let px = t.sx * x + t.kx * y + t.tx;
        let py = t.ky * x + t.sy * y + t.ty;
        l = l.min(px);
        tp = tp.min(py);
        rr = rr.max(px);
        b = b.max(py);
    }
    Rect::from_ltrb(l, tp, rr, b)
}

/// Whether [t] only translates (by any amount).
pub fn is_translate(t: &Transform) -> bool {
    t.sx == 1.0 && t.sy == 1.0 && t.kx == 0.0 && t.ky == 0.0
}

pub fn irect_of(r: &Rect) -> IRect {
    r.round_out()
}
