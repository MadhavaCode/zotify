//! Geometry: float rects and points for drawing, integer sizes and constraints for layout
//! (Compose lays out in whole pixels).

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

impl Point {
    pub const ZERO: Point = Point { x: 0.0, y: 0.0 };
    pub const fn new(x: f32, y: f32) -> Point {
        Point { x, y }
    }
}

impl std::ops::Add for Point {
    type Output = Point;
    fn add(self, o: Point) -> Point {
        Point::new(self.x + o.x, self.y + o.y)
    }
}

impl std::ops::Sub for Point {
    type Output = Point;
    fn sub(self, o: Point) -> Point {
        Point::new(self.x - o.x, self.y - o.y)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const ZERO: Rect = Rect { x: 0.0, y: 0.0, w: 0.0, h: 0.0 };

    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x, y, w, h }
    }

    pub fn from_ltrb(l: f32, t: f32, r: f32, b: f32) -> Rect {
        Rect::new(l, t, r - l, b - t)
    }

    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    pub fn center(&self) -> Point {
        Point::new(self.x + self.w / 2.0, self.y + self.h / 2.0)
    }
    pub fn is_empty(&self) -> bool {
        !(self.w > 0.0 && self.h > 0.0)
    }
    pub fn contains(&self, p: Point) -> bool {
        p.x >= self.x && p.y >= self.y && p.x < self.right() && p.y < self.bottom()
    }
    pub fn translate(&self, dx: f32, dy: f32) -> Rect {
        Rect::new(self.x + dx, self.y + dy, self.w, self.h)
    }
    pub fn inset(&self, d: f32) -> Rect {
        Rect::new(self.x + d, self.y + d, self.w - 2.0 * d, self.h - 2.0 * d)
    }
    pub fn intersect(&self, o: &Rect) -> Rect {
        let l = self.x.max(o.x);
        let t = self.y.max(o.y);
        let r = self.right().min(o.right());
        let b = self.bottom().min(o.bottom());
        if r <= l || b <= t { Rect::ZERO } else { Rect::from_ltrb(l, t, r, b) }
    }
    pub fn union(&self, o: &Rect) -> Rect {
        if self.is_empty() {
            return *o;
        }
        if o.is_empty() {
            return *self;
        }
        Rect::from_ltrb(self.x.min(o.x), self.y.min(o.y), self.right().max(o.right()), self.bottom().max(o.bottom()))
    }
    /// The smallest whole-pixel rect around this one.
    pub fn round_out(&self) -> IRect {
        let l = self.x.floor() as i32;
        let t = self.y.floor() as i32;
        let r = self.right().ceil() as i32;
        let b = self.bottom().ceil() as i32;
        IRect::new(l, t, (r - l).max(0), (b - t).max(0))
    }
    pub fn to_skia(&self) -> Option<tiny_skia::Rect> {
        tiny_skia::Rect::from_xywh(self.x, self.y, self.w, self.h)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct IRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl IRect {
    pub const ZERO: IRect = IRect { x: 0, y: 0, w: 0, h: 0 };
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> IRect {
        IRect { x, y, w, h }
    }
    pub fn right(&self) -> i32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> i32 {
        self.y + self.h
    }
    pub fn is_empty(&self) -> bool {
        self.w <= 0 || self.h <= 0
    }
    pub fn area(&self) -> i64 {
        if self.is_empty() { 0 } else { self.w as i64 * self.h as i64 }
    }
    pub fn intersect(&self, o: &IRect) -> IRect {
        let l = self.x.max(o.x);
        let t = self.y.max(o.y);
        let r = self.right().min(o.right());
        let b = self.bottom().min(o.bottom());
        if r <= l || b <= t { IRect::ZERO } else { IRect::new(l, t, r - l, b - t) }
    }
    pub fn intersects(&self, o: &IRect) -> bool {
        !self.intersect(o).is_empty()
    }
    pub fn union(&self, o: &IRect) -> IRect {
        if self.is_empty() {
            return *o;
        }
        if o.is_empty() {
            return *self;
        }
        let l = self.x.min(o.x);
        let t = self.y.min(o.y);
        let r = self.right().max(o.right());
        let b = self.bottom().max(o.bottom());
        IRect::new(l, t, r - l, b - t)
    }
    pub fn contains_rect(&self, o: &IRect) -> bool {
        o.is_empty() || (o.x >= self.x && o.y >= self.y && o.right() <= self.right() && o.bottom() <= self.bottom())
    }
    pub fn to_rect(&self) -> Rect {
        Rect::new(self.x as f32, self.y as f32, self.w as f32, self.h as f32)
    }
    pub fn outset(&self, d: i32) -> IRect {
        IRect::new(self.x - d, self.y - d, self.w + 2 * d, self.h + 2 * d)
    }
}

/// Compose's "infinity" for constraints.
pub const INF: i32 = i32::MAX;

/// Layout constraints in pixels (Compose's Constraints).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Constraints {
    pub min_w: i32,
    pub max_w: i32,
    pub min_h: i32,
    pub max_h: i32,
}

impl Constraints {
    pub fn new(min_w: i32, max_w: i32, min_h: i32, max_h: i32) -> Constraints {
        Constraints { min_w, max_w: max_w.max(min_w), min_h, max_h: max_h.max(min_h) }
    }
    pub fn fixed(w: i32, h: i32) -> Constraints {
        Constraints::new(w, w, h, h)
    }
    pub fn loose(max_w: i32, max_h: i32) -> Constraints {
        Constraints::new(0, max_w, 0, max_h)
    }
    pub fn has_bounded_width(&self) -> bool {
        self.max_w != INF
    }
    pub fn has_bounded_height(&self) -> bool {
        self.max_h != INF
    }
    pub fn has_fixed_width(&self) -> bool {
        self.max_w == self.min_w
    }
    pub fn has_fixed_height(&self) -> bool {
        self.max_h == self.min_h
    }
    pub fn constrain_w(&self, w: i32) -> i32 {
        w.clamp(self.min_w, self.max_w)
    }
    pub fn constrain_h(&self, h: i32) -> i32 {
        h.clamp(self.min_h, self.max_h)
    }
    pub fn constrain(&self, w: i32, h: i32) -> (i32, i32) {
        (self.constrain_w(w), self.constrain_h(h))
    }
    /// Constraints.offset(horizontal, vertical) (negative shrinks; never below 0).
    pub fn offset(&self, dw: i32, dh: i32) -> Constraints {
        let add = |v: i32, d: i32| if v == INF { INF } else { (v + d).max(0) };
        Constraints::new((self.min_w + dw).max(0), add(self.max_w, dw), (self.min_h + dh).max(0), add(self.max_h, dh))
    }
    /// Constraints.constrain(other): [other] limited to these.
    pub fn constrain_constraints(&self, o: &Constraints) -> Constraints {
        Constraints::new(
            o.min_w.clamp(self.min_w, self.max_w),
            o.max_w.clamp(self.min_w, self.max_w),
            o.min_h.clamp(self.min_h, self.max_h),
            o.max_h.clamp(self.min_h, self.max_h),
        )
    }
    pub fn loosen(&self) -> Constraints {
        Constraints::new(0, self.max_w, 0, self.max_h)
    }
}

/// Compose's roundToPx: x.5 rounds away from zero (Math.round for positives).
pub fn round_px(v: f32) -> i32 {
    if v.is_infinite() { INF } else { v.round() as i32 }
}
