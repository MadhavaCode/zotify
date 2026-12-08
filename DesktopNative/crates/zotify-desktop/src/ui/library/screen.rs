//! The Library tab (LibraryScreen.kt): Playlists, Albums, Artists and Genres, picked with pills
//! at the top.

use std::rc::Rc;

use zotify_core::data::models::Artist;
use zui::Color;
use zui::color::lerp;
use zui::geom::Point;
use zui::lazy::{GridCells, ItemAnimation, LazyState};
use zui::modifier::{Align, Arrangement, Modifier, PaddingValues};
use zui::paint::{Brush, Shape};
use zui::scroll::ScrollState;
use zui::ui::{LazyConfig, LazyScope, Ui};

use crate::assets::Icon;
use crate::ui::components::accent::accent;
use crate::ui::components::chrome::{SCREEN_GUTTER, ambient_glow, compact_top_bar, large_title};
use crate::ui::components::fields::search_field;
use crate::ui::components::page_light::{self, PageLight};
use crate::ui::components::rows::{MediaRowOptions, album_tile, filter_pill, genre_card, media_row, row_surface, song_count};
use crate::ui::components::state_views::{error_view, grid_skeletons, loading_more, message_view, song_row_skeletons};
use crate::ui::home::screen::status_bar_scrim;
use crate::ui::images::Images;
use crate::ui::library::view_model::{LibrarySection, LibraryViewModel};
use crate::ui::navigation::{Route, kept};
use crate::ui::theme::{colors, motion, typography};

/// Tiles are at least this wide; as many fit across as the page allows.
const TILE_MIN_WIDTH: f32 = 168.0;
const TILE_GAP: f32 = 20.0;

pub struct LibraryProps {
    pub on_open: Rc<dyn Fn(Route)>,
    pub on_new_playlist: Rc<dyn Fn()>,
    pub on_playlist_menu: Rc<dyn Fn(String, String, Point)>,
    pub liked_count: i32,
    pub on_sign_out: Rc<dyn Fn()>,
    pub bottom_padding: f32,
    pub scroll_to_top: u32,
    /// Goes up each time F5 asks for a fresh look.
    pub refresh_requests: u32,
}

#[track_caller]
pub fn library_screen(ui: &mut Ui, images: &Rc<Images>, vm: &Rc<LibraryViewModel>, p: LibraryProps) {
    let section = vm.section.get();
    let grid: Rc<LazyState> = (*kept(ui, "library.grid", || Rc::new(LazyState::new(0, 0)))).clone();

    let (g, top) = (grid.clone(), p.scroll_to_top);
    ui.launched_effect(&("top", top), move || async move {
        if top > 0 {
            g.animate_scroll_to_item(0);
        }
    });
    let (v, refresh) = (vm.clone(), p.refresh_requests);
    ui.launched_effect(&("refresh", refresh), move || async move {
        if refresh > 0 {
            v.refresh(v.section.get());
        }
    });
    // Albums load page by page as you scroll.
    if section == LibrarySection::Albums {
        let info = grid.layout_info();
        let last = info.visible.last().map(|i| i.index).unwrap_or(0);
        if info.total > 0 && last + 16 >= info.total {
            let a = vm.albums.clone();
            ui.side_effect(move || a.load_more());
        }
    }
    let collapsed = grid.first_visible_index() >= 2;
    let artist_query = vm.artist_search.get().trim().to_string();
    // Scrolling the list puts the text cursor away.
    if grid.is_scroll_in_progress() && vm.artist_search.is_focused() {
        ui.side_effect(zui::clear_focus);
    }

    ui.boxed(Modifier::new().fill_max_size().background(colors::BLACK), Align::TOP_START, |ui| {
        let accent = accent(ui);
        ambient_glow(ui, accent, 0.16, Modifier::new().fill_max_width().height(360.0));
        page_light::publish(page_light::page_of(ui), PageLight { color: accent, strength: 0.16, height: 360.0 });
        let pills: Rc<ScrollState> = (*ui.remember(ScrollState::new)).clone();
        let config = LazyConfig::column(&grid)
            // As many tiles across as fit; rows (playlists, artists) span the whole width.
            .grid(GridCells::Adaptive(TILE_MIN_WIDTH), TILE_GAP)
            .padding(PaddingValues { start: SCREEN_GUTTER, top: 0.0, end: SCREEN_GUTTER, bottom: (0.0f32 + 16.0).max(p.bottom_padding) });
        let images = images.clone();
        let p = &p;
        let artist_query = &artist_query;
        let subtitle = subtitle_for(vm, section, artist_query).unwrap_or_default();
        ui.lazy(config, Modifier::new().fill_max_size(), |scope| {
            full_width(scope, "title", move |ui| large_title(ui, "Library", Some(&subtitle), Modifier::new(), None));
            let v = vm.clone();
            let pills = pills.clone();
            full_width(scope, "pills", move |ui| {
                let scale = ui.scale();
                let m = Modifier::new().fill_max_width().horizontal_scroll(&pills, scale).padding4(SCREEN_GUTTER, 28.0, SCREEN_GUTTER, 20.0);
                ui.row(m, Arrangement::spaced_by(8.0), Align::TOP_START, |ui| {
                    for entry in LibrarySection::ALL.into_iter().filter(|s| s.shown()) {
                        let v = v.clone();
                        ui.key(&entry, |ui| filter_pill(ui, entry.label(), entry == section, Modifier::new(), move || v.select(entry)));
                    }
                });
            });
            if section == LibrarySection::Artists {
                let search = vm.artist_search.clone();
                full_width(scope, "artistSearch", move |ui| search_field(ui, &search, "Search artists", Modifier::new().padding_bottom(12.0)));
            }
            section_content(scope, &images, vm, section, artist_query, p);
        });

        status_bar_scrim(ui);
        compact_top_bar(ui, "Library", collapsed);
    });
}

fn row_animation() -> ItemAnimation {
    ItemAnimation { fade_in: Some(motion::fade_in(300, 0)), placement: Some(motion::settle().with_threshold(1.0)), fade_out: Some(motion::fade_out(120)) }
}

/// One full-width row. Rows fade in as they arrive and out as they go, and glide when the list
/// shifts: switching pills cross-fades one list into the next, and filtering artists closes the
/// gaps smoothly.
fn full_width<'a, K: std::hash::Hash + ?Sized>(scope: &mut LazyScope<'a>, key: &K, content: impl Fn(&mut Ui) + 'a) {
    scope.item_full(key, move |ui| {
        let m = Modifier::new().animate_item(row_animation());
        // Rows bring their own gutters (like on every other page), so they reach out over the
        // grid's side padding, which is there for the tiles.
        let extra = (SCREEN_GUTTER * 2.0 * ui.scale()).round() as i32;
        let m =
            m.layout(move |c| zui::geom::Constraints { min_w: c.min_w + extra, max_w: c.max_w + extra, ..c }, move |c, (_, h)| ((c.max_w, h), (-extra / 2, 0)));
        ui.boxed(m, Align::TOP_START, |ui| content(ui));
    });
}

fn section_content<'a>(
    scope: &mut LazyScope<'a>,
    images: &Rc<Images>,
    vm: &Rc<LibraryViewModel>,
    section: LibrarySection,
    artist_query: &str,
    p: &LibraryProps,
) {
    let state = vm.summary(section);
    let error = state.error.clone();
    let sign_out = p.on_sign_out.clone();
    if section == LibrarySection::Playlists {
        // Pinned at the top, and always there.
        let new = p.on_new_playlist.clone();
        full_width(scope, "newPlaylist", move |ui| {
            let n = new.clone();
            new_playlist_row(ui, Rc::new(move || n()));
        });
        let (open, count) = (p.on_open.clone(), p.liked_count);
        full_width(scope, "liked", move |ui| {
            let o = open.clone();
            liked_songs_row(ui, count, Rc::new(move || o(Route::Liked)));
        });
        let loader = vm.playlists.clone();
        if let Some(error) = error {
            full_width(scope, &("error", section), move |ui| {
                let l = loader.clone();
                error_view(ui, &error, Rc::new(move || l.retry()), sign_out.clone());
            });
        } else if !state.loaded {
            full_width(scope, &("loading", section), |ui| song_row_skeletons(ui, 6));
        } else if state.items.is_empty() {
            full_width(scope, &("empty", section), move |ui| {
                let l = loader.clone();
                empty_section(ui, section, Rc::new(move || l.refresh()));
            });
        } else {
            for playlist in vm.playlists.state.get().items.iter() {
                let (playlist, images, open, menu) = (playlist.clone(), images.clone(), p.on_open.clone(), p.on_playlist_menu.clone());
                full_width(scope, &("pl", playlist.id.clone()), move |ui| {
                    let (id, name) = (playlist.id.clone(), playlist.name.clone());
                    let menu = menu.clone();
                    let open = open.clone();
                    let id2 = id.clone();
                    media_row(
                        ui,
                        &images,
                        playlist.cover_art_id.as_deref(),
                        &playlist.name,
                        &format!("Playlist · {}", song_count(playlist.song_count)),
                        MediaRowOptions { round: false, placeholder: Icon::QueueMusic, cover_version: playlist.changed.clone() },
                        // Right-click: rename or delete it.
                        Modifier::new().on_secondary_press(move |at| menu(id.clone(), name.clone(), at)),
                        None,
                        move || open(Route::Playlist(id2.clone())),
                    );
                });
            }
        }
        return;
    }
    if let Some(error) = error {
        let v = vm.clone();
        full_width(scope, &("error", section), move |ui| {
            let v = v.clone();
            error_view(ui, &error, Rc::new(move || retry(&v, section)), sign_out.clone());
        });
        return;
    }
    if !state.loaded {
        full_width(scope, &("loading", section), move |ui| match section {
            LibrarySection::Albums | LibrarySection::Genres => grid_skeletons(ui, 3),
            _ => song_row_skeletons(ui, 9),
        });
        return;
    }
    if state.items.is_empty() {
        let v = vm.clone();
        full_width(scope, &("empty", section), move |ui| {
            let v = v.clone();
            empty_section(ui, section, Rc::new(move || v.refresh(section)));
        });
        return;
    }
    match section {
        LibrarySection::Playlists => {}
        LibrarySection::Albums => {
            for album in vm.albums.state.get().items.iter() {
                let (album, images, open) = (album.clone(), images.clone(), p.on_open.clone());
                scope.item(&("al", album.id.clone()), move |ui| {
                    let (open, id) = (open.clone(), album.id.clone());
                    album_tile(ui, &images, &album, false, Modifier::new().padding_bottom(26.0), move || open(Route::Album(id.clone())));
                });
            }
            if state.loading_more {
                full_width(scope, "albums-more", loading_more);
            }
        }
        LibrarySection::Artists => {
            let artists = matching_artists(vm, artist_query);
            if artists.is_empty() {
                let q = artist_query.to_string();
                full_width(scope, "noArtists", move |ui| {
                    message_view(ui, Icon::SearchOff, "No results", &format!("No artist matches “{q}”."), Modifier::new(), colors::TEXT_SECONDARY, None);
                });
            }
            for artist in artists {
                let (images, open) = (images.clone(), p.on_open.clone());
                full_width(scope, &("ar", artist.id.clone()), move |ui| {
                    let (open, id) = (open.clone(), artist.id.clone());
                    let subtitle = if artist.album_count == 1 { "Artist · 1 album".to_string() } else { format!("Artist · {} albums", artist.album_count) };
                    media_row(
                        ui,
                        &images,
                        artist.cover_art_id.as_deref(),
                        &artist.name,
                        &subtitle,
                        MediaRowOptions { round: true, placeholder: Icon::Person, cover_version: None },
                        Modifier::new(),
                        None,
                        move || open(Route::Artist(id.clone())),
                    );
                });
            }
        }
        LibrarySection::Genres => {
            for genre in vm.genres.state.get().items.iter() {
                let (genre, open) = (genre.clone(), p.on_open.clone());
                scope.item(&("g", genre.name.clone()), move |ui| {
                    let (open, name, count) = (open.clone(), genre.name.clone(), genre.song_count);
                    genre_card(ui, &genre.name, genre.song_count, Modifier::new().padding_bottom(26.0).fill_max_width(), move || {
                        open(Route::Genre { name: name.clone(), song_count: count })
                    });
                });
            }
        }
    }
}

fn retry(vm: &LibraryViewModel, section: LibrarySection) {
    match section {
        LibrarySection::Playlists => vm.playlists.retry(),
        LibrarySection::Albums => vm.albums.retry(),
        LibrarySection::Artists => vm.artists.retry(),
        LibrarySection::Genres => vm.genres.retry(),
    }
}

#[track_caller]
fn empty_section(ui: &mut Ui, section: LibrarySection, on_retry: Rc<dyn Fn()>) {
    let s = colors::TEXT_SECONDARY;
    match section {
        LibrarySection::Playlists => message_view(
            ui,
            Icon::QueueMusic,
            "No playlists yet",
            "Make one above, or tap ⋯ on any song to add it to a new playlist. They're saved to Navidrome.",
            Modifier::new(),
            s,
            None,
        ),
        LibrarySection::Albums => message_view(
            ui,
            Icon::Album,
            "No albums yet",
            "Add music to Navidrome and its albums will show up here.",
            Modifier::new(),
            s,
            Some(("Refresh", on_retry)),
        ),
        LibrarySection::Artists => message_view(
            ui,
            Icon::Person,
            "No artists yet",
            "Add music to Navidrome and its artists will show up here.",
            Modifier::new(),
            s,
            Some(("Refresh", on_retry)),
        ),
        LibrarySection::Genres => message_view(
            ui,
            Icon::Genre,
            "No genres yet",
            "Genres come from the genre tag in your music files. Once songs are tagged (like Rap or Anime), they show up here.",
            Modifier::new(),
            s,
            Some(("Refresh", on_retry)),
        ),
    }
}

/// The artists whose name contains [query] (all of them while it's empty).
fn matching_artists(vm: &LibraryViewModel, query: &str) -> Vec<Artist> {
    let all = vm.artists.state.get().items;
    if query.is_empty() {
        return (*all).clone();
    }
    let q = query.to_lowercase();
    all.iter().filter(|a| a.name.to_lowercase().contains(&q)).cloned().collect()
}

fn subtitle_for(vm: &LibraryViewModel, section: LibrarySection, artist_query: &str) -> Option<String> {
    let state = vm.summary(section);
    if !state.loaded || state.items.is_empty() {
        return None;
    }
    if section == LibrarySection::Artists && !artist_query.is_empty() {
        return match matching_artists(vm, artist_query).len() {
            0 => None, // The "No results" message says it already.
            1 => Some("1 result".to_string()),
            found => Some(format!("{found} results")),
        };
    }
    let count = state.items.len();
    let plus = if state.end_reached { "" } else { "+" };
    Some(match section {
        LibrarySection::Playlists => {
            if count == 1 {
                "1 playlist".to_string()
            } else {
                format!("{count} playlists")
            }
        }
        LibrarySection::Albums => {
            if count == 1 {
                "1 album".to_string()
            } else {
                format!("{count}{plus} albums")
            }
        }
        LibrarySection::Artists => {
            if count == 1 {
                "1 artist".to_string()
            } else {
                format!("{count} artists")
            }
        }
        LibrarySection::Genres => {
            if count == 1 {
                "1 genre".to_string()
            } else {
                format!("{count} genres")
            }
        }
    })
}

/// "New playlist", at the top of your playlists.
#[track_caller]
fn new_playlist_row(ui: &mut Ui, on_click: Rc<dyn Fn()>) {
    let m = row_surface(ui, Modifier::new(), move || on_click());
    ui.row(m, Arrangement::Start, Align::CENTER, |ui| {
        let shape = Shape::rounded(8.0);
        ui.boxed(Modifier::new().size(60.0).clip(shape).background(colors::SURFACE2).border(1.0, colors::HAIRLINE, shape), Align::CENTER, |ui| {
            ui.icon(&Icon::Add.vector(), colors::TEXT_PRIMARY, Modifier::new().size(30.0));
        });
        ui.spacer(Modifier::new().width(14.0));
        ui.text("New playlist", typography::TITLE_MEDIUM, colors::TEXT_PRIMARY, Modifier::new());
    });
}

/// "Liked Songs", pinned under "New playlist": a heart on the accent colour.
#[track_caller]
fn liked_songs_row(ui: &mut Ui, count: i32, on_click: Rc<dyn Fn()>) {
    let accent = accent(ui);
    let m = row_surface(ui, Modifier::new(), move || on_click());
    ui.row(m, Arrangement::Start, Align::CENTER, |ui| {
        let art =
            Modifier::new().size(60.0).clip(Shape::rounded(8.0)).background_brush(Brush::linear(vec![accent, lerp(accent, Color::BLACK, 0.55)]), Shape::Rect);
        ui.boxed(art, Align::CENTER, |ui| {
            ui.icon(&Icon::Favorite.vector(), Color::WHITE.with_alpha(0.92), Modifier::new().size(28.0));
        });
        ui.spacer(Modifier::new().width(14.0));
        ui.column(Modifier::new(), Arrangement::Start, Align::TOP_START, |ui| {
            ui.text("Liked Songs", typography::TITLE_MEDIUM, colors::TEXT_PRIMARY, Modifier::new());
            ui.text(format!("Playlist · {}", song_count(count)), typography::BODY_SMALL, colors::TEXT_SECONDARY, Modifier::new());
        });
    });
}
