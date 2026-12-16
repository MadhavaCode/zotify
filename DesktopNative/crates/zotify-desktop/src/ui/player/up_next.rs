//! The songs coming up (UpNextList.kt), in the order they'll play. Click one to play it; drag
//! the handle to move it; swipe it left (or use the ✕ under the mouse) to take it out, with
//! Undo. A laptop has no haptics: Compose Desktop's haptic feedback does nothing, so the
//! Kotlin file's haptic calls have no counterpart here.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

use zotify_core::playback::queue::{QueueEntry, RemovedEntry};
use zrt::flow::StateFlow;
use zrt::rt::{self, Job};
use zui::Color;
use zui::anim::{Anim, Spec};
use zui::color::lerp;
use zui::geom::Rect;
use zui::input::{Button, Cursor, PointerEvent, PointerKind};
use zui::lazy::{ItemAnimation, ItemInfo, LazyState};
use zui::modifier::{Align, Arrangement, Modifier, PaddingValues};
use zui::paint::{Blend, Brush, Shape};
use zui::transition::Change;
use zui::ui::{LazyConfig, State, Ui, hash_key};
use zui::velocity::VelocityTracker;

use crate::assets::Icon;
use crate::ui::components::accent::accent;
use crate::ui::components::buttons::{IconButton, icon_circle_button};
use crate::ui::components::cover_art::{CoverOptions, cover_art};
use crate::ui::components::pressable::pressable;
use crate::ui::components::rows::song_count;
use crate::ui::images::Images;
use crate::ui::theme::{colors, motion, typography};

/// Height of one row in Up next.
const ROW_HEIGHT: f32 = 60.0;
/// Size of a row's cover.
pub const UP_NEXT_COVER: f32 = 48.0;
/// Space between a cover and its text.
pub const UP_NEXT_TEXT_GAP: f32 = 12.0;
/// The rows' side padding.
pub const UP_NEXT_ROW_INSET: f32 = 8.0;

/// What the list does with the queue.
#[derive(Clone)]
pub struct UpNextActions {
    pub on_play: Rc<dyn Fn(i64)>,
    pub on_move: Rc<dyn Fn(usize, usize)>,
    pub on_remove: Rc<dyn Fn(i64) -> Option<RemovedEntry>>,
    pub on_undo: Rc<dyn Fn(RemovedEntry)>,
}

/// The last song taken out (compared by identity: each removal is a new one).
#[derive(Clone)]
struct Removed(Rc<RemovedEntry>);

impl PartialEq for Removed {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

#[track_caller]
pub fn up_next_list(ui: &mut Ui, images: &Rc<Images>, up_next: &StateFlow<Rc<Vec<QueueEntry>>>, shuffle: bool, actions: &UpNextActions, modifier: Modifier) {
    let entries = up_next.get();
    let accent = accent(ui);
    let scale = ui.scale();
    let list_state: Rc<LazyState> = (*ui.remember(|| Rc::new(LazyState::new(0, 0)))).clone();
    let on_move_now: Rc<RefCell<Rc<dyn Fn(usize, usize)>>> = ui.remember(|| RefCell::new(actions.on_move.clone() as Rc<dyn Fn(usize, usize)>));
    *on_move_now.borrow_mut() = actions.on_move.clone();
    let reorder: Rc<ReorderState> = {
        let (ls, flow, om) = (list_state.clone(), up_next.clone(), on_move_now.clone());
        (*ui.remember_keyed(&(scale.to_bits()), move || {
            ReorderState::new(
                ls,
                flow,
                scale,
                Rc::new(move |from, to| {
                    let f = om.borrow().clone();
                    f(from, to)
                }),
            )
        }))
        .clone()
    };
    {
        // If the list goes away mid-landing, the move is still made.
        let r = reorder.clone();
        ui.disposable_effect(&(), move || Box::new(move || r.dispose()));
    }

    // While a row is held or landing (and until the list's copy of the queue has caught up
    // with the move), show the order you made.
    let moved = reorder.order.borrow().clone();
    let idle = reorder.idle();
    let caught_up = moved.as_ref().is_some_and(|m| idle && same_order(m, &entries));
    let shown: Rc<Vec<QueueEntry>> = match &moved {
        Some(m) if !caught_up => m.clone(),
        _ => entries.clone(),
    };
    if caught_up {
        let r = reorder.clone();
        ui.side_effect(move || r.clear_order());
    }
    // A list resting at the very top stays there when a song arrives first (Add to queue,
    // Undo): otherwise it would keep showing the row that was on top, with the new one just
    // out of sight above it. Scrolled down, it keeps its place.
    {
        let first_key = shown.first().map(|e| e.key);
        let last_first: Rc<Cell<Option<i64>>> = ui.remember(|| Cell::new(first_key));
        let at_top = list_state.first_visible_index() == 0 && list_state.first_visible_offset() == 0;
        if last_first.get() != first_key {
            if at_top && idle && first_key.is_some() {
                list_state.scroll_to_item(0, 0);
            }
            last_first.set(first_key);
        }
    }
    {
        let key = (moved.as_ref().map(|m| Rc::as_ptr(m) as usize), idle);
        let r = reorder.clone();
        let waiting = moved.is_some() && idle;
        ui.launched_effect(&key, move || async move {
            // The queue changed some other way meanwhile: show it as it is.
            if waiting {
                rt::sleep_ms(600).await;
                r.clear_order();
            }
        });
    }

    // The last song taken out, offered back for a few seconds.
    let removed: State<Option<Removed>> = ui.state(|| None);
    {
        let key = removed.get().map(|r| Rc::as_ptr(&r.0) as usize);
        let st = removed.clone();
        ui.launched_effect(&key, move || async move {
            if key.is_some() {
                rt::sleep_ms(4_000).await;
                st.set(None);
            }
        });
    }

    ui.column(modifier, Arrangement::Start, Align::TOP_START, |ui| {
        header(ui, entries.len(), shuffle, accent);
        let r = reorder.clone();
        // A held row follows the pointer from here, in the list's own coordinates, so it
        // stays exactly under it (and keeps going if the row scrolls out of view).
        let follow = Modifier::new().fill_max_width().weight(1.0).pointer_input(move |e| r.follow_held_finger(e));
        ui.boxed(follow, Align::TOP_START, |ui| {
            if shown.is_empty() {
                ui.text("Nothing queued after this song", typography::BODY_MEDIUM, colors::TEXT_TERTIARY, Modifier::new().align(Align::CENTER));
            }
            let config = LazyConfig::column(&list_state).padding(PaddingValues { start: 0.0, top: 4.0, end: 0.0, bottom: 28.0 });
            let list = shown.clone();
            let images = images.clone();
            let reorder = reorder.clone();
            let actions = actions.clone();
            let removed_set = removed.clone();
            ui.lazy(config, vertical_fading_edges(Modifier::new().fill_max_size(), 12.0, 32.0), |scope| {
                // Rows don't get their position, so moving one never rebuilds the others.
                scope.items(
                    &list[..],
                    |e| e.key,
                    move |ui, entry| {
                        let raised = reorder.raised_of(entry.key);
                        let key = entry.key;
                        let on_play = actions.on_play.clone();
                        let on_remove = actions.on_remove.clone();
                        let st = removed_set.clone();
                        let modifier = Modifier::new()
                            // Above the rows it passes over, and still while it lands.
                            .z_index(match raised {
                                Raised::Held => 2.0,
                                Raised::Landing => 1.0,
                                Raised::No => 0.0,
                            })
                            .animate_item(ItemAnimation {
                                fade_in: Some(Spec::tween(220, 0, motion::fast_out_slow_in())),
                                // The held row is always exactly where it's drawn; the others glide
                                // out of its way.
                                placement: if raised == Raised::Held { None } else { Some(row_placement()) },
                                fade_out: Some(Spec::tween(160, 0, motion::fast_out_slow_in())),
                            });
                        queue_row(
                            ui,
                            &images,
                            entry,
                            &reorder,
                            Rc::new(move || on_play(key)),
                            Rc::new(move || {
                                if let Some(r) = on_remove(key) {
                                    st.set(Some(Removed(Rc::new(r))));
                                }
                            }),
                            modifier,
                        );
                    },
                );
            });
            let st = removed.clone();
            let on_undo = actions.on_undo.clone();
            undo_pill(
                ui,
                removed.get(),
                Rc::new(move |entry: RemovedEntry| {
                    st.set(None);
                    on_undo(entry);
                }),
                Modifier::new().align(Align::BOTTOM_CENTER).padding_h(UP_NEXT_ROW_INSET).padding_bottom(6.0),
            );
        });
    });
}

/// "Up next · 312 songs", with "Shuffling" on the right while shuffle is on.
#[track_caller]
fn header(ui: &mut Ui, count: usize, shuffle: bool, accent: Color) {
    let m = Modifier::new().fill_max_width().height(34.0).padding_h(UP_NEXT_ROW_INSET);
    ui.row(m, Arrangement::Start, Align::CENTER, |ui| {
        ui.text("Up next", typography::TITLE_SMALL, colors::TEXT_PRIMARY, Modifier::new());
        if count > 0 {
            ui.text(format!("  ·  {}", song_count(count as i32)), typography::BODY_SMALL, colors::TEXT_TERTIARY, Modifier::new());
        }
        ui.spacer(Modifier::new().weight(1.0));
        // fadeIn() / fadeOut(): spring(stiffness = StiffnessMediumLow).
        let fade = Spec::spring(1.0, 400.0);
        ui.animated_visibility(shuffle, &Change::none().fade(fade), &Change::none().fade(fade), Modifier::new(), |ui| {
            ui.row(Modifier::new(), Arrangement::Start, Align::CENTER, |ui| {
                ui.icon(&Icon::Shuffle.vector(), accent, Modifier::new().size(15.0));
                ui.spacer(Modifier::new().width(6.0));
                ui.text("Shuffling", typography::LABEL_MEDIUM, accent, Modifier::new());
            });
        });
    });
}

/// How far (of the row's width) a left swipe must go to remove the song.
const REMOVE_THRESHOLD: f32 = 0.4;

/// One row's swipe-to-remove gesture (swipeToRemove in the Kotlin file).
#[derive(Default)]
struct Swipe {
    /// Pressed and waiting for the first clearly sideways move (awaitTouchSlopOrCancellation).
    down: Cell<Option<(f32, f32)>>,
    /// Dragging sideways (horizontalDrag).
    dragging: Cell<bool>,
    offset: Cell<f32>,
    /// The pointer's last x (window px), for each move's change.
    last_x: Cell<f32>,
    velocity: RefCell<VelocityTracker>,
    job: RefCell<Option<Job>>,
}

/// Compose Desktop's slop for a mouse: touchSlop (18 dp) × 0.125 dp / 18 dp.
const MOUSE_SLOP_DP: f32 = 0.125;

/// One song in Up next: cover, title, artist and a drag handle. Remove it with the ✕ that
/// shows under the mouse, or drag it left: it slides over a red strip with a bin.
#[track_caller]
#[allow(clippy::too_many_arguments)]
fn queue_row(
    ui: &mut Ui,
    images: &Rc<Images>,
    entry: &QueueEntry,
    reorder: &Rc<ReorderState>,
    on_click: Rc<dyn Fn()>,
    on_remove: Rc<dyn Fn()>,
    modifier: Modifier,
) {
    let scale = ui.scale();
    let swipe: Rc<Anim> = (*ui.remember(|| Rc::new(Anim::new(0.0)))).clone();
    let gesture: Rc<Swipe> = (*ui.remember(|| Rc::new(Swipe::default()))).clone();
    let width: Rc<Cell<f32>> = ui.remember(|| Cell::new(1.0));
    let hovered = ui.state(|| false);
    let hover_cell = ui.remember(|| Cell::new(false));
    let hover_shown = ui.animate_float(if hovered.get() { 1.0 } else { 0.0 }, motion::fade_in(140, 0));
    let shape = Shape::rounded(14.0);
    let key = entry.key;

    let w = width.clone();
    ui.boxed(modifier.fill_max_width().height(ROW_HEIGHT).on_size_changed(move |px, _| w.set((px as f32).max(1.0))), Align::TOP_START, |ui| {
        // Behind the row: the red strip and bin that a left swipe reveals.
        let (sw, wd) = (swipe.clone(), width.clone());
        let strip = Modifier::new()
            .fill_max_size()
            .padding_v(3.0)
            .graphics_layer(move |l, _| {
                let reveal = (-sw.value() / (wd.get() * REMOVE_THRESHOLD)).clamp(0.0, 1.0);
                l.alpha = if sw.value() < 0.0 { (reveal * 1.6).min(1.0) } else { 0.0 };
            })
            .clip(shape)
            .background(colors::ERROR.with_alpha(0.22));
        let (sw, wd) = (swipe.clone(), width.clone());
        ui.boxed(strip, Align::CENTER_END, |ui| {
            let bin = Modifier::new().padding_end(12.0).size(24.0).graphics_layer(move |l, _| {
                let reveal = (-sw.value() / (wd.get() * REMOVE_THRESHOLD)).clamp(0.0, 1.0);
                let s = 0.6 + 0.4 * reveal + if reveal >= 1.0 { 0.12 } else { 0.0 };
                l.scale_x = s;
                l.scale_y = s;
            });
            ui.icon(&Icon::Delete.vector(), colors::ERROR, bin);
        });

        let (sw, r) = (swipe.clone(), reorder.clone());
        let (sw2, r2) = (swipe.clone(), reorder.clone());
        let h = hovered.clone();
        let (g, sw3, wd, rm, r3) = (gesture.clone(), swipe.clone(), width.clone(), on_remove.clone(), reorder.clone());
        let row = Modifier::new()
            .fill_max_size()
            .graphics_layer(move |l, _| {
                l.translation_x = sw.value();
                let lift = r.lift_of(key);
                let moved = r.translation_of(key);
                if lift != 0.0 || moved != 0.0 {
                    l.translation_y = moved;
                    l.scale_x = 1.0 + LIFT_SCALE * lift;
                    l.scale_y = 1.0 + LIFT_SCALE * lift;
                    l.shadow_elevation = 14.0 * lift.max(0.0);
                    l.shape = shape;
                }
            })
            .clip(shape)
            .draw_behind(move |d| {
                // Solid while it's being swiped, so what's behind doesn't show through it;
                // while held it fades in and out with the lift, along with the shadow.
                let held = r2.lift_of(key).clamp(0.0, 1.0);
                let solid = if sw2.value() != 0.0 { 1.0 } else { held };
                let (w, hh) = d.size;
                if solid > 0.0 {
                    d.rect_alpha(colors::SURFACE3, Rect::new(0.0, 0.0, w, hh), solid);
                }
                // Under the mouse: a faint light, like every other row.
                if hover_shown > 0.0 && solid < 1.0 {
                    d.rect_alpha(Color::WHITE, Rect::new(0.0, 0.0, w, hh), 0.04 * hover_shown);
                }
            })
            .hoverable(&hover_cell, move |on| h.set(on))
            .pointer_input(move |e| swipe_to_remove(e, &g, &sw3, wd.get(), scale, !r3.holding(), &rm));
        let click = on_click.clone();
        let row = pressable(ui, row, true, 0.985, move || click()).padding_start(UP_NEXT_ROW_INSET);
        ui.row(row, Arrangement::Start, Align::CENTER, |ui| {
            cover_art(ui, images, entry.song.cover_art_id.as_deref(), CoverOptions::new(UP_NEXT_COVER).corner(8.0), Modifier::new());
            ui.spacer(Modifier::new().width(UP_NEXT_TEXT_GAP));
            ui.column(Modifier::new().weight(1.0), Arrangement::Start, Align::TOP_START, |ui| {
                ui.text_line(entry.song.title.as_str(), typography::TITLE_SMALL, colors::TEXT_PRIMARY, Modifier::new());
                ui.spacer(Modifier::new().height(1.0));
                ui.text_line(entry.song.artist.as_str(), typography::BODY_SMALL, colors::TEXT_SECONDARY, Modifier::new());
            });
            // Remove, shown while the mouse is over the row.
            let rm = on_remove.clone();
            icon_circle_button(
                ui,
                IconButton::new(Icon::Close).size(34.0, 18.0).tint(colors::TEXT_SECONDARY),
                Modifier::new().graphics_layer(move |l, _| l.alpha = hover_shown),
                move || rm(),
            );
            // The handle takes the whole press, so a click on it never plays the song.
            let r = reorder.clone();
            let handle = Modifier::new().size(44.0).cursor(Cursor::Hand).pointer_input(move |e| r.handle_input(key, e));
            let r = reorder.clone();
            ui.boxed(handle, Align::CENTER, |ui| {
                // Dim at rest, bright while held (decided while drawing, not rebuilt).
                let m = Modifier::new().size(22.0).graphics_layer(move |l, _| l.alpha = 0.38 + 0.62 * r.lift_of(key).clamp(0.0, 1.0));
                ui.icon(&Icon::DragHandle.vector(), colors::TEXT_PRIMARY, m);
            });
        });
    });
}

/// Swipe left to remove. Only a clearly sideways drag counts, so a press that moves up and
/// down never catches a row. Past [REMOVE_THRESHOLD] (or with a quick flick) the row slides
/// off and [on_remove] runs; otherwise it springs back.
fn swipe_to_remove(e: &mut PointerEvent, g: &Rc<Swipe>, swipe: &Rc<Anim>, width: f32, scale: f32, can_swipe: bool, on_remove: &Rc<dyn Fn()>) {
    match e.kind {
        PointerKind::Press if e.button == Some(Button::Primary) && e.inside && g.down.get().is_none() && !g.dragging.get() => {
            // awaitFirstDown(requireUnconsumed = false).
            g.down.set(Some((e.window.x, e.window.y)));
            g.last_x.set(e.window.x);
        }
        PointerKind::Move if g.down.get().is_some() => {
            let Some((x0, y0)) = g.down.get() else { return };
            if e.consumed {
                // Someone else took the move (the handle): cancelled.
                g.down.set(None);
                return;
            }
            let change = e.window.x - g.last_x.get();
            g.last_x.set(e.window.x);
            let (dx, dy) = (e.window.x - x0, e.window.y - y0);
            let distance = (dx * dx + dy * dy).sqrt();
            let slop = MOUSE_SLOP_DP * scale;
            if distance <= slop {
                return;
            }
            // Past the slop: what's left over decides the direction.
            let over = ((dx - dx / distance * slop), (dy - dy / distance * slop));
            if over.0.abs() > over.1.abs() * 1.3 {
                g.down.set(None);
                e.consume();
                // Not while another row is being dragged.
                if !can_swipe {
                    return;
                }
                g.dragging.set(true);
                if let Some(job) = g.job.borrow_mut().take() {
                    job.cancel();
                }
                let mut v = g.velocity.borrow_mut();
                v.reset();
                v.add(e.time_ms, e.window.x);
                g.offset.set(swipe.value() + change);
                swipe.snap_to(g.offset.get());
            } else {
                // Not sideways: wait for the next move from here.
                g.down.set(Some((e.window.x, e.window.y)));
            }
        }
        PointerKind::Move if g.dragging.get() => {
            g.velocity.borrow_mut().add(e.time_ms, e.window.x);
            let dx = e.window.x - g.last_x.get();
            g.last_x.set(e.window.x);
            let offset = g.offset.get();
            // A right swipe does nothing: let it give only a little.
            g.offset.set(offset + if offset + dx > 0.0 { dx * 0.15 } else { dx });
            e.consume();
            swipe.snap_to(g.offset.get());
        }
        PointerKind::Release if g.down.get().is_some() => g.down.set(None),
        PointerKind::Release | PointerKind::Cancel if g.dragging.get() => {
            g.dragging.set(false);
            let ok = e.kind == PointerKind::Release;
            if ok {
                e.consume();
            }
            let fling_x = g.velocity.borrow().velocity();
            let offset = g.offset.get();
            let remove = ok && offset < 0.0 && (-offset >= width * REMOVE_THRESHOLD || (fling_x < -1400.0 && -offset > 24.0 * scale));
            let (s, rm) = (swipe.clone(), on_remove.clone());
            let job = rt::spawn(async move {
                if remove {
                    // Off it goes at the speed the pointer was moving (and never slower than a
                    // brisk exit), so the motion carries straight on rather than pausing.
                    let speed = (-fling_x).max(600.0 * scale);
                    let distance = width + s.value();
                    let millis = ((distance / speed * 1000.0) as i32).clamp(60, 240);
                    s.animate_to(-width, Spec::tween(millis, 0, zui::anim::Easing::Linear)).await;
                    rm();
                } else {
                    s.animate_to(0.0, Spec::spring(0.75, 1500.0)).await;
                }
            });
            *g.job.borrow_mut() = Some(job);
        }
        PointerKind::Cancel => g.down.set(None),
        _ => {}
    }
}

/// "Removed “Song”   Undo": a bar across the bottom of the list for a few seconds.
#[track_caller]
fn undo_pill(ui: &mut Ui, removed: Option<Removed>, on_undo: Rc<dyn Fn(RemovedEntry)>, modifier: Modifier) {
    // Keep the last one while it animates away.
    let last: Rc<RefCell<Option<Removed>>> = ui.remember(|| RefCell::new(None));
    if removed.is_some() {
        *last.borrow_mut() = removed.clone();
    }
    let enter = Change::none().slide_v(Spec::spring(0.85, 400.0), |h| h).fade(Spec::tween(160, 0, motion::fast_out_slow_in()));
    let exit = Change::none().slide_v(Spec::tween(200, 0, motion::fast_out_slow_in()), |h| h).fade(Spec::tween(160, 0, motion::fast_out_slow_in()));
    let shown = removed.is_some();
    let entry = removed.or_else(|| last.borrow().clone());
    let accent = accent(ui);
    ui.animated_visibility(shown, &enter, &exit, modifier, |ui| {
        let Some(entry) = entry else { return };
        let shape = Shape::rounded(16.0);
        let m = Modifier::new()
            .fill_max_width()
            .height(52.0)
            .shadow(10.0, shape)
            .clip(shape)
            .background(lerp(colors::SURFACE3, accent, 0.10))
            .border(1.0, colors::HAIRLINE, shape)
            .padding4(16.0, 0.0, 4.0, 0.0);
        ui.row(m, Arrangement::Start, Align::CENTER, |ui| {
            ui.text_line(format!("Removed “{}”", entry.0.title), typography::BODY_MEDIUM, colors::TEXT_PRIMARY, Modifier::new().weight(1.0));
            let e = entry.0.clone();
            let undo = on_undo.clone();
            let b = pressable(ui, Modifier::new().height(44.0), true, 0.92, move || undo((*e).clone())).padding_h(14.0);
            ui.boxed(b, Align::CENTER, |ui| {
                ui.text("Undo", typography::LABEL_LARGE, accent, Modifier::new());
            });
        });
    });
}

/// Fades the list out over [top] and [bottom] at its edges, so rows melt away instead of
/// being cut.
fn vertical_fading_edges(modifier: Modifier, top: f32, bottom: f32) -> Modifier {
    modifier.graphics_layer(|l, _| l.offscreen = true).draw_over(move |d| {
        let (w, h) = d.size;
        if h <= 0.0 {
            return;
        }
        let t = (d.dp(top) / h).clamp(0.0, 0.5);
        let b = (d.dp(bottom) / h).clamp(0.0, 0.5);
        let brush = Brush::vertical_stops(vec![(0.0, Color::TRANSPARENT), (t, Color::BLACK), (1.0 - b, Color::BLACK), (1.0, Color::TRANSPARENT)], 0.0, h);
        d.rect_brush(&brush, Rect::new(0.0, 0.0, w, h), Blend::DstIn);
    })
}

/// How much a held row grows.
const LIFT_SCALE: f32 = 0.025;

/// How the other rows glide out of the held row's way (and back): settle, to the pixel.
fn row_placement() -> Spec {
    motion::settle().with_threshold(1.0)
}

/// Whether a row is up off the list: held under the pointer, or landing back in its place.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Raised {
    No,
    Held,
    Landing,
}

/// Near the top or bottom of the list, the list scrolls by itself: from when the held row
/// comes within this distance of the edge.
const EDGE: f32 = 20.0;
/// How far past the edge the pointer has to go for the list to scroll at full speed.
const FULL_SPEED_PAST_EDGE: f32 = 120.0;
/// The fastest the list scrolls by itself, per second (dp).
const MAX_EDGE_SPEED: f32 = 1400.0;
/// The list scrolls by itself only once the row is moved this much further toward the edge
/// than it has been.
const EDGE_SLACK: f32 = 6.0;
/// Scrolling by itself starts gently and comes up to speed over this long.
const EDGE_EASE_IN_SECONDS: f32 = 0.4;
/// How far (of a row's height) the held row's middle must go past a neighbour's edge to take
/// its place.
const SWAP_MARGIN: f32 = 0.1;

/// A row up off the list. The same one carries on if a landing row is picked up again.
struct Lifted {
    key: i64,
    /// 0 to 1: how "picked up" it looks.
    lift: Rc<Anim>,
    /// While it lands: how far it still is from its place.
    glide: Rc<Anim>,
    /// The order it was dropped into, to give the queue once it has landed.
    dropped: RefCell<Option<Rc<Vec<QueueEntry>>>>,
    landing_job: RefCell<Option<Job>>,
    lift_job: RefCell<Option<Job>>,
}

/// Drag-to-reorder for the list (ReorderState in the Kotlin file).
///
/// Pressing a row's handle picks the row up ([pick_up]). From then on the list follows that
/// pointer ([follow_held_finger]), and the row is drawn exactly under it. The row stays inside
/// the list; pushed past the top or bottom, the list scrolls instead, faster the further you
/// push. While it's held, the rows are shown in [order], a copy that changes as the held row's
/// middle passes its neighbours. Once a frame, in this order: scroll at the edges, then trade
/// places. Letting go, the row lands in its place, and only then does the queue change (once,
/// by the songs' keys).
struct ReorderState {
    list: Rc<LazyState>,
    up_next: StateFlow<Rc<Vec<QueueEntry>>>,
    on_move: Rc<dyn Fn(usize, usize)>,
    /// The order shown while a row is held or landing (and until the queue catches up).
    order: RefCell<Option<Rc<Vec<QueueEntry>>>>,
    held: RefCell<Option<Rc<Lifted>>>,
    landing: RefCell<Option<Rc<Lifted>>>,
    // Where the held row is, in the list's own coordinates (from its top edge): where it's
    // drawn, and where its place in the list is now.
    held_top: Cell<f32>,
    slot_top: Cell<f32>,
    held_index: Cell<Option<usize>>,
    /// Where the pointer is (NaN until the list has seen it), and where on the row it took hold.
    finger_y: Cell<f32>,
    grab: Cell<f32>,
    furthest_from_top: Cell<f32>,
    furthest_from_bottom: Cell<f32>,
    picked_up_top: Cell<f32>,
    last_frame_ns: Cell<i64>,
    edge_scrolling_for: Cell<f32>,
    /// Bumped on each pick-up and drop, so an old frame loop stops.
    generation: Cell<u64>,
    row_px: f32,
    edge_px: f32,
    full_speed_px: f32,
    slack_px: f32,
    max_speed_px: f32,
}

impl ReorderState {
    fn new(list: Rc<LazyState>, up_next: StateFlow<Rc<Vec<QueueEntry>>>, scale: f32, on_move: Rc<dyn Fn(usize, usize)>) -> Rc<ReorderState> {
        Rc::new(ReorderState {
            list,
            up_next,
            on_move,
            order: RefCell::new(None),
            held: RefCell::new(None),
            landing: RefCell::new(None),
            held_top: Cell::new(0.0),
            slot_top: Cell::new(0.0),
            held_index: Cell::new(None),
            finger_y: Cell::new(f32::NAN),
            grab: Cell::new(0.0),
            furthest_from_top: Cell::new(0.0),
            furthest_from_bottom: Cell::new(0.0),
            picked_up_top: Cell::new(0.0),
            last_frame_ns: Cell::new(0),
            edge_scrolling_for: Cell::new(0.0),
            generation: Cell::new(0),
            row_px: (ROW_HEIGHT * scale).round(),
            edge_px: EDGE * scale,
            full_speed_px: (EDGE + FULL_SPEED_PAST_EDGE) * scale,
            slack_px: EDGE_SLACK * scale,
            max_speed_px: MAX_EDGE_SPEED * scale,
        })
    }

    fn holding(&self) -> bool {
        self.held.borrow().is_some()
    }

    /// Nothing held, nothing landing.
    fn idle(&self) -> bool {
        self.held.borrow().is_none() && self.landing.borrow().is_none()
    }

    fn raised_of(&self, key: i64) -> Raised {
        if self.held.borrow().as_ref().is_some_and(|l| l.key == key) {
            Raised::Held
        } else if self.landing.borrow().as_ref().is_some_and(|l| l.key == key) {
            Raised::Landing
        } else {
            Raised::No
        }
    }

    /// How far the row with [key] is drawn from its place in the list (read while drawing,
    /// after this frame's layout: the place is read from it, so a scroll made this frame is
    /// already counted, as dispatchRawDelta's result is in the Kotlin code).
    fn translation_of(&self, key: i64) -> f32 {
        if self.held.borrow().as_ref().is_some_and(|l| l.key == key) {
            self.take_place_from_list(key);
            return self.held_top.get() - self.slot_top.get();
        }
        if let Some(l) = self.landing.borrow().as_ref()
            && l.key == key
        {
            return l.glide.value();
        }
        0.0
    }

    /// How picked up the row with [key] looks, 0 to 1 (read while drawing).
    fn lift_of(&self, key: i64) -> f32 {
        if let Some(l) = self.held.borrow().as_ref()
            && l.key == key
        {
            return l.lift.value();
        }
        if let Some(l) = self.landing.borrow().as_ref()
            && l.key == key
        {
            return l.lift.value();
        }
        0.0
    }

    /// The list's copy of the queue has caught up with the move: stop showing ours.
    fn clear_order(&self) {
        if self.idle() && self.order.borrow().is_some() {
            *self.order.borrow_mut() = None;
            zui::request_frame();
        }
    }

    /// The list left: a row still landing has its move made now.
    fn dispose(&self) {
        self.generation.set(self.generation.get() + 1);
        self.held.borrow_mut().take();
        let landing = self.landing.borrow_mut().take();
        if let Some(lifted) = landing {
            if let Some(job) = lifted.landing_job.borrow_mut().take() {
                job.cancel();
            }
            self.commit(&lifted);
        }
    }

    /// The handle's pointer input: a press picks the row up; everything that pointer does
    /// then is the move (the list doesn't scroll with it, the row isn't swiped or clicked).
    fn handle_input(self: &Rc<Self>, key: i64, e: &mut PointerEvent) {
        match e.kind {
            PointerKind::Press if e.button == Some(Button::Primary) && e.inside && !e.consumed => {
                if self.pick_up(key) {
                    e.consume();
                }
            }
            PointerKind::Move | PointerKind::Release if self.holding() => e.consume(),
            _ => {}
        }
    }

    /// A pointer pressed the handle of the row with [key]: picks the row up. False if it can't
    /// be (another row is held, or the song has just left the queue).
    fn pick_up(self: &Rc<Self>, key: i64) -> bool {
        if self.holding() {
            return false;
        }
        // A row still landing from the last move: its move is made now, so this one starts
        // from the queue as it really is.
        let landing = self.landing.borrow().clone();
        if let Some(l) = &landing {
            self.commit(l);
        }
        let queue = self.up_next.get();
        let Some(index) = queue.iter().position(|e| e.key == key) else {
            return false;
        };
        let hashed = hash_key(&key);
        let Some(item) = self.list.layout_info().visible.iter().find(|i| i.key == hashed).copied() else {
            return false;
        };

        // Caught while landing: it carries on from exactly where it is.
        let caught = landing.filter(|l| l.key == key);
        if let Some(c) = &caught {
            self.landing.borrow_mut().take();
            if let Some(job) = c.landing_job.borrow_mut().take() {
                job.cancel();
            }
        }
        let glide = caught.as_ref().map(|c| c.glide.value()).unwrap_or(0.0);
        let lifted = caught.unwrap_or_else(|| {
            Rc::new(Lifted {
                key,
                lift: Rc::new(Anim::new(0.0)),
                glide: Rc::new(Anim::new(0.0)),
                dropped: RefCell::new(None),
                landing_job: RefCell::new(None),
                lift_job: RefCell::new(None),
            })
        });
        lifted.glide.stop();
        self.slot_top.set(item.offset as f32);
        self.held_top.set(item.offset as f32 + glide);
        self.held_index.set(Some(index));
        *self.order.borrow_mut() = Some(queue);
        *self.held.borrow_mut() = Some(lifted.clone());
        self.finger_y.set(f32::NAN);
        self.furthest_from_top.set(self.held_top.get());
        self.furthest_from_bottom.set(self.held_top.get() + self.row_px);
        self.picked_up_top.set(self.held_top.get());
        self.last_frame_ns.set(0);
        self.edge_scrolling_for.set(0.0);
        let lift = lifted.lift.clone();
        *lifted.lift_job.borrow_mut() = Some(rt::spawn(async move {
            lift.animate_to(1.0, motion::pop()).await;
        }));
        self.generation.set(self.generation.get() + 1);
        self.schedule_frame(self.generation.get());
        zui::request_frame();
        true
    }

    /// while (held === lifted) withFrameNanos(::onFrame)
    fn schedule_frame(self: &Rc<Self>, generation: u64) {
        let this = self.clone();
        zui::anim::with_frame(move |ns| {
            if this.generation.get() != generation || !this.holding() {
                return;
            }
            this.on_frame(ns);
            this.schedule_frame(generation);
        });
    }

    /// Follows the pointer holding a row, in the list's coordinates, until it lets go. The
    /// handle takes the pointer first; this sees it after.
    fn follow_held_finger(self: &Rc<Self>, e: &mut PointerEvent) {
        if !self.holding() {
            return;
        }
        match e.kind {
            PointerKind::Move | PointerKind::Press if e.buttons.any() => {
                let y = e.position.y;
                if self.finger_y.get().is_nan() {
                    self.grab.set(y - self.held_top.get());
                }
                self.finger_y.set(y);
                e.consume();
            }
            PointerKind::Release if !e.buttons.any() => self.drop_row(),
            PointerKind::Cancel => self.drop_row(),
            _ => {}
        }
    }

    /// Let go: the row lands in its place, and then the queue changes.
    fn drop_row(self: &Rc<Self>) {
        let Some(lifted) = self.held.borrow_mut().take() else {
            return;
        };
        self.generation.set(self.generation.get() + 1);
        // A row still landing from before has had its move made (when this one was picked up).
        let old = self.landing.borrow_mut().take();
        if let Some(old) = old
            && let Some(job) = old.landing_job.borrow_mut().take()
        {
            job.cancel();
        }
        *lifted.dropped.borrow_mut() = self.order.borrow().clone();
        self.take_place_from_list(lifted.key);
        lifted.glide.snap_to(self.held_top.get() - self.slot_top.get());
        *self.landing.borrow_mut() = Some(lifted.clone());
        zui::request_frame();
        // Changing the queue takes the player a moment, so it happens once nothing is moving.
        let this = self.clone();
        let l = lifted.clone();
        let job = rt::spawn(async move {
            if let Some(job) = l.lift_job.borrow_mut().take() {
                job.cancel();
            }
            let lower = l.lift.animate_to(0.0, motion::settle());
            l.glide.animate_to(0.0, motion::settle()).await;
            lower.await;
            // Not if the row was picked up again.
            let still = this.landing.borrow().as_ref().is_some_and(|x| Rc::ptr_eq(x, &l));
            if still {
                this.landing.borrow_mut().take();
                this.commit(&l);
                // The dropped order stays on screen until the list's copy of the queue
                // matches it (see clear_order), so the old order never flashes back.
                if !this.holding() {
                    *this.order.borrow_mut() = Some(this.up_next.get());
                }
                zui::request_frame();
            }
        });
        *lifted.landing_job.borrow_mut() = Some(job);
    }

    /// Gives the queue the move [lifted] was dropped into (once).
    fn commit(&self, lifted: &Lifted) {
        let Some(dropped) = lifted.dropped.borrow_mut().take() else {
            return;
        };
        let queue = self.up_next.get();
        let Some(from) = queue.iter().position(|e| e.key == lifted.key) else {
            return;
        };
        let Some(at) = dropped.iter().position(|e| e.key == lifted.key) else {
            return;
        };
        // It goes right after the song it was dropped below (the nearest one still queued: a
        // song may have started playing meanwhile), or first.
        let queued: HashSet<i64> = queue.iter().map(|e| e.key).collect();
        let after = (0..at).rev().find(|&i| queued.contains(&dropped[i].key)).map(|i| dropped[i].key);
        let to = match after {
            None => 0,
            Some(after) => {
                let after_index = queue.iter().position(|e| e.key == after).unwrap_or(0);
                if after_index < from { after_index + 1 } else { after_index }
            }
        };
        if to != from {
            (self.on_move)(from, to);
        }
    }

    /// Once a frame while a row is held: places the row under the pointer (inside the list),
    /// scrolls if it's pushed at an edge, then lets it trade places with the rows it passed.
    fn on_frame(&self, frame_ns: i64) {
        let Some(lifted) = self.held.borrow().clone() else {
            return;
        };
        let last = self.last_frame_ns.get();
        let seconds = if last == 0 { 0.0 } else { ((frame_ns - last) as f32 / 1e9).clamp(0.0, 0.05) };
        self.last_frame_ns.set(frame_ns);
        self.take_place_from_list(lifted.key);
        if !self.finger_y.get().is_nan() {
            let (top, bottom) = self.room();
            let wanted = self.finger_y.get() - self.grab.get();
            self.held_top.set(wanted.clamp(top, top.max(bottom - self.row_px)));
            let speed = self.edge_speed(wanted, top, bottom, seconds);
            if speed != 0.0 && seconds > 0.0 {
                // dispatchRawDelta: only as far as the list can go.
                let delta = speed * seconds;
                let can = if delta > 0.0 { self.list.can_scroll_forward() } else { self.list.can_scroll_backward() };
                if can {
                    self.list.scroll_by(delta);
                }
            }
        }
        self.trade_places(lifted.key);
    }

    /// Where the held row's place is, from the list (once the list shows the current order).
    fn take_place_from_list(&self, key: i64) {
        let hashed = hash_key(&key);
        let info = self.list.layout_info();
        if let Some(item) = info.visible.iter().find(|i| i.key == hashed)
            && Some(item.index) == self.held_index.get()
        {
            self.slot_top.set(item.offset as f32);
        }
    }

    /// The room the held row has: the list between its top and bottom padding (and wherever
    /// it was picked up), or less when the songs don't fill it. In the list's coordinates.
    fn room(&self) -> (f32, f32) {
        let info = self.list.layout_info();
        let before = info.before_padding as f32;
        let mut top = before.min(self.picked_up_top.get());
        let mut bottom = ((info.viewport.1 - info.after_padding) as f32).max(self.picked_up_top.get() + self.row_px);
        if let Some(first) = info.visible.first()
            && first.index == 0
        {
            top = top.max(first.offset as f32);
        }
        if let Some(last) = info.visible.last()
            && last.index + 1 == info.total
        {
            bottom = bottom.min((last.offset + last.size) as f32);
        }
        (top, bottom)
    }

    /// How fast the list scrolls by itself (px a second; positive is down the list), with the
    /// row wanting to be at [wanted_top].
    fn edge_speed(&self, wanted_top: f32, top: f32, bottom: f32, seconds: f32) -> f32 {
        let wanted_bottom = wanted_top + self.row_px;
        self.furthest_from_top.set(self.furthest_from_top.get().max(wanted_top));
        self.furthest_from_bottom.set(self.furthest_from_bottom.get().min(wanted_bottom));
        let up_from = (top + self.edge_px).min(self.furthest_from_top.get() - self.slack_px);
        let down_from = (bottom - self.edge_px).max(self.furthest_from_bottom.get() + self.slack_px);
        let into = if wanted_top < up_from {
            wanted_top - up_from
        } else if wanted_bottom > down_from {
            wanted_bottom - down_from
        } else {
            0.0
        };
        if into == 0.0 {
            self.edge_scrolling_for.set(0.0);
            return 0.0;
        }
        self.edge_scrolling_for.set(self.edge_scrolling_for.get() + seconds);
        let depth = (into.abs() / self.full_speed_px).min(1.0);
        let ease_in = 0.35 + 0.65 * (self.edge_scrolling_for.get() / EDGE_EASE_IN_SECONDS).min(1.0);
        into.signum() * self.max_speed_px * depth * depth * ease_in
    }

    /// Once the held row's middle passes a neighbour (by [SWAP_MARGIN]), they trade places.
    fn trade_places(&self, key: i64) {
        let Some(current) = self.order.borrow().clone() else {
            return;
        };
        let Some(held_index) = self.held_index.get() else {
            return;
        };
        let info = self.list.layout_info();
        let visible: Vec<ItemInfo> = info.visible.clone();
        let before = info.before_padding as f32;
        let total = info.total;
        drop(info);
        if visible.is_empty() || total != current.len() {
            return;
        }
        // The list hasn't laid out the last move yet.
        let first = visible[0];
        if current.get(first.index).map(|e| hash_key(&e.key)) != Some(first.key) {
            return;
        }
        let hashed = hash_key(&key);
        if let Some(it) = visible.iter().find(|i| i.key == hashed)
            && it.index != held_index
        {
            return;
        }
        // In the list's item positions (they start after the top padding).
        let middle = self.held_top.get() - before + self.row_px / 2.0;
        let place_middle = self.slot_top.get() - before + self.row_px / 2.0;
        let margin = self.row_px * SWAP_MARGIN;
        let offset = |i: &ItemInfo| i.offset as f32 - before;
        let mut target: Option<ItemInfo> = None;
        if middle > place_middle {
            // Down: the furthest row it has passed.
            for item in &visible {
                if item.index > held_index && middle > offset(item) + margin {
                    target = Some(*item);
                }
            }
        } else if middle < place_middle {
            for item in visible.iter().rev() {
                if item.index < held_index && middle < offset(item) + item.size as f32 - margin {
                    target = Some(*item);
                }
            }
        }
        let Some(to) = target else { return };
        let down = to.index > held_index;
        let mut order = (*current).clone();
        let moved = order.remove(held_index);
        order.insert(to.index, moved);
        *self.order.borrow_mut() = Some(Rc::new(order));
        self.slot_top.set(before + if down { offset(&to) + to.size as f32 - self.row_px } else { offset(&to) });
        self.held_index.set(Some(to.index));
        // The list keeps its first row where it is by default, following it if it moves; the
        // rows here only trade places, so it must stay put whichever rows they are.
        self.list.pin_scroll();
    }
}

/// Whether two lists hold the same queue items in the same order.
fn same_order(a: &[QueueEntry], b: &[QueueEntry]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.key == y.key)
}
