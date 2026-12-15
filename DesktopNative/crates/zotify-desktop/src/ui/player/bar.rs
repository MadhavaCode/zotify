//! The player along the bottom of the window (PlayerBar.kt): what's playing (with its heart) on
//! the left, previous / play / next and the seek line in the middle, and on the right Zotify's
//! own volume (under the system's, which the volume keys change) and the Now playing panel's
//! switch.

use std::cell::Cell;
use std::rc::Rc;

use zotify_core::playback::state::PlayerState;
use zotify_core::playback::volume::VolumeLevel;
use zrt::rt;
use zui::Color;
use zui::anim::{Anim, Spec};
use zui::color::lerp;
use zui::geom::{Point, Rect};
use zui::input::{Button, Cursor, PointerKind};
use zui::modifier::{Align, Arrangement, Modifier};
use zui::paint::{Blend, Brush};
use zui::transition::{Change, ContentTransform, SizeTransform};
use zui::tree::TextAlign;
use zui::ui::{Ui, hash_key};

use crate::assets::Icon;
use crate::ui::components::accent::{accent, vividness};
use crate::ui::components::buttons::{IconButton, hover_light, icon_circle_button};
use crate::ui::components::cover_art::{CoverOptions, cover_art};
use crate::ui::components::pressable::pressable;
use crate::ui::components::rows::{format_duration, text_one};
use crate::ui::images::Images;
use crate::ui::theme::{colors, motion, typography};

/// The player bar's height.
pub const BAR_HEIGHT: f32 = 88.0;
/// Never redrawn more often than this, however long the song or wide the line.
const MIN_TICK_MS: i64 = 120;

pub struct BarActions {
    pub toggle_like: Rc<dyn Fn()>,
    pub play_pause: Rc<dyn Fn()>,
    pub next: Rc<dyn Fn()>,
    pub previous: Rc<dyn Fn()>,
    pub seek: Rc<dyn Fn(i64)>,
    pub toggle_panel: Rc<dyn Fn()>,
    pub open_song: Rc<dyn Fn()>,
    /// Makes what's heard (0–1) the first value; the second is the level to keep for unmuting
    /// if that's all the way down.
    pub set_volume: Rc<dyn Fn(f32, f32)>,
    pub toggle_mute: Rc<dyn Fn()>,
}

/// The cover's light: its centre (from the bar's left edge; the cover's middle) and reach.
pub const CORNER_GLOW_X: f32 = 16.0 + 28.0;
pub const CORNER_GLOW_REACH: f32 = 340.0;

/// The light the bar's cover gives off, round [center]. The bar and the sidebar above it both
/// draw it with the same centre, so it wraps the window's bottom-left corner as one light.
pub fn corner_glow(glow: Color, amount: f32, center: Point, reach: f32) -> Brush {
    let strength = 0.3 * (0.45 + 0.55 * vividness(glow)) * amount;
    Brush::radial(vec![glow.with_alpha(strength), glow.with_alpha(strength * 0.32), Color::TRANSPARENT], Some(center), reach)
}

#[track_caller]
#[allow(clippy::too_many_arguments)]
pub fn player_bar(
    ui: &mut Ui,
    images: &Rc<Images>,
    state: &PlayerState,
    liked: bool,
    panel_open: bool,
    volume: VolumeLevel,
    actions: &BarActions,
    modifier: Modifier,
) {
    let Some(song) = state.now_playing.clone() else {
        return;
    };
    let scale = ui.scale();
    // The cover's light spills softly across the bar's left side (and on up the sidebar).
    let glow = accent(ui);
    let m = modifier
        .fill_max_width()
        .height(BAR_HEIGHT)
        .background(colors::BLACK)
        .draw_behind(move |d| {
            let (w, h) = d.size;
            let center = Point::new(CORNER_GLOW_X * scale, h / 2.0);
            let reach = CORNER_GLOW_REACH * scale;
            d.rect_brush(&corner_glow(glow, 1.0, center, reach), Rect::new(0.0, 0.0, w.min(center.x + reach), h), Blend::SrcOver);
        })
        .padding_h(16.0);
    ui.row(m, Arrangement::Start, Align::CENTER, |ui| {
        // What's playing. A click on it shows Now playing.
        ui.row(Modifier::new().weight(1.0), Arrangement::Start, Align::CENTER, |ui| {
            let open = actions.open_song.clone();
            let m = pressable(ui, Modifier::new().weight_fill(1.0, false), true, 0.98, move || open());
            ui.row(m, Arrangement::Start, Align::CENTER, |ui| {
                let key = hash_key(&song.cover_art_id);
                let images = images.clone();
                ui.animated_content(
                    song.cover_art_id.clone(),
                    key,
                    |_, _| ContentTransform::new(Change::none().fade(motion::fade_in(220, 0)), Change::none().fade(motion::fade_out(160))),
                    Align::TOP_START,
                    Modifier::new(),
                    move |ui, cover| cover_art(ui, &images, cover.as_deref(), CoverOptions::new(56.0).corner(8.0), Modifier::new()),
                );
                ui.spacer(Modifier::new().width(14.0));
                // A new song's name rises in as the old one fades, with the cover.
                let key = hash_key(&song.song_id);
                let settle = motion::settle().with_threshold(1.0);
                ui.animated_content(
                    (song.title.clone(), song.artist.clone()),
                    key,
                    move |_, _| {
                        // The heart beside it glides to the new name's end.
                        ContentTransform::new(
                            Change::none().fade(motion::fade_in(240, 70)).slide_v(settle, |h| h / 3),
                            Change::none().fade(Spec::tween(110, 0, motion::fast_out_linear_in())).slide_v(settle, |h| -h / 4),
                        )
                        .using(Some(SizeTransform { clip: false, spec: settle }))
                    },
                    Align::CENTER_START,
                    Modifier::new().width_in(0.0, 280.0),
                    |ui, (title, artist)| {
                        ui.column(Modifier::new(), Arrangement::Start, Align::TOP_START, |ui| {
                            ui.text_line(title.as_str(), typography::TITLE_SMALL, colors::TEXT_PRIMARY, Modifier::new());
                            ui.spacer(Modifier::new().height(2.0));
                            ui.text_line(artist.as_str(), typography::BODY_SMALL, colors::TEXT_SECONDARY, Modifier::new());
                        });
                    },
                );
            });
            ui.spacer(Modifier::new().width(6.0));
            heart_button(ui, liked, 40.0, actions.toggle_like.clone());
        });

        // The controls and the seek line.
        ui.column(Modifier::new().weight(1.3).width_in(0.0, 640.0), Arrangement::Start, Align::TOP_CENTER, |ui| {
            ui.row(Modifier::new(), Arrangement::spaced_by(14.0), Align::CENTER, |ui| {
                skip_button(ui, Icon::SkipPrevious, -1.0, "Previous", actions.previous.clone());
                play_pause_button(ui, state.play_when_ready, actions.play_pause.clone());
                skip_button(ui, Icon::SkipNext, 1.0, "Next", actions.next.clone());
            });
            ui.spacer(Modifier::new().height(4.0));
            seek_line(ui, state, actions.seek.clone());
        });

        // Zotify's volume, then the Now playing panel's switch, lit while it's open.
        ui.row(Modifier::new().weight(1.0), Arrangement::End, Align::CENTER, |ui| {
            volume_control(ui, volume, actions.set_volume.clone(), actions.toggle_mute.clone());
            let lit = ui.animate_float(if panel_open { 1.0 } else { 0.0 }, motion::fade_in(180, 0));
            let toggle = actions.toggle_panel.clone();
            let tint = lerp(colors::TEXT_SECONDARY, accent(ui), lit);
            let label = if panel_open { "Hide Now playing" } else { "Show Now playing" };
            icon_circle_button(ui, IconButton::new(Icon::QueueMusic).size(40.0, 22.0).tint(tint), Modifier::new().tag(label), move || toggle());
        });
    });
}

/// The heart: like or unlike the song that's playing. Clicking it to like sends a ring of the
/// accent out from the heart as it pops in.
#[track_caller]
pub fn heart_button(ui: &mut Ui, liked: bool, size: f32, on_click: Rc<dyn Fn()>) {
    let accent = accent(ui);
    let ring: Rc<Anim> = ui.remember(|| Anim::new(1.0));
    let scale = ui.scale();
    let r = ring.clone();
    let ring_mod = Modifier::new().draw_behind(move |d| {
        let t = r.value();
        if t >= 1.0 {
            return;
        }
        let (w, h) = d.size;
        let center = Point::new(w / 2.0, h / 2.0);
        let full = w.min(h) / 2.0;
        // A soft disc swelling out from under the heart, and a thin ring running ahead of it.
        d.circle(accent.with_alpha(0.22 * (1.0 - t)), center, full * (0.35 + 0.65 * t));
        let radius = full * (0.45 + 0.6 * t);
        let width = 2.0 * scale * (1.0 - t * 0.6);
        d.arc(accent.with_alpha(0.75 * (1.0 - t)), Rect::new(center.x - radius, center.y - radius, radius * 2.0, radius * 2.0), 0.0, 360.0, width);
    });
    ui.animated_content(
        liked,
        liked as u64,
        |_, _| ContentTransform::new(Change::none().scale(motion::pop(), 0.55).fade(motion::fade_in(120, 0)), Change::none().fade(motion::fade_out(90))),
        Align::TOP_START,
        ring_mod,
        move |ui, is_liked| {
            let f = on_click.clone();
            let (liking, r) = (!*is_liked, ring.clone());
            icon_circle_button(
                ui,
                IconButton::new(if *is_liked { Icon::Favorite } else { Icon::FavoriteBorder }).size(size, 22.0).tint(if *is_liked {
                    accent
                } else {
                    colors::TEXT_SECONDARY
                }),
                Modifier::new().tag(if *is_liked { "Remove from Liked Songs" } else { "Add to Liked Songs" }),
                move || {
                    if liking {
                        r.snap_to(0.0);
                        let r = r.clone();
                        rt::spawn(async move {
                            r.animate_to(1.0, Spec::tween(520, 0, motion::emphasized_decelerate())).await;
                        });
                    }
                    f()
                },
            );
        },
    );
}

/// Play/pause: a white circle, the icon popping as it swaps.
#[track_caller]
fn play_pause_button(ui: &mut Ui, playing: bool, on_click: Rc<dyn Fn()>) {
    // Under the pointer the white circle swells a little. While music plays, a soft halo in the
    // accent sits around it (it comes and goes with play and pause; nothing moves meanwhile).
    let (hover, hover_mod) = hover_light(ui, true);
    let accent = accent(ui);
    let halo = ui.animate_float(if playing { 1.0 } else { 0.0 }, if playing { motion::fade_in(420, 0) } else { motion::fade_out(260) });
    let m = pressable(ui, Modifier::new().size(40.0).tag(if playing { "Pause" } else { "Play" }).then(hover_mod), true, 0.9, move || on_click());
    let m = m.draw_behind(move |d| {
        let (w, h) = d.size;
        let (center, radius) = (Point::new(w / 2.0, h / 2.0), w.min(h) / 2.0);
        if halo > 0.0 {
            let reach = radius * 2.1;
            let brush = Brush::radial(vec![accent.with_alpha(0.55 * halo), accent.with_alpha(0.16 * halo), Color::TRANSPARENT], Some(center), reach);
            d.circle_brush(&brush, center, reach);
        }
        d.circle(colors::TEXT_PRIMARY, center, radius * (1.0 + 0.07 * hover));
    });
    ui.boxed(m, Align::CENTER, |ui| {
        ui.animated_content(
            playing,
            playing as u64,
            |_, _| ContentTransform::new(Change::none().scale(motion::pop(), 0.55).fade(motion::fade_in(120, 0)), Change::none().fade(motion::fade_out(90))),
            Align::TOP_START,
            Modifier::new(),
            |ui, is_playing| {
                ui.icon(&(if *is_playing { Icon::Pause } else { Icon::PlayArrow }).vector(), colors::BLACK, Modifier::new().size(24.0));
            },
        );
    });
}

/// Previous or next: the arrow gives a small push the way it skips ([direction] -1 or 1), so the
/// click reads as "moved on" before the new song's name arrives.
#[track_caller]
fn skip_button(ui: &mut Ui, icon: Icon, direction: f32, tag: &str, on_click: Rc<dyn Fn()>) {
    let push: Rc<Anim> = ui.remember(|| Anim::new(0.0));
    let p = push.clone();
    let scale = ui.scale();
    let m = Modifier::new().tag(tag).graphics_layer(move |l, _| l.translation_x = p.value() * scale);
    let p = push.clone();
    icon_circle_button(ui, IconButton::new(icon).size(38.0, 24.0).tint(colors::TEXT_SECONDARY), m, move || {
        let p = p.clone();
        rt::spawn(async move {
            p.animate_to(5.0 * direction, Spec::tween(90, 0, motion::emphasized())).await;
            p.animate_to(0.0, motion::release()).await;
        });
        on_click();
    });
}

/// Where the song is, with the time on each side; click or drag to move through it (a click
/// glides the fill there rather than jumping). It's
/// painted again only when the fill would move by a whole pixel, and built again only when the
/// time moves by a second: a few times a second at most, never every frame.
#[track_caller]
fn seek_line(ui: &mut Ui, state: &PlayerState, on_seek: Rc<dyn Fn(i64)>) {
    let width_px: Rc<Cell<f32>> = ui.remember(|| Cell::new(0.0));
    let now: Rc<Cell<i64>> = ui.remember(|| Cell::new(rt::elapsed_ms()));
    let width_state = ui.state(|| 0i32);
    let dragging = ui.state(|| None::<f32>);
    let hovered = ui.state(|| false);
    let hover_cell = ui.remember(|| Cell::new(false));
    // How far the fill is still behind (or ahead of) where it's going, as a fraction: set by a
    // click, eased away to nothing.
    let glide: Rc<Anim> = ui.remember(|| Anim::new(0.0));
    let lift = ui.animate_float(if hovered.get() || dragging.get().is_some() { 1.0 } else { 0.0 }, motion::fade_in(140, 0));

    let key = (state.position_ms, state.position_at_ms, state.is_playing, state.duration_ms, width_state.get());
    let (st, n, w) = (state.clone(), now.clone(), width_px.clone());
    ui.launched_effect(&key, move || async move {
        n.set(rt::elapsed_ms());
        if !st.is_playing || st.duration_ms <= 0 {
            return;
        }
        loop {
            let before = st.position_at(n.get()) / 1000;
            let position = st.position_now();
            let ms_per_pixel = if w.get() > 0.0 { st.duration_ms as f32 / w.get() } else { f32::MAX };
            let to_next_second = 1_000 - position % 1_000;
            let wait = (to_next_second as f32).min(ms_per_pixel.max(MIN_TICK_MS as f32)) as i64;
            rt::sleep_ms(wait.max(MIN_TICK_MS)).await;
            n.set(rt::elapsed_ms());
            if st.position_at(n.get()) / 1000 != before {
                zui::request_frame();
            } else {
                zui::request_draw();
            }
        }
    });

    let duration = state.duration_ms;
    let shown_ms = match dragging.get() {
        Some(f) => (f * duration as f32) as i64,
        None => state.position_at(now.get()),
    };
    let accent = accent(ui);
    ui.row(Modifier::new().fill_max_width(), Arrangement::Start, Align::CENTER, |ui| {
        let position = format_duration((shown_ms / 1000) as i32);
        time_text(ui, if position.is_empty() { "0:00" } else { &position }, TextAlign::End);
        let (ws, wp) = (width_state.clone(), width_px.clone());
        let h = hovered.clone();
        let drag = dragging.clone();
        let st = state.clone();
        let drag_draw = dragging.clone();
        let (g, g_draw) = (glide.clone(), glide.clone());
        let n = now.clone();
        let st_draw = state.clone();
        let scale = ui.scale();
        let m = Modifier::new()
            .weight(1.0)
            .height(18.0)
            .padding_h(10.0)
            .on_size_changed(move |w, _| {
                wp.set(w as f32);
                ws.set(w);
            })
            .hoverable(&hover_cell, move |on| h.set(on))
            .then_if(duration > 0, |m| m.cursor(Cursor::Hand))
            .pointer_input(move |e| {
                let length = st.duration_ms;
                let width = e.size.0;
                let fraction = |x: f32| (x / width).clamp(0.0, 1.0);
                match e.kind {
                    PointerKind::Press if e.button == Some(Button::Primary) && !e.consumed && e.inside => {
                        if length <= 0 || width <= 0.0 {
                            return;
                        }
                        let to = fraction(e.position.x);
                        let from = (st.position_at(rt::elapsed_ms()) as f32 / length as f32).clamp(0.0, 1.0) + g.value();
                        g.snap_to(from - to);
                        let g = g.clone();
                        rt::spawn(async move {
                            g.animate_to(0.0, Spec::spring_t(1.0, 700.0, 0.0005)).await;
                        });
                        drag.set(Some(to));
                        e.consume();
                    }
                    PointerKind::Move if drag.get().is_some() => {
                        drag.set(Some(fraction(e.position.x)));
                        e.consume();
                    }
                    PointerKind::Release if drag.get().is_some() && e.button == Some(Button::Primary) => {
                        e.consume();
                        if let Some(target) = drag.get() {
                            drag.set(None);
                            on_seek((target * length as f32) as i64);
                        }
                    }
                    PointerKind::Cancel => drag.set(None),
                    _ => {}
                }
            })
            .draw_behind(move |d| {
                let (w, hgt) = d.size;
                let track = (3.0 + 2.0 * lift) * scale;
                let top = (hgt - track) / 2.0;
                d.round_rect(Color::WHITE.with_alpha(0.16), Rect::new(0.0, top, w, track), track / 2.0);
                let shown = match drag_draw.get() {
                    Some(f) => (f * duration as f32) as i64,
                    None => st_draw.position_at(n.get()),
                };
                let fraction = if duration > 0 { (shown as f32 / duration as f32 + g_draw.value()).clamp(0.0, 1.0) } else { 0.0 };
                // Whole pixels only: the fill steps cleanly, in step with the redraws.
                let filled = (w * fraction).floor();
                if filled > 0.0 {
                    d.round_rect(lerp(colors::TEXT_PRIMARY, accent, lift), Rect::new(0.0, top, filled, track), track / 2.0);
                }
                if lift > 0.0 {
                    d.circle(colors::TEXT_PRIMARY, Point::new(filled, hgt / 2.0), 6.0 * scale * lift);
                }
            });
        ui.leaf(m);
        time_text(ui, &format_duration((duration / 1000) as i32), TextAlign::Start);
    });
}

/// How far one notch of the wheel moves the volume.
const VOLUME_STEP: f32 = 0.05;

/// Zotify's own volume: the speaker (a click mutes, or brings the level back) and a short line
/// drawn like the seek line; click or drag along it. The wheel over either turns it up or down.
/// A click or a notch glides the fill to its new place; a drag follows the pointer.
#[track_caller]
fn volume_control(ui: &mut Ui, volume: VolumeLevel, set: Rc<dyn Fn(f32, f32)>, toggle_mute: Rc<dyn Fn()>) {
    let heard = volume.heard();
    // Where a drag started (its level is kept for unmuting if it ends all the way down).
    let dragging = ui.state(|| None::<f32>);
    let hovered = ui.state(|| false);
    let hover_cell = ui.remember(|| Cell::new(false));
    // How far the fill is still behind (or ahead of) the volume, eased away to nothing.
    let glide: Rc<Anim> = ui.remember(|| Anim::new(0.0));
    let lift = ui.animate_float(if hovered.get() || dragging.get().is_some() { 1.0 } else { 0.0 }, motion::fade_in(140, 0));
    let glide_to = {
        let g = glide.clone();
        move |from: f32, to: f32| {
            g.snap_to((from + g.value() - to).clamp(-1.0, 1.0));
            let g = g.clone();
            rt::spawn(async move {
                g.animate_to(0.0, Spec::spring_t(1.0, 700.0, 0.0005)).await;
            });
        }
    };
    // The wheel: a notch is a step; a touchpad moves it smoothly.
    let wheel = {
        let (set, glide_to) = (set.clone(), glide_to.clone());
        move |e: &mut zui::input::PointerEvent| {
            if e.kind != PointerKind::Scroll || e.consumed || !e.inside {
                return;
            }
            let delta = if e.precise { -e.scroll.1 * 0.004 } else { -e.scroll.1 * VOLUME_STEP };
            if delta == 0.0 {
                return;
            }
            let to = (heard + delta).clamp(0.0, 1.0);
            if !e.precise {
                glide_to(heard, to);
            }
            set(to, volume.level);
            e.consume();
        }
    };

    let icon = if heard <= 0.0 {
        Icon::VolumeOff
    } else if heard < 0.5 {
        Icon::VolumeDown
    } else {
        Icon::VolumeUp
    };
    let label = if heard <= 0.0 { "Unmute" } else { "Mute" };
    let w = wheel.clone();
    let mute_glide = glide_to.clone();
    let level = volume.level;
    icon_circle_button(
        ui,
        IconButton::new(icon).size(36.0, 20.0).tint(colors::TEXT_SECONDARY),
        Modifier::new().tag(label).pointer_input(move |e| w(e)),
        move || {
            // The fill runs down to nothing, or back up to the level from before.
            mute_glide(heard, if heard <= 0.0 { level } else { 0.0 });
            toggle_mute();
        },
    );

    let accent = accent(ui);
    let scale = ui.scale();
    let h = hovered.clone();
    let drag = dragging.clone();
    let drag_draw = dragging.clone();
    let g_draw = glide.clone();
    let m = Modifier::new()
        // Fits beside the panel's switch even in the narrowest window (720 dp).
        .width(112.0)
        .height(18.0)
        .padding_h(8.0)
        .tag("Volume")
        .hoverable(&hover_cell, move |on| h.set(on))
        .cursor(Cursor::Hand)
        .pointer_input(move |e| {
            let width = e.size.0;
            let fraction = |x: f32| (x / width).clamp(0.0, 1.0);
            match e.kind {
                PointerKind::Press if e.button == Some(Button::Primary) && !e.consumed && e.inside => {
                    if width <= 0.0 {
                        return;
                    }
                    let to = fraction(e.position.x);
                    glide_to(heard, to);
                    drag.set(Some(volume.level));
                    set(to, volume.level);
                    e.consume();
                }
                PointerKind::Move => {
                    if let Some(from) = drag.get() {
                        set(fraction(e.position.x), from);
                        e.consume();
                    }
                }
                PointerKind::Release if drag.get().is_some() && e.button == Some(Button::Primary) => {
                    drag.set(None);
                    e.consume();
                }
                PointerKind::Cancel => drag.set(None),
                PointerKind::Scroll => wheel(e),
                _ => {}
            }
        })
        .draw_behind(move |d| {
            let (w, hgt) = d.size;
            let track = (3.0 + 2.0 * lift) * scale;
            let top = (hgt - track) / 2.0;
            d.round_rect(Color::WHITE.with_alpha(0.16), Rect::new(0.0, top, w, track), track / 2.0);
            let fraction = (heard + g_draw.value()).clamp(0.0, 1.0);
            let filled = (w * fraction).round();
            if filled > 0.0 {
                let lit = if drag_draw.get().is_some() { 1.0 } else { lift };
                d.round_rect(lerp(colors::TEXT_PRIMARY, accent, lit), Rect::new(0.0, top, filled, track), track / 2.0);
            }
            if lift > 0.0 {
                d.circle(colors::TEXT_PRIMARY, Point::new(filled, hgt / 2.0), 6.0 * scale * lift);
            }
        });
    ui.leaf(m);
}

#[track_caller]
fn time_text(ui: &mut Ui, text: &str, align: TextAlign) {
    text_one(ui, text, typography::LABEL_SMALL.tabular(), colors::TEXT_TERTIARY, align, Modifier::new().width(44.0));
}
