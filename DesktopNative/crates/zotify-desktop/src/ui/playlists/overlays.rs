//! Whichever playlist menu or dialog is open (PlaylistOverlays.kt). A song's menu also has like /
//! unlike.

use std::cell::RefCell;
use std::rc::Rc;

use zotify_core::data::models::{Playlist, Song};
use zotify_core::data::playlist_editor::is_reserved_playlist_name;
use zui::Color;
use zui::anim::Spec;
use zui::geom::{Point, Rect};
use zui::input::PointerKind;
use zui::lazy::LazyState;
use zui::modifier::{Align, Arrangement, Modifier};
use zui::paint::{Blend, Brush, Shape};
use zui::textfield::TextFieldState;
use zui::transition::Change;
use zui::tree::{Overflow, TextAlign, TextSpec};
use zui::ui::{LazyConfig, Ui};

use crate::assets::Icon;
use crate::ui::back::back_handler;
use crate::ui::components::accent::{accent, vividness};
use crate::ui::components::buttons::{primary_button, secondary_button};
use crate::ui::components::cover_art::{CoverOptions, cover_art};
use crate::ui::components::fields::{ZFieldOptions, z_text_field};
use crate::ui::components::menu::menu_host;
use crate::ui::components::pressable::pressable;
use crate::ui::components::rows::song_count;
use crate::ui::images::Images;
use crate::ui::playlists::actions::{PlaylistActions, PlaylistDialog};
use crate::ui::theme::{colors, motion, typography};

/// Shows whichever playlist menu or dialog is open.
#[track_caller]
pub fn playlist_overlays(
    ui: &mut Ui,
    images: &Rc<Images>,
    actions: &Rc<PlaylistActions>,
    is_liked: &dyn Fn(&str) -> bool,
    on_toggle_like: Rc<dyn Fn(&Song)>,
    on_add_to_queue: Rc<dyn Fn(&Song)>,
) {
    let dialog = actions.dialog.get();
    // A menu's action takes effect at once (often opening a dialog or a toast) while the menu
    // fades away, rather than waiting for it.
    let menu = dialog.clone().filter(|d| d.is_menu());
    let a = actions.clone();
    menu_host(
        ui,
        menu,
        |m| match m {
            PlaylistDialog::SongMenu { at, .. } | PlaylistDialog::PlaylistMenu { at, .. } => *at,
            _ => None,
        },
        Rc::new(move || a.close_menu()),
        300.0,
        |ui, m| match m {
            // Liked or not for the menu shown, also the last one while it fades away.
            PlaylistDialog::SongMenu { song, spot, .. } => {
                song_menu(ui, images, actions, song, spot.clone(), is_liked(&song.id), on_toggle_like.clone(), on_add_to_queue.clone())
            }
            PlaylistDialog::PlaylistMenu { id, name, .. } => playlist_menu(ui, actions, id, name),
            _ => {}
        },
    );
    dialog_host(ui, actions, dialog.filter(|d| !d.is_menu()));
}

/// The dialogs (name a playlist, confirm a delete…), drawn in the app itself: the window dims
/// as the card springs up out of the middle; on the way out it sinks back and fades.
#[track_caller]
fn dialog_host(ui: &mut Ui, actions: &Rc<PlaylistActions>, target: Option<PlaylistDialog>) {
    // The last one stays on screen while it animates away.
    let last: Rc<RefCell<Option<PlaylistDialog>>> = ui.remember(|| RefCell::new(None));
    if target.is_some() {
        *last.borrow_mut() = target.clone();
    }
    let shown = target.is_some();
    let Some(dialog) = target.or_else(|| last.borrow().clone()) else {
        return;
    };
    let a = actions.clone();
    let dismiss: Rc<dyn Fn()> = Rc::new(move || {
        if !a.saving.get() {
            a.dismiss();
        }
    });
    let d = dismiss.clone();
    back_handler(ui, shown, move || d());

    // A faint glow of the accent in the dimming, round where the dialog sits (the middle).
    let glow = accent(ui);
    let strength = 0.22 * (0.6 + 0.4 * vividness(glow));
    let scale = ui.scale();
    ui.boxed(Modifier::new().fill_max_size(), Align::TOP_START, |ui| {
        let d = dismiss.clone();
        // MutableTransitionState(false): every dialog comes in, the first one too.
        ui.animated_visibility_from(
            false,
            shown,
            &Change::none().fade(motion::fade_in(240, 0)),
            &Change::none().fade(motion::fade_out(220)),
            Modifier::new().fill_max_size(),
            |ui| {
                let dim = Modifier::new().fill_max_size().background(Color::BLACK.with_alpha(0.62)).draw_behind(move |d| {
                    let (w, h) = d.size;
                    let brush = Brush::Radial {
                        colors: vec![glow.with_alpha(strength), glow.with_alpha(strength * 0.45), Color::TRANSPARENT],
                        stops: Some(vec![0.0, 0.45, 1.0]),
                        center: Some(Point::new(w / 2.0, h / 2.0)),
                        radius: 380.0 * scale,
                    };
                    d.rect_brush(&brush, Rect::new(0.0, 0.0, w, h), Blend::SrcOver);
                });
                ui.leaf(dim.pointer_input(move |e| {
                    // detectTapGestures: a press and a release on the dimming.
                    match e.kind {
                        PointerKind::Press if e.inside => e.consume(),
                        PointerKind::Release if e.inside && !e.consumed => {
                            e.consume();
                            d();
                        }
                        _ => {}
                    }
                }));
            },
        );
        let enter = Change::none().fade(motion::fade_in(200, 0)).scale(motion::pop(), 0.86).slide_v(motion::pop().with_threshold(1.0), |h| h / 10);
        let exit = Change::none().fade(Spec::tween(110, 0, zui::anim::Easing::Linear)).scale(Spec::tween(160, 0, motion::emphasized_accelerate()), 0.94);
        ui.animated_visibility_from(false, shown, &enter, &exit, Modifier::new().align(Align::CENTER), |ui| {
            dialog_content(ui, &dialog, actions);
        });
    });
}

#[track_caller]
fn dialog_content(ui: &mut Ui, dialog: &PlaylistDialog, actions: &Rc<PlaylistActions>) {
    match dialog {
        PlaylistDialog::SongMenu { .. } | PlaylistDialog::PlaylistMenu { .. } => {}
        PlaylistDialog::NewPlaylist { with_song } => {
            let a = actions.clone();
            let song = with_song.clone();
            ui.key(&"new", |ui| name_dialog(ui, "New playlist", "Create", "", actions, Rc::new(move |name: &str| a.create(name, song.clone()))));
        }
        PlaylistDialog::Rename { id, name } => {
            let a = actions.clone();
            let id2 = id.clone();
            ui.key(&("rename", id.as_str()), |ui| name_dialog(ui, "Rename playlist", "Save", name, actions, Rc::new(move |n: &str| a.rename(id2.clone(), n))));
        }
        PlaylistDialog::ConfirmDelete { id, name } => delete_dialog(ui, id, name, actions),
    }
}

/// A song's menu: like or unlike it, add it to the top of the queue, remove it from this
/// playlist, or add it to any playlist (or a new one).
#[track_caller]
#[allow(clippy::too_many_arguments)]
fn song_menu(
    ui: &mut Ui,
    images: &Rc<Images>,
    actions: &Rc<PlaylistActions>,
    song: &Song,
    spot: Option<crate::ui::playlists::actions::PlaylistSpot>,
    liked: bool,
    on_toggle_like: Rc<dyn Fn(&Song)>,
    on_add_to_queue: Rc<dyn Fn(&Song)>,
) {
    song_header(ui, images, song);
    divider(ui, Modifier::new().padding_v(4.0));
    let (a, s) = (actions.clone(), song.clone());
    action_row(
        ui,
        if liked { Icon::Favorite } else { Icon::FavoriteBorder },
        if liked { "Remove from Liked Songs" } else { "Add to Liked Songs" },
        colors::TEXT_PRIMARY,
        false,
        Rc::new(move || {
            a.close_menu();
            on_toggle_like(&s);
        }),
    );
    let (a, s) = (actions.clone(), song.clone());
    action_row(
        ui,
        Icon::QueueMusic,
        "Add to queue",
        colors::TEXT_PRIMARY,
        false,
        Rc::new(move || {
            a.close_menu();
            on_add_to_queue(&s);
        }),
    );
    if let Some(spot) = spot.clone() {
        let a = actions.clone();
        action_row(ui, Icon::PlaylistRemove, "Remove from this playlist", colors::TEXT_PRIMARY, false, Rc::new(move || a.remove(spot.clone())));
    }
    ui.text("Add to playlist", typography::LABEL_MEDIUM, colors::TEXT_SECONDARY, Modifier::new().padding4(18.0, 10.0, 0.0, 4.0));
    let (a, s) = (actions.clone(), song.clone());
    action_row(ui, Icon::Add, "New playlist", colors::TEXT_PRIMARY, true, Rc::new(move || a.start_new_playlist(Some(s.clone()))));
    let playlists = actions.playlists.get();
    let error = actions.playlists_error.get();
    if let Some(error) = error {
        ui.text(error.summary(), typography::BODY_MEDIUM, colors::ERROR, Modifier::new().padding_hv(18.0, 12.0));
    } else if let Some(list) = playlists {
        let state: Rc<LazyState> = (*ui.remember(|| Rc::new(LazyState::new(0, 0)))).clone();
        let current = spot.map(|s| s.playlist_id);
        let (images, actions, song) = (images.clone(), actions.clone(), song.clone());
        ui.lazy(LazyConfig::column(&state), Modifier::new().height_in(0.0, 264.0), |scope| {
            scope.items(
                &list[..],
                |p| p.id.clone(),
                move |ui, playlist| {
                    let (a, s, p) = (actions.clone(), song.clone(), playlist.clone());
                    playlist_choice(ui, &images, playlist, current.as_deref() == Some(playlist.id.as_str()), Rc::new(move || a.add(s.clone(), p.clone())));
                },
            );
        });
    } else {
        ui.boxed(Modifier::new().fill_max_width().padding(18.0), Align::CENTER, |ui| {
            ui.progress_indicator(colors::TEXT_SECONDARY, 2.0, Modifier::new().size(22.0));
        });
    }
    ui.spacer(Modifier::new().height(4.0));
}

/// A playlist's menu: rename or delete it.
#[track_caller]
fn playlist_menu(ui: &mut Ui, actions: &Rc<PlaylistActions>, id: &str, name: &str) {
    ui.text_spec(
        TextSpec {
            text: Rc::from(name),
            style: typography::TITLE_MEDIUM,
            color: colors::TEXT_PRIMARY,
            max_lines: 2,
            overflow: Overflow::Ellipsis,
            soft_wrap: true,
            align: TextAlign::Start,
            auto_size: None,
        },
        Modifier::new().padding4(18.0, 10.0, 18.0, 10.0),
    );
    divider(ui, Modifier::new().padding_bottom(4.0));
    let (a, i, n) = (actions.clone(), id.to_string(), name.to_string());
    action_row(ui, Icon::Edit, "Rename", colors::TEXT_PRIMARY, false, Rc::new(move || a.start_rename(i.clone(), n.clone())));
    let (a, i, n) = (actions.clone(), id.to_string(), name.to_string());
    action_row(ui, Icon::Delete, "Delete playlist", colors::ERROR, false, Rc::new(move || a.start_delete(i.clone(), n.clone())));
}

/// HorizontalDivider: a 1 dp hairline across.
#[track_caller]
fn divider(ui: &mut Ui, modifier: Modifier) {
    ui.leaf(modifier.fill_max_width().height(1.0).background(colors::HAIRLINE));
}

#[track_caller]
fn song_header(ui: &mut Ui, images: &Rc<Images>, song: &Song) {
    ui.row(Modifier::new().padding_hv(18.0, 10.0), Arrangement::Start, Align::CENTER, |ui| {
        cover_art(ui, images, song.cover_art_id.as_deref(), CoverOptions::new(44.0), Modifier::new());
        ui.spacer(Modifier::new().width(12.0));
        ui.column(Modifier::new().weight(1.0), Arrangement::Start, Align::TOP_START, |ui| {
            ui.text_line(song.title.as_str(), typography::TITLE_MEDIUM, colors::TEXT_PRIMARY, Modifier::new());
            ui.text_line(song.artist.as_str(), typography::BODY_SMALL, colors::TEXT_SECONDARY, Modifier::new());
        });
    });
}

/// One action in a menu. With [tile], the icon sits in a square like a playlist cover.
#[track_caller]
fn action_row(ui: &mut Ui, icon: Icon, text: &str, color: Color, tile: bool, on_click: Rc<dyn Fn()>) {
    let m = menu_row(ui, Modifier::new().fill_max_width(), on_click).padding_hv(18.0, if tile { 6.0 } else { 11.0 });
    ui.row(m, Arrangement::Start, Align::CENTER, |ui| {
        if tile {
            let shape = Shape::rounded(8.0);
            let t = Modifier::new().size(44.0).clip(shape).background(colors::SURFACE3).border(1.0, colors::HAIRLINE, shape);
            ui.boxed(t, Align::CENTER, |ui| {
                ui.icon(&icon.vector(), color, Modifier::new().size(22.0));
            });
            ui.spacer(Modifier::new().width(12.0));
        } else {
            ui.icon(&icon.vector(), color, Modifier::new().size(20.0));
            ui.spacer(Modifier::new().width(16.0));
        }
        ui.text(text, typography::BODY_LARGE, color, Modifier::new());
    });
}

#[track_caller]
fn playlist_choice(ui: &mut Ui, images: &Rc<Images>, playlist: &Playlist, is_current: bool, on_click: Rc<dyn Fn()>) {
    let m = menu_row(ui, Modifier::new().fill_max_width(), on_click).padding_hv(18.0, 6.0);
    ui.row(m, Arrangement::Start, Align::CENTER, |ui| {
        cover_art(
            ui,
            images,
            playlist.cover_art_id.as_deref(),
            CoverOptions::new(44.0).placeholder(Icon::QueueMusic).version(playlist.changed.clone()),
            Modifier::new(),
        );
        ui.spacer(Modifier::new().width(12.0));
        ui.column(Modifier::new().weight(1.0), Arrangement::Start, Align::TOP_START, |ui| {
            ui.text_line(playlist.name.as_str(), typography::BODY_LARGE, colors::TEXT_PRIMARY, Modifier::new());
            let count = song_count(playlist.song_count);
            let text = if is_current { format!("This playlist · {count}") } else { count };
            ui.text(text, typography::BODY_SMALL, colors::TEXT_SECONDARY, Modifier::new());
        });
    });
}

/// Asks for a playlist name (new or renamed).
#[track_caller]
fn name_dialog(ui: &mut Ui, title: &str, confirm_text: &str, initial_name: &str, actions: &Rc<PlaylistActions>, on_confirm: Rc<dyn Fn(&str)>) {
    let initial = initial_name.to_string();
    let name: Rc<TextFieldState> = (*ui.remember(|| TextFieldState::new(&initial))).clone();
    let saving = actions.saving.get();
    let clean = name.get().trim().to_string();
    // "Downloads" is the phone's downloaded songs, so no playlist can take that name.
    let reserved = is_reserved_playlist_name(&clean) && clean != initial_name.trim();
    let can_save = !clean.is_empty() && clean != initial_name.trim() && !reserved && !saving;
    dialog_card(ui, |ui| {
        // Inside the dialog, so the field exists by the time it's focused.
        let id = name.focus_id();
        ui.launched_effect(&(), move || async move { zui::focus(id) });
        ui.text(title, typography::HEADLINE_SMALL, colors::TEXT_PRIMARY, Modifier::new());
        ui.spacer(Modifier::new().height(20.0));
        let (submit_name, confirm) = (clean.clone(), on_confirm.clone());
        z_text_field(
            ui,
            &name,
            ZFieldOptions {
                label: "Playlist name".to_string(),
                icon: Icon::QueueMusic,
                enabled: !saving,
                secure: false,
                revealed: false,
                on_submit: Some(Rc::new(move || {
                    if can_save {
                        confirm(&submit_name)
                    }
                })),
            },
            Modifier::new(),
            None,
        );
        if reserved {
            ui.text(
                format!("“{clean}” is kept for the phone's downloaded songs. Pick another name."),
                typography::BODY_MEDIUM,
                colors::TEXT_SECONDARY,
                Modifier::new().padding_top(12.0),
            );
        } else {
            dialog_error(ui, actions);
        }
        ui.spacer(Modifier::new().height(24.0));
        let a = actions.clone();
        let confirm = on_confirm.clone();
        let value = clean.clone();
        dialog_buttons(ui, confirm_text, can_save, saving, Rc::new(move || a.dismiss()), Rc::new(move || confirm(&value)));
    });
}

#[track_caller]
fn delete_dialog(ui: &mut Ui, id: &str, name: &str, actions: &Rc<PlaylistActions>) {
    let saving = actions.saving.get();
    dialog_card(ui, |ui| {
        ui.text("Delete playlist?", typography::HEADLINE_SMALL, colors::TEXT_PRIMARY, Modifier::new());
        ui.spacer(Modifier::new().height(10.0));
        ui.text(
            format!("“{name}” will be deleted from Navidrome. The songs stay in your library."),
            typography::BODY_MEDIUM,
            colors::TEXT_SECONDARY,
            Modifier::new(),
        );
        dialog_error(ui, actions);
        ui.spacer(Modifier::new().height(24.0));
        let (a, b) = (actions.clone(), actions.clone());
        let (i, n) = (id.to_string(), name.to_string());
        dialog_buttons(ui, "Delete", !saving, saving, Rc::new(move || a.dismiss()), Rc::new(move || b.delete(i.clone(), n.clone())));
    });
}

#[track_caller]
fn dialog_card(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    let shape = Shape::rounded(28.0);
    let m = Modifier::new()
        .padding_h(24.0)
        .width_in(0.0, 420.0)
        .fill_max_width()
        .shadow_colored(32.0, shape, Color::BLACK, Color::BLACK)
        .clip(shape)
        .background(colors::SURFACE2)
        .border(1.0, colors::HAIRLINE, shape)
        // Presses on the card stay on the card (they don't reach the dimming behind it).
        .pointer_input(|e| {
            if matches!(e.kind, PointerKind::Press | PointerKind::Release) && e.inside {
                e.consume();
            }
        })
        .padding(24.0);
    ui.column(m, Arrangement::Start, Align::TOP_START, content);
}

#[track_caller]
fn dialog_error(ui: &mut Ui, actions: &Rc<PlaylistActions>) {
    let Some(error) = actions.dialog_error.get() else {
        return;
    };
    ui.text(error.summary(), typography::BODY_MEDIUM, colors::ERROR, Modifier::new().padding_top(12.0));
}

#[track_caller]
fn dialog_buttons(ui: &mut Ui, confirm_text: &str, confirm_enabled: bool, saving: bool, on_cancel: Rc<dyn Fn()>, on_confirm: Rc<dyn Fn()>) {
    ui.row(Modifier::new(), Arrangement::spaced_by(12.0), Align::TOP_START, |ui| {
        secondary_button(ui, "Cancel", Modifier::new().weight(1.0), None, 50.0, move || on_cancel());
        primary_button(ui, confirm_text, Modifier::new().weight(1.0).height(50.0), None, saving, confirm_enabled, move || on_confirm());
    });
}

/// A row in a menu: lights up under the mouse, and presses in like everything else.
#[track_caller]
fn menu_row(ui: &mut Ui, modifier: Modifier, on_click: Rc<dyn Fn()>) -> Modifier {
    let hovered = ui.state(|| false);
    let cell = ui.remember(|| std::cell::Cell::new(false));
    let on = hovered.get();
    let highlight = ui
        .animate_color(if on { Color::WHITE.with_alpha(0.06) } else { Color::TRANSPARENT }, if on { motion::fade_in(60, 0) } else { motion::fade_in(220, 0) });
    let h = hovered.clone();
    let m = modifier.hoverable(&cell, move |v| h.set(v));
    let m = pressable(ui, m, true, 0.98, move || on_click());
    m.background(highlight)
}
