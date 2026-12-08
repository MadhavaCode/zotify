//! List rows and tiles (SongRow.kt, MediaRows.kt).

use std::rc::Rc;

use zotify_core::data::models::{Album, Song};
use zotify_core::data::urls::cover_size;
use zui::Color;
use zui::anim::Anim;
use zui::color::lerp;
use zui::geom::Point;
use zui::modifier::{Align, Arrangement, Modifier};
use zui::paint::{Brush, Shape};
use zui::text::{Overflow, TextStyle};
use zui::tree::{TextAlign, TextSpec};
use zui::ui::{State, Ui};

use super::accent::{SONG_CHANGE_MS, accent, hsl};
use super::buttons::{IconButton, hover_light, icon_circle_button};
use super::chrome::SCREEN_GUTTER;
use super::cover_art::{CoverOptions, cover_art};
use super::pointer::remember_anchor;
use super::pressable::{pressable, pressable_with};
use crate::assets::Icon;
use crate::ui::images::Images;
use crate::ui::theme::{colors, motion, typography};

/// True when the page is wide enough for song lists to show the album too (LocalWideLists).
#[derive(Clone, Copy)]
pub struct WideLists(pub bool);

/// A one-line ellipsized text with options.
#[track_caller]
pub fn text_one(ui: &mut Ui, text: &str, style: TextStyle, color: Color, align: TextAlign, modifier: Modifier) {
    ui.text_spec(
        TextSpec { text: Rc::from(text), style, color, max_lines: 1, overflow: Overflow::Ellipsis, soft_wrap: true, align, auto_size: None },
        modifier,
    );
}

/// The row highlight: lights at once on hover/press, fades gently after.
#[track_caller]
fn row_highlight(ui: &mut Ui, pressed: bool, hovered: bool) -> Color {
    let target = if pressed {
        Color::WHITE.with_alpha(0.07)
    } else if hovered {
        Color::WHITE.with_alpha(0.04)
    } else {
        Color::TRANSPARENT
    };
    ui.animate_color(target, if pressed || hovered { motion::fade_in(60, 0) } else { motion::fade_in(280, 0) })
}

#[track_caller]
fn hover_state(ui: &mut Ui) -> (State<bool>, Modifier) {
    let hovered = ui.state(|| false);
    let cell = ui.remember(|| std::cell::Cell::new(false));
    let h = hovered.clone();
    (hovered, Modifier::new().hoverable(&cell, move |on| h.set(on)))
}

/// One song in a list: cover (or track [number]), title, artist, (wide) album, length, and ⋯.
/// The playing song's title is in the accent; a row that becomes the playing one (clicked, or
/// skipped to) flushes with the accent for a moment. Right-click or ⋯ opens its menu ([on_more] gets
/// where, in the window).
#[track_caller]
#[allow(clippy::too_many_arguments)]
pub fn song_row(
    ui: &mut Ui,
    images: &Rc<Images>,
    song: &Song,
    is_current: bool,
    modifier: Modifier,
    number: Option<i32>,
    on_click: impl Fn() + 'static,
    on_more: Option<Rc<dyn Fn(Option<Point>)>>,
) {
    let accent = accent(ui);
    let pressed = ui.state(|| false);
    let (hovered, hover) = hover_state(ui);
    let highlight = row_highlight(ui, pressed.get(), hovered.get());
    let current = ui.animate_float(if is_current { 1.0 } else { 0.0 }, zui::anim::Spec::tween(SONG_CHANGE_MS, 0, motion::fast_out_slow_in()));
    let flush = now_playing_flush(ui, is_current);
    let title_color = lerp(colors::TEXT_PRIMARY, accent, current);
    let wide = ui.local::<WideLists>().map(|w| w.0).unwrap_or(false);
    let more = remember_anchor(ui);

    let mut m = modifier.fill_max_width().padding_h(8.0);
    if let Some(f) = &on_more {
        let f = f.clone();
        m = m.on_secondary_press(move |at| f(Some(at)));
    }
    let m = m.then(hover);
    let f = flush.clone();
    let m = pressable_with(ui, m, true, 0.992, Some(&pressed), move || {
        start_flush(&f);
        on_click();
    });
    let m = m
        .clip(Shape::rounded(14.0))
        .background(highlight)
        .draw_behind(move |d| {
            let t = flush.value();
            if t > 0.0 {
                d.rect(accent.with_alpha(0.16 * t), zui::geom::Rect::new(0.0, 0.0, d.size.0, d.size.1));
            }
        })
        .padding_hv(16.0, 10.0);
    let images = images.clone();
    let song = song.clone();
    ui.row(m, Arrangement::Start, Align::CENTER, move |ui| {
        match number {
            Some(n) => {
                ui.boxed(Modifier::new().width(30.0), Align::CENTER, |ui| {
                    ui.text(n.to_string(), typography::BODY_MEDIUM.tabular(), lerp(colors::TEXT_TERTIARY, accent, current), Modifier::new());
                });
            }
            None => cover_art(ui, &images, song.cover_art_id.as_deref(), CoverOptions::new(50.0), Modifier::new()),
        }
        ui.spacer(Modifier::new().width(14.0));
        ui.column(Modifier::new().weight(1.0), Arrangement::Start, Align::TOP_START, |ui| {
            ui.text_line(song.title.as_str(), typography::TITLE_MEDIUM, title_color, Modifier::new());
            ui.spacer(Modifier::new().height(2.0));
            ui.text_line(song.artist.as_str(), typography::BODY_SMALL, colors::TEXT_SECONDARY, Modifier::new());
        });
        // The album gets its own column when there's room (an album's own page has no need).
        if wide && number.is_none() {
            ui.spacer(Modifier::new().width(16.0));
            ui.text_line(song.album.as_str(), typography::BODY_SMALL, colors::TEXT_SECONDARY, Modifier::new().weight(0.8));
        }
        ui.spacer(Modifier::new().width(12.0));
        text_one(
            ui,
            &format_duration(song.duration_seconds),
            typography::BODY_SMALL.tabular(),
            colors::TEXT_TERTIARY,
            TextAlign::End,
            if wide { Modifier::new().width(56.0) } else { Modifier::new() },
        );
        if let Some(f) = on_more {
            let anchor = more.clone();
            icon_circle_button(
                ui,
                IconButton::new(Icon::MoreHoriz).tint(colors::TEXT_SECONDARY).size(40.0, 22.0),
                more.modifier(Modifier::new().padding_start(4.0).offset(8.0, 0.0)),
                move || f(anchor.bottom_end()),
            );
        }
    });
}

/// 1 → 0 once, when [is_current] turns on while the row is showing (not when it first shows
/// already playing), or when the row is clicked; read while drawing.
#[track_caller]
fn now_playing_flush(ui: &mut Ui, is_current: bool) -> Rc<Anim> {
    let flush: Rc<Anim> = ui.remember(|| Anim::new(0.0));
    let was: Rc<std::cell::Cell<bool>> = ui.remember(|| std::cell::Cell::new(is_current));
    if was.get() != is_current {
        was.set(is_current);
        if is_current {
            let f = flush.clone();
            ui.side_effect(move || start_flush(&f));
        }
    }
    flush
}

fn start_flush(flush: &Rc<Anim>) {
    flush.snap_to(1.0);
    let f = flush.clone();
    zrt::rt::spawn(async move {
        f.animate_to(0.0, zui::anim::Spec::tween(900, 120, motion::emphasized_decelerate())).await;
    });
}

/// A list row's ground: full width, lit under the pointer and while pressed, with the press.
#[track_caller]
pub fn row_surface(ui: &mut Ui, modifier: Modifier, on_click: impl Fn() + 'static) -> Modifier {
    let pressed = ui.state(|| false);
    let (hovered, hover) = hover_state(ui);
    let highlight = row_highlight(ui, pressed.get(), hovered.get());
    let m = modifier.fill_max_width().padding_h(8.0).then(hover);
    let m = pressable_with(ui, m, true, 0.985, Some(&pressed), on_click);
    m.clip(Shape::rounded(14.0)).background(highlight).padding_hv(16.0, 10.0)
}

/// A list row with art, a title and a line below: playlists and artists.
pub struct MediaRowOptions {
    pub round: bool,
    pub placeholder: Icon,
    pub cover_version: Option<String>,
}

impl Default for MediaRowOptions {
    fn default() -> Self {
        MediaRowOptions { round: false, placeholder: Icon::MusicNote, cover_version: None }
    }
}

#[track_caller]
#[allow(clippy::too_many_arguments)]
pub fn media_row(
    ui: &mut Ui,
    images: &Rc<Images>,
    cover_art_id: Option<&str>,
    title: &str,
    subtitle: &str,
    options: MediaRowOptions,
    modifier: Modifier,
    art: Option<&dyn Fn(&mut Ui)>,
    on_click: impl Fn() + 'static,
) {
    let m = row_surface(ui, modifier, on_click);
    let cover = cover_art_id.map(str::to_string);
    ui.row(m, Arrangement::Start, Align::CENTER, |ui| {
        match art {
            Some(art) => art(ui),
            None => cover_art(
                ui,
                images,
                cover.as_deref(),
                CoverOptions::new(60.0).corner(if options.round { 30.0 } else { 8.0 }).placeholder(options.placeholder).version(options.cover_version.clone()),
                Modifier::new(),
            ),
        }
        ui.spacer(Modifier::new().width(14.0));
        ui.column(Modifier::new().weight(1.0), Arrangement::Start, Align::TOP_START, |ui| {
            ui.text_line(title, typography::TITLE_MEDIUM, colors::TEXT_PRIMARY, Modifier::new());
            ui.spacer(Modifier::new().height(3.0));
            ui.row(Modifier::new(), Arrangement::Start, Align::CENTER, |ui| {
                ui.text_line(subtitle, typography::BODY_SMALL, colors::TEXT_SECONDARY, Modifier::new());
            });
        });
    });
}

/// An album as a square cover with its name and artist (or year) below. Under the pointer the
/// cover leans in a little.
#[track_caller]
pub fn album_tile(ui: &mut Ui, images: &Rc<Images>, album: &Album, show_year: bool, modifier: Modifier, on_click: impl Fn() + 'static) {
    let zoom = hover_zoom(ui);
    let m = pressable(ui, modifier.then(zoom.1), true, 0.96, on_click);
    ui.column(m, Arrangement::Start, Align::TOP_START, |ui| {
        cover_art(
            ui,
            images,
            album.cover_art_id.as_deref(),
            CoverOptions::by_modifier().corner(10.0).pixels(cover_size::LARGE).placeholder(Icon::Album).zoom(zoom.0),
            Modifier::new().fill_max_width().aspect_ratio(1.0),
        );
        ui.spacer(Modifier::new().height(10.0));
        ui.text_line(album.name.as_str(), typography::TITLE_SMALL, colors::TEXT_PRIMARY, Modifier::new());
        ui.spacer(Modifier::new().height(2.0));
        let line = if show_year {
            let mut parts = Vec::new();
            if let Some(y) = album.year {
                parts.push(y.to_string());
            }
            parts.push(song_count(album.song_count));
            parts.join(" · ")
        } else {
            album.artist.clone()
        };
        ui.text_line(line, typography::BODY_SMALL, colors::TEXT_SECONDARY, Modifier::new());
    });
}

/// A picture that leans in (scales up a touch) while the pointer is over it, eased with the
/// settle spring; read while drawing, so nothing is laid out again.
#[track_caller]
pub fn hover_zoom(ui: &mut Ui) -> (Rc<Anim>, Modifier) {
    let zoom: Rc<Anim> = ui.remember(|| Anim::new(1.0));
    let cell = ui.remember(|| std::cell::Cell::new(false));
    let z = zoom.clone();
    let m = Modifier::new().hoverable(&cell, move |on| {
        let z = z.clone();
        zrt::rt::spawn(async move {
            z.animate_to(if on { 1.045 } else { 1.0 }, motion::settle()).await;
        });
    });
    (zoom, m)
}

/// A genre as a colored card; each genre always gets the same color.
#[track_caller]
pub fn genre_card(ui: &mut Ui, name: &str, songs: i32, modifier: Modifier, on_click: impl Fn() + 'static) {
    let (hover, hover_mod) = hover_light(ui, true);
    let color = lerp(genre_color(name), Color::WHITE, 0.08 * hover);
    let shape = Shape::rounded(14.0);
    let m = pressable(ui, modifier.height(100.0).then(hover_mod), true, 0.96, on_click);
    let m = m
        .clip(shape)
        .draw_behind(move |d| {
            let (w, h) = d.size;
            let brush = Brush::Linear { colors: vec![color, lerp(color, Color::BLACK, 0.45)], stops: None, start: Point::ZERO, end: Point::new(w, h) };
            d.rect_brush(&brush, zui::geom::Rect::new(0.0, 0.0, w, h), zui::paint::Blend::SrcOver);
        })
        .border(1.0, colors::HAIRLINE, shape)
        .padding(14.0);
    let name = name.to_string();
    ui.boxed(m, Align::TOP_START, move |ui| {
        ui.text_spec(
            TextSpec {
                text: Rc::from(name.as_str()),
                style: typography::TITLE_LARGE.weight(700),
                color: Color::WHITE,
                max_lines: 2,
                overflow: Overflow::Ellipsis,
                soft_wrap: true,
                align: TextAlign::Start,
                auto_size: None,
            },
            Modifier::new().align(Align::TOP_START),
        );
        ui.text(song_count(songs), typography::BODY_SMALL, Color::WHITE.with_alpha(0.78), Modifier::new().align(Align::BOTTOM_START));
    });
}

/// Java's String.hashCode.
fn java_hash(s: &str) -> i32 {
    let mut h: i32 = 0;
    for unit in s.encode_utf16() {
        h = h.wrapping_mul(31).wrapping_add(unit as i32);
    }
    h
}

/// A stable, rich color for a genre name.
pub fn genre_color(name: &str) -> Color {
    let hue = ((java_hash(&name.to_lowercase()) as i64 & 0xFFFF_FFFF) % 360) as f32;
    hsl(hue, 0.58, 0.42)
}

/// A pill-shaped filter, white when selected.
#[track_caller]
pub fn filter_pill(ui: &mut Ui, text: &str, selected: bool, modifier: Modifier, on_click: impl Fn() + 'static) {
    let spec = zui::anim::Spec::tween(200, 0, zui::anim::fast_out_slow_in());
    let container = ui.animate_color(if selected { colors::TEXT_PRIMARY } else { colors::SURFACE2 }, spec);
    let content = ui.animate_color(if selected { colors::BLACK } else { colors::TEXT_PRIMARY }, spec);
    let edge = ui.animate_color(if selected { Color::TRANSPARENT } else { colors::HAIRLINE }, spec);
    let (hover, hover_mod) = hover_light(ui, true);
    let container = lerp(container, content.with_alpha(container.alpha()), 0.08 * hover);
    let m = pressable(ui, modifier.height(36.0).then(hover_mod), true, 0.94, on_click);
    let m = m.clip(Shape::CIRCLE).background(container).border(1.0, edge, Shape::CIRCLE).padding_h(14.0);
    let text = text.to_string();
    ui.boxed(m, Align::CENTER, move |ui| {
        ui.text(text.as_str(), typography::LABEL_MEDIUM, content, Modifier::new());
    });
}

/// A heading inside a list, like "Albums".
#[track_caller]
pub fn section_title(ui: &mut Ui, text: &str, modifier: Modifier) {
    ui.text(text, typography::HEADLINE_SMALL, colors::TEXT_PRIMARY, modifier.padding4(SCREEN_GUTTER, 40.0, SCREEN_GUTTER, 16.0));
}

pub fn song_count(count: i32) -> String {
    if count == 1 { "1 song".to_string() } else { format!("{count} songs") }
}

/// "1 hr 5 min" or "42 min" for a total length.
pub fn total_duration(seconds: i32) -> Option<String> {
    if seconds <= 0 {
        return None;
    }
    let hours = seconds / 3600;
    let minutes = (seconds % 3600) / 60;
    Some(if hours > 0 && minutes > 0 {
        format!("{hours} hr {minutes} min")
    } else if hours > 0 {
        format!("{hours} hr")
    } else {
        format!("{} min", minutes.max(1))
    })
}

pub fn format_duration(seconds: i32) -> String {
    if seconds <= 0 {
        return String::new();
    }
    let (h, m, s) = (seconds / 3600, (seconds % 3600) / 60, seconds % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations() {
        assert_eq!(format_duration(0), "");
        assert_eq!(format_duration(65), "1:05");
        assert_eq!(format_duration(3725), "1:02:05");
        assert_eq!(total_duration(3900).as_deref(), Some("1 hr 5 min"));
        assert_eq!(total_duration(20).as_deref(), Some("1 min"));
        assert_eq!(total_duration(7200).as_deref(), Some("2 hr"));
    }

    #[test]
    fn java_string_hash() {
        assert_eq!(java_hash("rock"), 3506021);
        assert_eq!(java_hash(""), 0);
    }
}
