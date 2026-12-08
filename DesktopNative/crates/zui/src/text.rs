//! Text: Geist (the variable font, weights through its `wght` axis) shaped by cosmic-text,
//! laid out the way Compose Desktop's Skia paragraphs are, and drawn from a glyph cache.
//!
//! Line metrics (Compose Desktop, LineHeightStyle.Default = Proportional + Trim.Both, which it
//! maps to Skia's HeightMode.DISABLE_ALL): lines are [TextStyle::line_height] apart, but the
//! first line keeps the font's own ascent and the last line the font's own descent. So a
//! single line is as tall as the font (ascent + descent), not the line height.
//!
//! System fonts (for characters Geist lacks) are loaded on a background thread after the first
//! frame ([load_system_fonts]); until then everything is Geist.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::mpsc;

use cosmic_text::{
    Attrs, Buffer, CacheKey, Ellipsize, EllipsizeHeightLimit, Family, FontFeatures, FontSystem, LayoutGlyph, Metrics, Shaping, SwashCache, SwashContent,
    Weight, Wrap, fontdb,
};

use crate::color::Color;
use crate::geom::IRect;

pub const FAMILY: &str = "Geist";

/// A text style (Compose's TextStyle, the parts Zotify uses). Sizes in sp (= dp).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextStyle {
    pub size: f32,
    pub line_height: f32,
    pub weight: u16,
    /// Letter spacing in em.
    pub tracking: f32,
    /// Tabular figures (`tnum`).
    pub tnum: bool,
}

impl TextStyle {
    pub const fn new(size: f32, line_height: f32, weight: u16, tracking: f32) -> TextStyle {
        TextStyle { size, line_height, weight, tracking, tnum: false }
    }

    pub const fn tabular(mut self) -> TextStyle {
        self.tnum = true;
        self
    }

    pub const fn weight(mut self, weight: u16) -> TextStyle {
        self.weight = weight;
        self
    }

    pub const fn size(mut self, size: f32) -> TextStyle {
        self.size = size;
        self
    }

    fn key(&self, scale: f32) -> [u32; 6] {
        [(self.size * scale).to_bits(), (self.line_height * scale).to_bits(), self.weight as u32, self.tracking.to_bits(), self.tnum as u32, 0]
    }
}

/// How text that doesn't fit ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Overflow {
    Clip,
    Ellipsis,
}

/// One laid-out line: where its baseline is and its glyphs (x relative to the line's start).
#[derive(Clone)]
pub struct Line {
    pub baseline: f32,
    pub width: f32,
    pub glyphs: Vec<LayoutGlyph>,
    /// Byte range of the text on this line.
    pub start: usize,
    pub end: usize,
    /// Where this line's paragraph line (between newlines) starts: glyph byte offsets are
    /// relative to it.
    pub offset: usize,
}

/// Text laid out at a given width, in px.
pub struct Paragraph {
    pub text: String,
    pub lines: Vec<Line>,
    /// The widest line (unrounded).
    pub width: f32,
    pub height: f32,
    /// Lines were cut off, or the text was ellipsized.
    pub overflowed: bool,
    pub first_baseline: f32,
    pub last_baseline: f32,
    pub style: TextStyle,
    pub scale: f32,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct LayoutKey {
    text: String,
    style: [u32; 6],
    max_width: Option<u32>,
    max_lines: usize,
    overflow: Overflow,
    soft_wrap: bool,
    generation: u32,
}

struct Engine {
    fonts: FontSystem,
    swash: SwashCache,
    layouts: HashMap<LayoutKey, Rc<Paragraph>>,
    /// Layouts used since the last trim (kept); the rest are dropped then.
    used: std::collections::HashSet<LayoutKey>,
    glyphs: HashMap<CacheKey, Option<Rc<GlyphImage>>>,
    glyph_bytes: usize,
    /// Bumped when system fonts arrive: everything is laid out again.
    generation: u32,
    pending_fonts: Option<mpsc::Receiver<fontdb::Database>>,
    geist: &'static [u8],
}

/// A rasterised glyph: an alpha mask (or premultiplied colour for emoji) and where it sits
/// relative to the glyph's pen position.
pub struct GlyphImage {
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
    pub colored: bool,
}

thread_local! {
    static ENGINE: RefCell<Option<Engine>> = const { RefCell::new(None) };
}

const GLYPH_BUDGET: usize = 4 * 1024 * 1024;

/// Sets up text with the bundled font (call once, before any text is used).
pub fn init(geist: &'static [u8]) {
    let mut db = fontdb::Database::new();
    db.load_font_data(geist.to_vec());
    db.set_sans_serif_family(FAMILY);
    let locale = std::env::var("LANG")
        .ok()
        .and_then(|l| l.split('.').next().map(|s| s.replace('_', "-")))
        .filter(|l| !l.is_empty() && l != "C" && l != "POSIX")
        .unwrap_or_else(|| "en-US".to_string());
    let fonts = FontSystem::new_with_locale_and_db(locale, db);
    ENGINE.with(|e| {
        *e.borrow_mut() = Some(Engine {
            fonts,
            swash: SwashCache::new(),
            layouts: HashMap::new(),
            used: Default::default(),
            glyphs: HashMap::new(),
            glyph_bytes: 0,
            generation: 0,
            pending_fonts: None,
            geist,
        })
    });
}

/// Starts loading the system's fonts on a background thread (for characters Geist lacks).
/// [arrived] runs on that thread when they're ready; then call [take_system_fonts] on the
/// main thread.
pub fn load_system_fonts(arrived: impl FnOnce() + Send + 'static) {
    let (sender, receiver) = mpsc::channel();
    ENGINE.with(|e| {
        if let Some(engine) = e.borrow_mut().as_mut() {
            engine.pending_fonts = Some(receiver);
        }
    });
    let _ = std::thread::Builder::new().name("fonts".into()).spawn(move || {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        let _ = sender.send(db);
        arrived();
    });
}

/// Puts the system fonts in place once loaded. Returns true if text must be laid out again.
pub fn take_system_fonts() -> bool {
    ENGINE.with(|e| {
        let mut guard = e.borrow_mut();
        let Some(engine) = guard.as_mut() else {
            return false;
        };
        let Some(receiver) = &engine.pending_fonts else {
            return false;
        };
        let Ok(mut db) = receiver.try_recv() else {
            return false;
        };
        engine.pending_fonts = None;
        db.load_font_data(engine.geist.to_vec());
        db.set_sans_serif_family(FAMILY);
        *engine.fonts.db_mut() = db;
        engine.generation += 1;
        engine.layouts.clear();
        engine.glyphs.clear();
        engine.glyph_bytes = 0;
        true
    })
}

/// Drops layouts not used since the last call (once per frame) and, past the budget, glyphs.
pub fn trim() {
    ENGINE.with(|e| {
        let mut guard = e.borrow_mut();
        let Some(engine) = guard.as_mut() else { return };
        let used = std::mem::take(&mut engine.used);
        if engine.layouts.len() > used.len() + 256 {
            engine.layouts.retain(|k, _| used.contains(k));
        }
        if engine.glyph_bytes > GLYPH_BUDGET {
            engine.glyphs.clear();
            engine.glyph_bytes = 0;
        }
    });
}

/// Frees every cache (the window closed).
pub fn release_caches() {
    ENGINE.with(|e| {
        if let Some(engine) = e.borrow_mut().as_mut() {
            engine.layouts = HashMap::new();
            engine.used = Default::default();
            engine.glyphs = HashMap::new();
            engine.glyph_bytes = 0;
            engine.swash = SwashCache::new();
        }
    });
}

/// Lays out [text]. [max_width] in px (None: one line per paragraph, as wide as it needs);
/// [scale] converts sp to px.
pub fn layout(text: &str, style: &TextStyle, scale: f32, max_width: Option<f32>, max_lines: usize, overflow: Overflow, soft_wrap: bool) -> Rc<Paragraph> {
    ENGINE.with(|e| {
        let mut guard = e.borrow_mut();
        let engine = guard.as_mut().expect("text::init runs first");
        let key = LayoutKey {
            text: text.to_string(),
            style: style.key(scale),
            max_width: max_width.map(|w| w.to_bits()),
            max_lines,
            overflow,
            soft_wrap,
            generation: engine.generation,
        };
        if let Some(found) = engine.layouts.get(&key) {
            let found = found.clone();
            engine.used.insert(key);
            return found;
        }
        let paragraph = Rc::new(shape(engine, text, style, scale, max_width, max_lines, overflow, soft_wrap));
        engine.used.insert(key.clone());
        engine.layouts.insert(key, paragraph.clone());
        paragraph
    })
}

#[allow(clippy::too_many_arguments)]
fn shape(
    engine: &mut Engine,
    text: &str,
    style: &TextStyle,
    scale: f32,
    max_width: Option<f32>,
    max_lines: usize,
    overflow: Overflow,
    soft_wrap: bool,
) -> Paragraph {
    let font_px = style.size * scale;
    let line_px = style.line_height * scale;
    let mut buffer = Buffer::new(&mut engine.fonts, Metrics::new(font_px, line_px));
    let wrap = if soft_wrap && max_width.is_some() { Wrap::WordOrGlyph } else { Wrap::None };
    buffer.set_wrap(wrap);
    let ellipsize = match (overflow, max_width) {
        (Overflow::Ellipsis, Some(_)) => Ellipsize::End(EllipsizeHeightLimit::Lines(max_lines.max(1))),
        _ => Ellipsize::None,
    };
    buffer.set_ellipsize(ellipsize);
    buffer.set_size(max_width, None);
    let mut features = FontFeatures::new();
    if style.tnum {
        features.enable(cosmic_text::FeatureTag::new(b"tnum"));
    }
    let attrs = Attrs::new().family(Family::Name(FAMILY)).weight(Weight(style.weight)).letter_spacing(style.tracking).font_features(features);
    buffer.set_text(text, &attrs, Shaping::Advanced, None);
    buffer.shape_until_scroll(&mut engine.fonts, false);

    // The font's own ascent and descent (Geist's hhea: 1.005 and 0.295 em).
    let (ascent, descent) = (1.005 * font_px, 0.295 * font_px);
    let mut lines = Vec::new();
    let mut overflowed = false;
    for run in buffer.layout_runs() {
        if lines.len() >= max_lines.max(1) {
            overflowed = true;
            break;
        }
        let (start, end) = match (run.glyphs.first(), run.glyphs.last()) {
            (Some(first), Some(last)) => (first.start.min(last.start), first.end.max(last.end)),
            _ => (0, 0),
        };
        // Byte offsets in a run are within its own text line: make them absolute.
        let line_offset = line_start_offset(text, run.line_i);
        lines.push(Line {
            baseline: 0.0,
            width: run.line_w,
            glyphs: run.glyphs.to_vec(),
            start: line_offset + start,
            end: line_offset + end,
            offset: line_offset,
        });
    }
    if lines.is_empty() {
        lines.push(Line { baseline: 0.0, width: 0.0, glyphs: Vec::new(), start: 0, end: 0, offset: 0 });
    }
    if overflow == Overflow::Ellipsis && text_was_ellipsized(&lines, text) {
        overflowed = true;
    }
    let first_ascent = ascent;
    let step = if line_px > font_px { line_px } else { ascent + descent };
    for (i, line) in lines.iter_mut().enumerate() {
        line.baseline = first_ascent + i as f32 * step;
    }
    let count = lines.len();
    let height = first_ascent + (count - 1) as f32 * step + descent;
    let width = lines.iter().map(|l| l.width).fold(0.0, f32::max);
    let first_baseline = lines[0].baseline;
    let last_baseline = lines[count - 1].baseline;
    Paragraph { text: text.to_string(), lines, width, height, overflowed, first_baseline, last_baseline, style: *style, scale }
}

impl std::fmt::Debug for Paragraph {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Paragraph({:?}, {}x{})", self.text, self.width, self.height)
    }
}

fn line_start_offset(text: &str, line_i: usize) -> usize {
    if line_i == 0 {
        return 0;
    }
    let mut seen = 0;
    for (i, b) in text.bytes().enumerate() {
        if b == b'\n' {
            seen += 1;
            if seen == line_i {
                return i + 1;
            }
        }
    }
    text.len()
}

fn text_was_ellipsized(lines: &[Line], text: &str) -> bool {
    let shown: usize = lines.iter().map(|l| l.end.saturating_sub(l.start)).sum();
    shown < text.trim_end().len()
}

/// Draws [paragraph] with its top-left at (x, y) px of [pixmap], from cached glyph images,
/// clipped to [clip] (pixmap px).
#[allow(clippy::too_many_arguments)]
pub fn draw_glyphs(pixmap: &mut tiny_skia::Pixmap, paragraph: &Paragraph, x: f32, y: f32, color: Color, clip: IRect, align: f32, width: f32) {
    if color.is_transparent() {
        return;
    }
    let bounds = IRect::new(0, 0, pixmap.width() as i32, pixmap.height() as i32).intersect(&clip);
    if bounds.is_empty() {
        return;
    }
    ENGINE.with(|e| {
        let mut guard = e.borrow_mut();
        let Some(engine) = guard.as_mut() else { return };
        for line in &paragraph.lines {
            let lx = x + ((width - line.width) * align).max(0.0);
            for glyph in &line.glyphs {
                let physical = glyph.physical((lx, y + line.baseline), 1.0);
                if let Some(image) = glyph_image(engine, physical.cache_key) {
                    blit(pixmap, &image, physical.x + image.left, physical.y - image.top, color, bounds);
                }
            }
        }
    });
}

/// Draws [paragraph] through [transform] (scaled text) as filled glyph outlines.
#[allow(clippy::too_many_arguments)]
pub fn draw_outlines(
    pixmap: &mut tiny_skia::Pixmap,
    paragraph: &Paragraph,
    x: f32,
    y: f32,
    color: Color,
    transform: tiny_skia::Transform,
    align: f32,
    width: f32,
) {
    if color.is_transparent() {
        return;
    }
    ENGINE.with(|e| {
        let mut guard = e.borrow_mut();
        let Some(engine) = guard.as_mut() else { return };
        let mut paint = tiny_skia::Paint { anti_alias: true, ..Default::default() };
        paint.set_color(color.to_skia());
        for line in &paragraph.lines {
            let lx = x + ((width - line.width) * align).max(0.0);
            for glyph in &line.glyphs {
                // Unbinned position: the outline is placed exactly.
                let gx = lx + glyph.x + glyph.font_size * glyph.x_offset;
                let gy = y + line.baseline + glyph.y - glyph.font_size * glyph.y_offset;
                let (key, _, _) = CacheKey::new(glyph.font_id, glyph.glyph_id, glyph.font_size, (0.0, 0.0), glyph.font_weight, glyph.cache_key_flags);
                let Some(commands) = engine.swash.get_outline_commands(&mut engine.fonts, key) else {
                    continue;
                };
                let mut builder = tiny_skia::PathBuilder::new();
                for command in commands {
                    use cosmic_text::Command;
                    match *command {
                        Command::MoveTo(p) => builder.move_to(p.x, -p.y),
                        Command::LineTo(p) => builder.line_to(p.x, -p.y),
                        Command::QuadTo(c, p) => builder.quad_to(c.x, -c.y, p.x, -p.y),
                        Command::CurveTo(c1, c2, p) => builder.cubic_to(c1.x, -c1.y, c2.x, -c2.y, p.x, -p.y),
                        Command::Close => builder.close(),
                    }
                }
                if let Some(path) = builder.finish() {
                    let t = transform.pre_translate(gx, gy);
                    pixmap.fill_path(&path, &paint, tiny_skia::FillRule::Winding, t, None);
                }
            }
        }
    });
}

/// Blends one glyph image (coverage, or premultiplied colour) into [pixmap] at (x, y).
fn blit(pixmap: &mut tiny_skia::Pixmap, image: &GlyphImage, x: i32, y: i32, color: Color, clip: IRect) {
    let area = IRect::new(x, y, image.width as i32, image.height as i32).intersect(&clip);
    if area.is_empty() {
        return;
    }
    let pw = pixmap.width() as usize;
    let data = pixmap.data_mut();
    let ca = color.a8() as u32;
    let (cr, cg, cb) = (div255(color.r8() as u32 * ca), div255(color.g8() as u32 * ca), div255(color.b8() as u32 * ca));
    let iw = image.width as usize;
    for row in area.y..area.bottom() {
        let sy = (row - y) as usize;
        for col in area.x..area.right() {
            let sx = (col - x) as usize;
            let d = (row as usize * pw + col as usize) * 4;
            if image.colored {
                let s = (sy * iw + sx) * 4;
                let sa = div255(image.data[s + 3] as u32 * ca);
                if sa == 0 {
                    continue;
                }
                let inv = 255 - sa;
                for c in 0..3 {
                    let src = div255(image.data[s + c] as u32 * ca);
                    data[d + c] = (src + div255(data[d + c] as u32 * inv)).min(255) as u8;
                }
                data[d + 3] = (sa + div255(data[d + 3] as u32 * inv)).min(255) as u8;
            } else {
                let cov = image.data[sy * iw + sx] as u32;
                if cov == 0 {
                    continue;
                }
                let sa = div255(cov * ca);
                let inv = 255 - sa;
                data[d] = (div255(cov * cr) + div255(data[d] as u32 * inv)).min(255) as u8;
                data[d + 1] = (div255(cov * cg) + div255(data[d + 1] as u32 * inv)).min(255) as u8;
                data[d + 2] = (div255(cov * cb) + div255(data[d + 2] as u32 * inv)).min(255) as u8;
                data[d + 3] = (sa + div255(data[d + 3] as u32 * inv)).min(255) as u8;
            }
        }
    }
}

/// x / 255, rounded (x ≤ 255 × 255).
fn div255(x: u32) -> u32 {
    (x + 128 + ((x + 128) >> 8)) >> 8
}

fn glyph_image(engine: &mut Engine, key: CacheKey) -> Option<Rc<GlyphImage>> {
    if let Some(found) = engine.glyphs.get(&key) {
        return found.clone();
    }
    let image = engine.swash.get_image_uncached(&mut engine.fonts, key).and_then(|image| {
        let (data, colored) = match image.content {
            SwashContent::Mask => (image.data, false),
            SwashContent::SubpixelMask => {
                // Not asked for; keep the green channel as coverage.
                (image.data.chunks(4).map(|p| p.get(1).copied().unwrap_or(0)).collect(), false)
            }
            SwashContent::Color => {
                // RGBA straight → premultiplied.
                let mut data = image.data;
                for p in data.chunks_mut(4) {
                    if p.len() == 4 {
                        let a = p[3] as u32;
                        for c in &mut p[..3] {
                            *c = ((*c as u32 * a + 127) / 255) as u8;
                        }
                    }
                }
                (data, true)
            }
        };
        if image.placement.width == 0 || image.placement.height == 0 {
            return None;
        }
        Some(Rc::new(GlyphImage {
            left: image.placement.left,
            top: image.placement.top,
            width: image.placement.width,
            height: image.placement.height,
            data,
            colored,
        }))
    });
    engine.glyph_bytes += image.as_ref().map(|i| i.data.len() + 64).unwrap_or(16);
    engine.glyphs.insert(key, image.clone());
    image
}

/// The caret x (px from the line start) before the byte at [index] on [line].
pub fn caret_x(line: &Line, index: usize) -> f32 {
    for glyph in &line.glyphs {
        let start = line.offset + glyph.start;
        let end = line.offset + glyph.end;
        if index <= start {
            return glyph.x;
        }
        if index < end {
            // Inside a cluster: proportionally.
            let fraction = (index - start) as f32 / (end - start).max(1) as f32;
            return glyph.x + glyph.w * fraction;
        }
    }
    line.width
}

/// The byte index closest to [x] px on [line] (for clicks in a text field).
pub fn index_at(line: &Line, x: f32) -> usize {
    for glyph in &line.glyphs {
        if x < glyph.x + glyph.w / 2.0 {
            return line.offset + glyph.start;
        }
    }
    line.end
}

#[cfg(test)]
mod tests {
    use super::*;

    static GEIST: &[u8] = include_bytes!("../../../assets/font/geist.ttf");

    #[test]
    fn one_line_is_as_tall_as_the_font() {
        init(GEIST);
        let style = TextStyle::new(28.0, 34.0, 700, -0.03);
        let p = layout("Home", &style, 1.0, None, 1, Overflow::Clip, true);
        assert_eq!(p.lines.len(), 1);
        assert!((p.height - 28.0 * 1.3).abs() < 0.01, "{}", p.height);
        assert!((p.first_baseline - 28.0 * 1.005).abs() < 0.01);
        assert!(p.width > 40.0 && p.width < 100.0, "{}", p.width);
    }

    #[test]
    fn wraps_and_ellipsizes() {
        init(GEIST);
        let style = TextStyle::new(14.0, 20.0, 400, 0.0);
        let text = "A rather long title that will not fit on one line at all";
        let two = layout(text, &style, 1.0, Some(150.0), 2, Overflow::Ellipsis, true);
        assert_eq!(two.lines.len(), 2);
        assert!(two.overflowed);
        // Second line is 20 px below the first.
        assert!((two.lines[1].baseline - two.lines[0].baseline - 20.0).abs() < 0.01);
        let one = layout(text, &style, 1.0, Some(150.0), 1, Overflow::Ellipsis, false);
        assert_eq!(one.lines.len(), 1);
        assert!(one.width <= 150.0 + 0.5, "{}", one.width);
        let shown: String = one.lines[0].glyphs.iter().map(|g| g.glyph_id.to_string()).collect();
        assert!(!shown.is_empty());
    }

    #[test]
    fn tabular_digits_are_equal_width() {
        init(GEIST);
        let style = TextStyle::new(13.0, 16.0, 500, 0.0).tabular();
        let a = layout("1:11", &style, 1.0, None, 1, Overflow::Clip, false);
        let b = layout("0:00", &style, 1.0, None, 1, Overflow::Clip, false);
        assert!((a.width - b.width).abs() < 0.01, "{} vs {}", a.width, b.width);
    }
}
