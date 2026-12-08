//! The player along the bottom of the window (PlayerBar.kt): what's playing (with its heart) on
//! the left, previous / play / next and the seek line in the middle, and the Now playing
//! panel's switch on the right. No volume: the system's volume keys already do that.

use std::cell::Cell;
use std::rc::Rc;

use zotify_core::playback::state::PlayerState;
use zrt::rt;
use zui::Color;
use zui::color::lerp;
use zui::geom::{Point, Rect};
use zui::input::{Button, Cursor, PointerKind};
use zui::modifier::{Align, Arrangement, Modifier};
use zui::transition::{Change, ContentTransform};
use zui::tree::TextAlign;
use zui::ui::{Ui, hash_key};

use crate::assets::Icon;
use crate::ui::components::accent::accent;
use crate::ui::components::buttons::{IconButton, icon_circle_button};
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
}

#[track_caller]
pub fn player_bar(ui: &mut Ui, images: &Rc<Images>, state: &PlayerState, liked: bool, panel_open: bool, actions: &BarActions, modifier: Modifier) {
    let Some(song) = state.now_playing.clone() else {
        return;
    };
    let scale = ui.scale();
    let m = modifier
        .fill_max_width()
        .height(BAR_HEIGHT)
        .background(colors::BLACK)
        .draw_behind(move |d| d.rect(colors::HAIRLINE, Rect::new(0.0, 0.0, d.size.0, scale)))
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
                ui.column(Modifier::new().width_in(0.0, 280.0), Arrangement::Start, Align::TOP_START, |ui| {
                    ui.text_line(song.title.as_str(), typography::TITLE_SMALL, colors::TEXT_PRIMARY, Modifier::new());
                    ui.spacer(Modifier::new().height(2.0));
                    ui.text_line(song.artist.as_str(), typography::BODY_SMALL, colors::TEXT_SECONDARY, Modifier::new());
                });
            });
            ui.spacer(Modifier::new().width(6.0));
            heart_button(ui, liked, 40.0, actions.toggle_like.clone());
        });

        // The controls and the seek line.
        ui.column(Modifier::new().weight(1.3).width_in(0.0, 640.0), Arrangement::Start, Align::TOP_CENTER, |ui| {
            ui.row(Modifier::new(), Arrangement::spaced_by(14.0), Align::CENTER, |ui| {
                let previous = actions.previous.clone();
                icon_circle_button(
                    ui,
                    IconButton::new(Icon::SkipPrevious).size(38.0, 24.0).tint(colors::TEXT_SECONDARY),
                    Modifier::new().tag("Previous"),
                    move || previous(),
                );
                play_pause_button(ui, state.play_when_ready, actions.play_pause.clone());
                let next = actions.next.clone();
                icon_circle_button(ui, IconButton::new(Icon::SkipNext).size(38.0, 24.0).tint(colors::TEXT_SECONDARY), Modifier::new().tag("Next"), move || {
                    next()
                });
            });
            ui.spacer(Modifier::new().height(4.0));
            seek_line(ui, state, actions.seek.clone());
        });

        // The Now playing panel's switch, lit while it's open.
        ui.row(Modifier::new().weight(1.0), Arrangement::End, Align::TOP_START, |ui| {
            let lit = ui.animate_float(if panel_open { 1.0 } else { 0.0 }, motion::fade_in(180, 0));
            let toggle = actions.toggle_panel.clone();
            let tint = lerp(colors::TEXT_SECONDARY, accent(ui), lit);
            let label = if panel_open { "Hide Now playing" } else { "Show Now playing" };
            icon_circle_button(ui, IconButton::new(Icon::QueueMusic).size(40.0, 22.0).tint(tint), Modifier::new().tag(label), move || toggle());
        });
    });
}

/// The heart: like or unlike the song that's playing.
#[track_caller]
pub fn heart_button(ui: &mut Ui, liked: bool, size: f32, on_click: Rc<dyn Fn()>) {
    let accent = accent(ui);
    ui.animated_content(
        liked,
        liked as u64,
        |_, _| ContentTransform::new(Change::none().scale(motion::pop(), 0.55).fade(motion::fade_in(120, 0)), Change::none().fade(motion::fade_out(90))),
        Align::TOP_START,
        Modifier::new(),
        move |ui, is_liked| {
            let f = on_click.clone();
            icon_circle_button(
                ui,
                IconButton::new(if *is_liked { Icon::Favorite } else { Icon::FavoriteBorder }).size(size, 22.0).tint(if *is_liked {
                    accent
                } else {
                    colors::TEXT_SECONDARY
                }),
                Modifier::new().tag(if *is_liked { "Remove from Liked Songs" } else { "Add to Liked Songs" }),
                move || f(),
            );
        },
    );
}

/// Play/pause: a white circle, the icon popping as it swaps.
#[track_caller]
fn play_pause_button(ui: &mut Ui, playing: bool, on_click: Rc<dyn Fn()>) {
    let m = pressable(ui, Modifier::new().size(40.0).tag(if playing { "Pause" } else { "Play" }), true, 0.9, move || on_click());
    let m = m.draw_behind(|d| {
        let (w, h) = d.size;
        d.circle(colors::TEXT_PRIMARY, Point::new(w / 2.0, h / 2.0), w.min(h) / 2.0);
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

/// Where the song is, with the time on each side; click or drag to move through it. It's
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
                        drag.set(Some(fraction(e.position.x)));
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
                let fraction = if duration > 0 { (shown as f32 / duration as f32).clamp(0.0, 1.0) } else { 0.0 };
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

#[track_caller]
fn time_text(ui: &mut Ui, text: &str, align: TextAlign) {
    text_one(ui, text, typography::LABEL_SMALL.tabular(), colors::TEXT_TERTIARY, align, Modifier::new().width(44.0));
}
