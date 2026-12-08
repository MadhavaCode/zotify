//! Home (HomeScreen.kt): search, shuffle everything, rows of albums and every song in the
//! library.

use std::rc::Rc;

use zotify_core::data::models::Song;
use zotify_core::playback::source::QueueSource;
use zotify_core::playback::state::PlayerState;
use zui::Color;
use zui::geom::{Point, Rect};
use zui::lazy::{ItemAnimation, LazyState};
use zui::modifier::{Align, Arrangement, Modifier, PaddingValues};
use zui::paint::{Blend, Brush};
use zui::transition::Change;
use zui::ui::{LazyConfig, Ui};

use crate::assets::Icon;
use crate::ui::back::back_handler;
use crate::ui::components::accent::{accent, vividness};
use crate::ui::components::buttons::shuffle_button;
use crate::ui::components::chrome::{SCREEN_GUTTER, ambient_glow, compact_top_bar, large_title};
use crate::ui::components::fields::search_field;
use crate::ui::components::page_light::{self, PageLight};
use crate::ui::components::rows::{WideLists, album_tile, section_title, song_row};
use crate::ui::components::shelf::shelf;
use crate::ui::components::state_views::{error_view, loading_more, message_view, song_row_skeletons};
use crate::ui::home::header::account_button;
use crate::ui::home::view_model::{HomeViewModel, subtitle_for};
use crate::ui::images::Images;
use crate::ui::navigation::kept;
use crate::ui::theme::{colors, motion};

/// Shuffle's width beside the search field.
const SHUFFLE_WIDTH: f32 = 168.0;

pub struct HomeProps {
    pub player: PlayerState,
    pub source: QueueSource,
    pub shuffle_starting: bool,
    pub username: String,
    pub server: String,
    pub on_song_more: Rc<dyn Fn(Song, Option<Point>)>,
    pub on_open_album: Rc<dyn Fn(String)>,
    pub on_sign_out: Rc<dyn Fn()>,
    pub on_quit: Rc<dyn Fn()>,
    pub bottom_padding: f32,
    pub scroll_to_top: u32,
    /// Goes up each time Ctrl+F asks for the search field.
    pub focus_search: u32,
    /// Goes up each time F5 asks for a fresh look at the library.
    pub refresh_requests: u32,
}

fn shelf_item_animation() -> ItemAnimation {
    ItemAnimation { fade_in: Some(motion::fade_in(360, 0)), placement: Some(motion::settle().with_threshold(1.0)), fade_out: Some(motion::fade_out(150)) }
}

fn tile_item_animation() -> ItemAnimation {
    ItemAnimation { fade_in: Some(motion::fade_in(300, 0)), placement: Some(motion::settle().with_threshold(1.0)), fade_out: Some(motion::fade_out(140)) }
}

#[track_caller]
pub fn home_screen(ui: &mut Ui, images: &Rc<Images>, vm: &Rc<HomeViewModel>, p: HomeProps) {
    let state = vm.state.get();
    let list_state: Rc<LazyState> = (*kept(ui, "home.list", || Rc::new(LazyState::new(0, 0)))).clone();
    let wide = ui.local::<WideLists>().map(|w| w.0).unwrap_or(false);

    // The search field's text (snapshotFlow on it).
    let typed = vm.search_text.get();
    if typed != state.query {
        let v = vm.clone();
        ui.side_effect(move || v.on_query_change(typed));
    }

    // Esc: the first leaves the search field (it keeps the search), the next clears it.
    let st = vm.search_text.clone();
    back_handler(ui, !state.query.trim().is_empty(), move || st.clear());

    // Back on Home: "Recently played" and "Most played" may have changed.
    let v = vm.clone();
    ui.launched_effect(&(), move || async move { v.refresh_played_shelves() });

    // Scrolling the list puts the text cursor away.
    if list_state.is_scroll_in_progress() && vm.search_text.is_focused() {
        ui.side_effect(zui::clear_focus);
    }
    // Clicking Home while on Home goes back to the top.
    let (ls, top) = (list_state.clone(), p.scroll_to_top);
    ui.launched_effect(&("top", top), move || async move {
        if top > 0 {
            ls.animate_scroll_to_item(0);
        }
    });
    let (v, refresh) = (vm.clone(), p.refresh_requests);
    ui.launched_effect(&("refresh", refresh), move || async move {
        if refresh > 0 {
            v.refresh();
        }
    });
    // Ctrl+F: up to the search field, ready to type.
    let (ls, focus, id) = (list_state.clone(), p.focus_search, vm.search_text.focus_id());
    ui.launched_effect(&("focus", focus), move || async move {
        if focus > 0 {
            // animateScrollToItem suspends until it's there; only then the field takes focus
            // (otherwise "scrolling puts the cursor away" would take it straight back).
            ls.animate_scroll_to_item(0);
            while ls.is_scroll_in_progress() {
                zui::anim::next_frame().await;
            }
            zui::focus(id);
        }
    });
    // Load the next page when the list gets close to the end.
    {
        let info = list_state.layout_info();
        let last = info.visible.last().map(|i| i.index).unwrap_or(0);
        let total = info.total;
        if total > 0 && last + 12 >= total {
            let v = vm.clone();
            ui.side_effect(move || v.load_more());
        }
    }

    let list_bottom = (0.0f32 + 16.0).max(p.bottom_padding);
    // Collapse to a compact top bar once the big title scrolls away.
    let collapsed = list_state.first_visible_index() >= 1;
    // The shuffle button is about the whole library: it's "on" while that's what's shuffling.
    let shuffle_on = p.player.shuffle && matches!(p.source, QueueSource::Library { genre: None, .. }) && p.player.now_playing.is_some();

    ui.boxed(Modifier::new().fill_max_size().background(colors::BLACK), Align::TOP_START, |ui| {
        let accent = accent(ui);
        let ls = list_state.clone();
        // Vivid covers get a stronger wash; muted ones stay subtle so it never looks muddy.
        let strength = (if p.player.now_playing.is_some() { 0.40 } else { 0.18 }) * (0.45 + 0.55 * vividness(accent));
        let page = page_light::page_of(ui);
        ambient_glow(
            ui,
            accent,
            strength,
            Modifier::new().fill_max_width().height(460.0).graphics_layer(move |l, _| {
                // The glow fades as you scroll down.
                let first = ls.first_visible_index();
                // firstVisibleItemScrollOffset is in pixels, as in the Kotlin formula.
                let alpha = if first > 1 { 0.0 } else { 1.0 - (first as f32 * 300.0 + ls.first_visible_offset() as f32) / 700.0 };
                l.alpha = alpha.clamp(0.0, 1.0);
                page_light::publish(page, PageLight { color: accent, strength: strength * l.alpha, height: 460.0 });
            }),
        );

        let config = LazyConfig::column(&list_state).padding(PaddingValues { start: 0.0, top: 0.0, end: 0.0, bottom: list_bottom });
        let shelves = vm.shelves.get();
        let images = images.clone();
        let vm2 = vm.clone();
        let p = &p;
        let state = &state;
        ui.lazy(config, Modifier::new().fill_max_size(), |scope| {
            let (sign_out, quit) = (p.on_sign_out.clone(), p.on_quit.clone());
            let (username, server) = (p.username.clone(), p.server.clone());
            let subtitle = subtitle_for(state).unwrap_or_default();
            scope.item(&"title", move |ui| {
                let (u, s, so, q) = (username.clone(), server.clone(), sign_out.clone(), quit.clone());
                let mut trailing = move |ui: &mut Ui| account_button(ui, &u, &s, so.clone(), q.clone());
                large_title(ui, "Home", Some(&subtitle), Modifier::new(), Some(&mut trailing));
            });
            // A wide page has the search and Shuffle side by side; a narrow one stacks them.
            let side_by_side = wide;
            let show_shuffle = state.query.trim().is_empty() && state.error.is_none();
            let shuffle_starting = p.shuffle_starting;
            let source = p.source.clone();
            let now_id = p.player.now_playing.as_ref().map(|n| n.song_id.clone());
            let v = vm2.clone();
            let shuffle: Rc<dyn Fn(&mut Ui, Modifier)> = Rc::new(move |ui: &mut Ui, modifier: Modifier| {
                let (v, source, now_id) = (v.clone(), source.clone(), now_id.clone());
                shuffle_button(ui, shuffle_on, shuffle_starting, modifier, false, move || {
                    zui::clear_focus();
                    v.toggle_shuffle(shuffle_on, &source, now_id.as_deref());
                });
            });
            let (search, sh) = (vm2.search_text.clone(), shuffle.clone());
            scope.item(&"search", move |ui| {
                ui.column(Modifier::new(), Arrangement::Start, Align::TOP_START, |ui| {
                    // The same gap as under Library's title, so both pages line up.
                    ui.spacer(Modifier::new().height(28.0));
                    ui.row(Modifier::new(), Arrangement::Start, Align::CENTER, |ui| {
                        search_field(ui, &search, "Search songs, artists, albums", Modifier::new().weight(1.0));
                        if side_by_side {
                            let enter = Change::none().fade(motion::fade_in(260, 0)).size_h(motion::settle().with_threshold(1.0), 1.0);
                            let exit = Change::none().fade(motion::fade_out(150)).size_h(motion::settle().with_threshold(1.0), 1.0);
                            let sh = sh.clone();
                            ui.animated_visibility(show_shuffle, &enter, &exit, Modifier::new(), move |ui| {
                                // The search field keeps its own gutter on its right; this moves
                                // into it, leaving a 12 dp gap, and keeps the page's gutter after it.
                                sh(ui, Modifier::new().offset(12.0 - SCREEN_GUTTER, 0.0).padding_end(SCREEN_GUTTER - 12.0).width(SHUFFLE_WIDTH).height(52.0));
                            });
                        }
                    });
                });
            });
            let rows_follow = state.query.trim().is_empty() && shelves.iter().any(|s| !s.albums.is_empty());
            let sh = shuffle.clone();
            scope.item(&"shuffle", move |ui| {
                ui.column(Modifier::new(), Arrangement::Start, Align::TOP_START, |ui| {
                    if !side_by_side {
                        let enter = Change::none().fade(motion::fade_in(260, 0)).size_v(motion::settle().with_threshold(1.0), 1.0);
                        let exit = Change::none().fade(motion::fade_out(150)).size_v(motion::settle().with_threshold(1.0), 1.0);
                        let sh = sh.clone();
                        ui.animated_visibility(show_shuffle, &enter, &exit, Modifier::new(), move |ui| {
                            sh(ui, Modifier::new().fill_max_width().padding4(SCREEN_GUTTER, 14.0, SCREEN_GUTTER, 0.0));
                        });
                    }
                    // Album rows bring their own space above (their titles).
                    ui.spacer(Modifier::new().height(if rows_follow { 0.0 } else { 24.0 }));
                });
            });

            // Rows of albums, then all songs (not while searching).
            let browsing = state.query.trim().is_empty() && state.songs_query.trim().is_empty() && state.error.is_none();
            if browsing {
                for s in shelves.iter().filter(|s| !s.albums.is_empty()) {
                    let (s, images, open) = (s.clone(), images.clone(), p.on_open_album.clone());
                    scope.item(&("shelf", s.kind), move |ui| {
                        // Shelves arrive on their own; they fade in, and the songs below glide
                        // down to make room.
                        let (albums, images, open) = (s.albums.clone(), images.clone(), open.clone());
                        shelf(ui, s.title, Modifier::new().animate_item(shelf_item_animation()), move |row| {
                            for album in albums.iter() {
                                let (images, open, album) = (images.clone(), open.clone(), album.clone());
                                row.item(&album.id.clone(), move |ui| {
                                    let (open, id) = (open.clone(), album.id.clone());
                                    // A row that changes (e.g. something new played) eases into its new order.
                                    album_tile(ui, &images, &album, false, Modifier::new().animate_item(tile_item_animation()).width(168.0), move || {
                                        open(id.clone())
                                    });
                                });
                            }
                        });
                    });
                }
                if shelves.iter().any(|s| !s.albums.is_empty()) {
                    scope.item(&"songsTitle", |ui| section_title(ui, "All songs", Modifier::new().animate_item(shelf_item_animation())));
                }
            }

            if state.loading {
                scope.item(&"skeleton", |ui| {
                    let m = Modifier::new().animate_item(ItemAnimation { fade_in: None, placement: None, fade_out: Some(motion::fade_out(160)) });
                    ui.boxed(m, Align::TOP_START, |ui| song_row_skeletons(ui, 9));
                });
            } else if let Some(error) = state.error.clone() {
                let (v, so) = (vm2.clone(), p.on_sign_out.clone());
                scope.item(&"error", move |ui| {
                    let v = v.clone();
                    error_view(ui, &error, Rc::new(move || v.retry()), so.clone());
                });
            } else if state.songs.is_empty() && !state.songs_query.trim().is_empty() {
                let q = state.songs_query.trim().to_string();
                scope.item(&"noResults", move |ui| {
                    message_view(ui, Icon::SearchOff, "No results", &format!("Nothing matches “{q}”."), Modifier::new(), colors::TEXT_SECONDARY, None);
                });
            } else if state.songs.is_empty() {
                let v = vm2.clone();
                scope.item(&"empty", move |ui| {
                    let v = v.clone();
                    message_view(
                        ui,
                        Icon::LibraryMusic,
                        "Your library is empty",
                        "Add music to Navidrome and it will show up here.",
                        Modifier::new(),
                        colors::TEXT_SECONDARY,
                        Some(("Refresh", Rc::new(move || v.retry()))),
                    );
                });
            } else {
                let now_id = p.player.now_playing.as_ref().map(|n| n.song_id.clone());
                let (images, v, more) = (images.clone(), vm2.clone(), p.on_song_more.clone());
                scope.items_indexed(
                    &state.songs[..],
                    |s| s.id.clone(),
                    move |ui, index, song| {
                        let is_current = now_id.as_deref() == Some(song.id.as_str());
                        let v = v.clone();
                        let (more, s) = (more.clone(), song.clone());
                        song_row(
                            ui,
                            &images,
                            song,
                            is_current,
                            // Fade in as they arrive (a page, search results) and glide when the list shifts.
                            Modifier::new().animate_item(ItemAnimation {
                                fade_in: Some(motion::fade_in(300, 0)),
                                placement: Some(motion::settle().with_threshold(1.0)),
                                fade_out: Some(motion::fade_out(140)),
                            }),
                            None,
                            move || {
                                zui::clear_focus();
                                v.play(index);
                            },
                            Some(Rc::new(move |at| {
                                zui::clear_focus();
                                more(s.clone(), at);
                            })),
                        );
                    },
                );
                if state.loading_more {
                    scope.item(&"more", loading_more);
                }
            }
        });

        status_bar_scrim(ui);
        compact_top_bar(ui, "Home", collapsed);
    });
}

/// StatusBarScrim on the desktop: no status bar, so a 12 dp fade from black at the top.
#[track_caller]
pub fn status_bar_scrim(ui: &mut Ui) {
    ui.leaf(Modifier::new().fill_max_width().height(12.0).draw_behind(|d| {
        let (w, h) = d.size;
        let brush = Brush::vertical(vec![colors::BLACK.with_alpha(0.85), Color::TRANSPARENT], 0.0, h);
        d.rect_brush(&brush, Rect::new(0.0, 0.0, w, h), Blend::SrcOver);
    }));
}
