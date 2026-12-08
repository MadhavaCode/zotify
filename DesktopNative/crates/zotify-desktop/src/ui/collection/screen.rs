//! An album, playlist, artist or genre (or Liked Songs) (CollectionScreen.kt): big art, Play
//! and Shuffle, then the songs.

use std::rc::Rc;

use zotify_core::data::models::Song;
use zotify_core::data::urls::cover_size;
use zotify_core::playback::source::QueueSource;
use zotify_core::playback::state::PlayerState;
use zui::Color;
use zui::color::lerp;
use zui::geom::{Point, Rect};
use zui::lazy::{ItemAnimation, LazyState};
use zui::modifier::{Align, Arrangement, Modifier, PaddingValues};
use zui::paint::{Blend, Brush, Shape};
use zui::tree::{Overflow, TextAlign, TextSpec};
use zui::ui::{LazyConfig, Ui};

use crate::assets::Icon;
use crate::ui::collection::view_model::{CollectionHeader, CollectionKind, CollectionViewModel};
use crate::ui::components::accent::{Accents, accent, artwork_accent, vividness};
use crate::ui::components::buttons::{primary_button, round_glass_button, shuffle_button};
use crate::ui::components::chrome::{SCREEN_GUTTER, ambient_glow, compact_top_bar};
use crate::ui::components::cover_art::{CoverOptions, cover_art};
use crate::ui::components::page_light::{self, PageLight};
use crate::ui::components::pointer::remember_anchor;
use crate::ui::components::pressable::pressable;
use crate::ui::components::rows::{album_tile, genre_color, song_row};
use crate::ui::components::shelf::shelf;
use crate::ui::components::state_views::{collection_skeleton, error_view, loading_more, message_view};
use crate::ui::home::screen::status_bar_scrim;
use crate::ui::images::Images;
use crate::ui::navigation::{Route, kept};
use crate::ui::playlists::actions::PlaylistSpot;
use crate::ui::theme::{colors, motion, typography};

pub struct CollectionProps {
    pub route: Route,
    pub player: PlayerState,
    pub source: QueueSource,
    pub shuffle_starting: bool,
    pub on_open: Rc<dyn Fn(Route)>,
    pub on_song_more: Rc<dyn Fn(Song, Option<PlaylistSpot>, Option<Point>)>,
    pub on_playlist_menu: Rc<dyn Fn(String, String, Option<Point>)>,
    pub on_sign_out: Rc<dyn Fn()>,
    pub bottom_padding: f32,
}

fn fade_in_only(ms: i32) -> ItemAnimation {
    ItemAnimation { fade_in: Some(motion::fade_in(ms, 0)), placement: None, fade_out: None }
}

#[track_caller]
pub fn collection_screen(ui: &mut Ui, images: &Rc<Images>, accents: &Rc<Accents>, vm: &Rc<CollectionViewModel>, p: CollectionProps) {
    let state = vm.state.get();
    let header = state.header.clone();
    let list_state: Rc<LazyState> = (*kept(ui, "collection.list", || Rc::new(LazyState::new(0, 0)))).clone();
    let scale = ui.scale();
    let collapse_at = 300.0 * scale;

    // Genre pages load more songs as you scroll.
    {
        let info = list_state.layout_info();
        let last = info.visible.last().map(|i| i.index).unwrap_or(0);
        if info.total > 0 && last + 12 >= info.total {
            let v = vm.clone();
            ui.side_effect(move || v.load_more());
        }
    }
    let collapsed = list_state.first_visible_index() > 0 || list_state.first_visible_offset() as f32 > collapse_at;

    // The page takes its colour from the art (or, for a genre, the genre's colour). A playlist
    // (and Liked Songs) glows in the playing song's colour instead, like Home.
    let art_accent = artwork_accent(ui, accents, header.as_ref().and_then(|h| h.cover_art_id.as_deref()), &[]);
    let song_accent = accent(ui);
    let route = p.route.clone();
    let song_colored = matches!(route, Route::Playlist(_) | Route::Liked);
    let accent = match &route {
        Route::Genre { name, .. } => genre_color(name),
        _ if song_colored && p.player.now_playing.is_some() => song_accent,
        _ if header.as_ref().is_some_and(|h| h.kind == CollectionKind::Liked) => song_accent,
        _ => art_accent,
    };

    ui.boxed(Modifier::new().fill_max_size().background(colors::BLACK), Align::TOP_START, |ui| {
        let ls = list_state.clone();
        let strength = 0.5 * (0.45 + 0.55 * vividness(accent));
        let page = page_light::page_of(ui);
        ambient_glow(
            ui,
            accent,
            strength,
            Modifier::new().fill_max_width().height(560.0).graphics_layer(move |l, _| {
                let alpha = if ls.first_visible_index() > 0 { 0.0 } else { 1.0 - ls.first_visible_offset() as f32 / (collapse_at * 1.6) };
                l.alpha = alpha.clamp(0.0, 1.0);
                page_light::publish(page, PageLight { color: accent, strength: strength * l.alpha, height: 560.0 });
            }),
        );

        let config = LazyConfig::column(&list_state).padding(PaddingValues { start: 0.0, top: 56.0, end: 0.0, bottom: p.bottom_padding });
        let images2 = images.clone();
        let p2 = &p;
        let state = &state;
        let header2 = header.clone();
        ui.lazy(config, Modifier::new().fill_max_size(), |scope| {
            if let Some(error) = state.error.clone() {
                let (v, so) = (vm.clone(), p2.on_sign_out.clone());
                scope.item(&"error", move |ui| {
                    let v = v.clone();
                    error_view(ui, &error, Rc::new(move || v.retry()), so.clone());
                });
                return;
            }
            let Some(header) = header2.clone().filter(|_| !state.loading) else {
                let round = matches!(route, Route::Artist(_));
                scope.item(&"loading", move |ui| {
                    // Shapes of the page to come, which fade away as it arrives.
                    let m = Modifier::new().animate_item(ItemAnimation { fade_in: None, placement: None, fade_out: Some(motion::fade_out(160)) });
                    ui.boxed(m, Align::TOP_START, |ui| collection_skeleton(ui, round));
                });
                return;
            };
            {
                // Lit up while this page's list is what's shuffling, like Home's button.
                let shuffle_on = p2.player.shuffle && p2.player.now_playing.is_some() && vm.is_queued(&p2.source);
                let (v, v2, ls) = (vm.clone(), vm.clone(), list_state.clone());
                let (source, now_id) = (p2.source.clone(), p2.player.now_playing.as_ref().map(|n| n.song_id.clone()));
                let (h, route, images, open) = (header.clone(), route.clone(), images2.clone(), p2.on_open.clone());
                let can_play = !state.songs.is_empty();
                let shuffle_starting = p2.shuffle_starting && matches!(route, Route::Genre { .. });
                let more: Option<Rc<dyn Fn(Option<Point>)>> = match &route {
                    Route::Playlist(id) => {
                        let (menu, id, title) = (p2.on_playlist_menu.clone(), id.clone(), header.title.clone());
                        Some(Rc::new(move |at| menu(id.clone(), title.clone(), at)))
                    }
                    _ => None,
                };
                scope.item(&"header", move |ui| {
                    let ls = ls.clone();
                    let (v, v2, source, now_id, open) = (v.clone(), v2.clone(), source.clone(), now_id.clone(), open.clone());
                    header_view(
                        ui,
                        &images,
                        Modifier::new().animate_item(fade_in_only(200)),
                        Rc::new(move || if ls.first_visible_index() == 0 { ls.first_visible_offset() as f32 } else { 0.0 }),
                        &h,
                        &route,
                        accent,
                        can_play,
                        shuffle_on,
                        shuffle_starting,
                        Rc::new(move || v.play_all()),
                        Rc::new(move || v2.toggle_shuffle(shuffle_on, &source, now_id.as_deref())),
                        Rc::new(move |id| open(Route::Artist(id))),
                        more.clone(),
                    );
                });
            }
            if state.songs.is_empty() {
                let route = route.clone();
                scope.item(&"empty", move |ui| {
                    let s = colors::TEXT_SECONDARY;
                    match route {
                        Route::Liked => message_view(
                            ui,
                            Icon::FavoriteBorder,
                            "No liked songs yet",
                            "Tap the heart in the player, or ⋯ on any song, and it shows up here.",
                            Modifier::new(),
                            s,
                            None,
                        ),
                        Route::Playlist(_) => {
                            message_view(ui, Icon::PlaylistAdd, "This playlist is empty", "Tap ⋯ on any song to add it here.", Modifier::new(), s, None)
                        }
                        _ => message_view(ui, Icon::MusicNote, "No songs here", "Nothing to play yet.", Modifier::new(), s, None),
                    }
                });
            }
            // Keyed by position too: a playlist can hold the same song twice.
            let now_id = p2.player.now_playing.as_ref().map(|n| n.song_id.clone());
            let (images, v, more, route2, h2) = (images2.clone(), vm.clone(), p2.on_song_more.clone(), route.clone(), header.clone());
            scope.items_indexed_by(
                &state.songs[..],
                |index, s| format!("{index}-{}", s.id),
                move |ui, index, song| {
                    let is_current = now_id.as_deref() == Some(song.id.as_str());
                    let v = v.clone();
                    let (more, s) = (more.clone(), song.clone());
                    let spot = match &route2 {
                        Route::Playlist(id) => Some(PlaylistSpot { playlist_id: id.clone(), playlist_name: h2.title.clone(), index: index as i32 }),
                        _ => None,
                    };
                    let number = if h2.kind == CollectionKind::Album { Some(song.track.unwrap_or(index as i32 + 1)) } else { None };
                    ui.key(&index, |ui| {
                        song_row(
                            ui,
                            &images,
                            song,
                            is_current,
                            // Rows fade in as they arrive.
                            Modifier::new().animate_item(fade_in_only(200)),
                            number,
                            move || v.play(index),
                            Some(Rc::new(move |at| more(s.clone(), spot.clone(), at))),
                        );
                    });
                },
            );
            if state.loading_more {
                scope.item(&"more", loading_more);
            }
            if !state.albums.is_empty() {
                let (albums, images, open) = (state.albums.clone(), images2.clone(), p2.on_open.clone());
                scope.item(&"albums", move |ui| {
                    let (albums, images, open) = (albums.clone(), images.clone(), open.clone());
                    shelf(ui, "Albums", Modifier::new(), move |row| {
                        for album in albums.iter() {
                            let (images, open, album) = (images.clone(), open.clone(), album.clone());
                            row.item(&album.id.clone(), move |ui| {
                                let (open, id) = (open.clone(), album.id.clone());
                                album_tile(ui, &images, &album, true, Modifier::new().width(168.0), move || open(Route::Album(id.clone())));
                            });
                        }
                    });
                });
            }
        });

        status_bar_scrim(ui);
        compact_top_bar(ui, header.as_ref().map(|h| h.title.as_str()).unwrap_or(""), collapsed && header.is_some());
    });
}

#[track_caller]
#[allow(clippy::too_many_arguments)]
fn header_view(
    ui: &mut Ui,
    images: &Rc<Images>,
    modifier: Modifier,
    // How far the page has scrolled past the top, in pixels (read while drawing).
    cover_scroll: Rc<dyn Fn() -> f32>,
    header: &CollectionHeader,
    route: &Route,
    accent: Color,
    can_play: bool,
    shuffle_on: bool,
    shuffle_starting: bool,
    on_play: Rc<dyn Fn()>,
    on_shuffle: Rc<dyn Fn()>,
    on_open_artist: Rc<dyn Fn(String)>,
    // A playlist's menu (rename, delete): a round ⋯ beside Shuffle; the menu opens under it.
    on_more: Option<Rc<dyn Fn(Option<Point>)>>,
) {
    let scale = ui.scale();
    ui.column(modifier.fill_max_width(), Arrangement::Start, Align::TOP_START, |ui| {
        let round = header.kind == CollectionKind::Artist;
        let size = if round { 210.0 } else { 236.0 };
        let cs = cover_scroll.clone();
        let art_box = Modifier::new().fill_max_width().padding_top(4.0).graphics_layer(move |l, _| {
            // As the page scrolls, the art drifts up slower than the page, sinking back a
            // little and fading, so the title slides over it.
            let scrolled = cs();
            let k = (scrolled / (size * scale)).clamp(0.0, 1.0);
            l.translation_y = scrolled * 0.45;
            let s = 1.0 - 0.12 * k;
            l.scale_x = s;
            l.scale_y = s;
            l.alpha = (1.0 - k * 1.2).clamp(0.0, 1.0);
        });
        ui.boxed(art_box, Align::CENTER, |ui| {
            let corner = if round { size / 2.0 } else { 14.0 };
            let shape = Shape::rounded(corner);
            let shadow = Modifier::new().shadow_colored(30.0, shape, accent, accent);
            match route {
                Route::Genre { name, .. } => tile_art(ui, genre_color(name), Icon::Genre, shadow.size(size).clip(shape)),
                _ if header.kind == CollectionKind::Liked => tile_art(ui, accent, Icon::Favorite, shadow.size(size).clip(shape)),
                _ => cover_art(
                    ui,
                    images,
                    header.cover_art_id.as_deref(),
                    CoverOptions::new(size).corner(corner).pixels(cover_size::LARGE).version(header.cover_version.clone()).placeholder(match header.kind {
                        CollectionKind::Artist => Icon::Person,
                        CollectionKind::Playlist => Icon::QueueMusic,
                        _ => Icon::Album,
                    }),
                    shadow,
                ),
            }
        });
        ui.column(Modifier::new().padding4(SCREEN_GUTTER, 24.0, SCREEN_GUTTER, 0.0), Arrangement::Start, Align::TOP_START, |ui| {
            ui.text_spec(
                TextSpec {
                    text: Rc::from(header.title.as_str()),
                    style: typography::DISPLAY_SMALL,
                    color: colors::TEXT_PRIMARY,
                    max_lines: 2,
                    overflow: Overflow::Ellipsis,
                    soft_wrap: true,
                    align: TextAlign::Start,
                    auto_size: None,
                },
                Modifier::new(),
            );
            if let Some(artist) = &header.artist_name {
                ui.spacer(Modifier::new().height(8.0));
                let m = match header.artist_id.clone() {
                    Some(id) => {
                        let open = on_open_artist.clone();
                        pressable(ui, Modifier::new(), true, 0.96, move || open(id.clone()))
                    }
                    None => Modifier::new(),
                };
                ui.text_line(artist.as_str(), typography::TITLE_SMALL, colors::TEXT_PRIMARY, m);
            }
            ui.spacer(Modifier::new().height(4.0));
            ui.text_line(header.details.as_str(), typography::BODY_SMALL, colors::TEXT_SECONDARY, Modifier::new());
            if can_play || on_more.is_some() {
                ui.spacer(Modifier::new().height(20.0));
                ui.row(Modifier::new(), Arrangement::spaced_by(12.0), Align::CENTER, |ui| {
                    if can_play {
                        let play = on_play.clone();
                        primary_button(ui, "Play", Modifier::new().weight(1.0), Some(Icon::PlayArrow), false, true, move || play());
                        let shuffle = on_shuffle.clone();
                        shuffle_button(ui, shuffle_on, shuffle_starting, Modifier::new().weight(1.0), true, move || shuffle());
                    }
                    if let Some(more) = on_more.clone() {
                        let anchor = remember_anchor(ui);
                        let a = anchor.clone();
                        round_glass_button(ui, Icon::MoreHoriz, anchor.modifier(Modifier::new().tag("Playlist options")), move || more(a.bottom_end()));
                    }
                });
            }
            ui.spacer(Modifier::new().height(16.0));
        });
    });
}

/// Art for a page without a cover (a genre, Liked Songs): [color], deepening toward the
/// corner, with [icon].
#[track_caller]
fn tile_art(ui: &mut Ui, color: Color, icon: Icon, modifier: Modifier) {
    let m = modifier.draw_behind(move |d| {
        let (w, h) = d.size;
        let brush = Brush::linear(vec![color, lerp(color, Color::BLACK, 0.55)]);
        d.rect_brush(&brush, Rect::new(0.0, 0.0, w, h), Blend::SrcOver);
    });
    ui.boxed(m, Align::CENTER, |ui| {
        ui.icon(&icon.vector(), Color::WHITE.with_alpha(0.9), Modifier::new().size(84.0));
    });
}
