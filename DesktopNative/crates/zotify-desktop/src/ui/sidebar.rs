//! The left side of the window (Sidebar.kt): Home and Library, then Liked Songs and your
//! playlists (the one playing glows in the accent), with New playlist. On a narrow window it's a
//! rail of icons and covers.

use std::cell::Cell;
use std::rc::Rc;

use zotify_core::data::models::Playlist;
use zrt::rt;
use zui::Color;
use zui::anim::Anim;
use zui::color::lerp;
use zui::geom::{Point, Rect};
use zui::lazy::LazyState;
use zui::modifier::{Align, Arrangement, Modifier, PaddingValues};
use zui::paint::{Blend, Brush, Shape};
use zui::ui::{LazyConfig, Ui, hash_key};

use crate::assets::Icon;
use crate::ui::components::accent::accent;
use crate::ui::components::buttons::{IconButton, icon_circle_button};
use crate::ui::components::cover_art::{CoverOptions, cover_art};
use crate::ui::components::page_light;
use crate::ui::components::pressable::pressable;
use crate::ui::images::Images;
use crate::ui::navigation::{Route, Tab};
use crate::ui::player::bar::{BAR_HEIGHT, CORNER_GLOW_REACH, CORNER_GLOW_X, corner_glow};
use crate::ui::theme::{colors, motion, typography};

pub const SIDEBAR_WIDTH: f32 = 248.0;
pub const RAIL_WIDTH: f32 = 76.0;
const ART_SIZE: f32 = 40.0;

/// Which sidebar item is the page you're on.
#[derive(Clone, Debug, PartialEq)]
pub enum SidebarPlace {
    TabRoot(Tab),
    Page(Route),
}

pub struct SidebarActions {
    pub select_tab: Rc<dyn Fn(Tab)>,
    pub open: Rc<dyn Fn(Route)>,
    pub new_playlist: Rc<dyn Fn()>,
    pub playlist_menu: Rc<dyn Fn(String, String, Point)>,
}

#[track_caller]
#[allow(clippy::too_many_arguments)]
pub fn sidebar(
    ui: &mut Ui,
    images: &Rc<Images>,
    compact: bool,
    place: &SidebarPlace,
    playlists: &Rc<Vec<Playlist>>,
    playing_list: Option<&str>,
    actions: &SidebarActions,
    list: &Rc<LazyState>,
    corner_light: f32,
    page_width: f32,
) {
    let scale = ui.scale();
    let glow = accent(ui);
    let m = Modifier::new()
        .fill_max_height()
        .width(if compact { RAIL_WIDTH } else { SIDEBAR_WIDTH })
        .background(colors::BLACK)
        .draw_behind(move |d| {
            let (w, h) = d.size;
            // The page's own glow carries on over the top: the same light from the same centre
            // (out on the page), fading down the same way, so there's no edge between them.
            // Each light is drawn over black (opaque, as the pages are), so while one page turns
            // into another the lights mix exactly as the pages do: straight from one colour to
            // the other, never darker in between.
            let lights = page_light::lights_by_page();
            let reach = lights.iter().filter_map(|(_, l, _)| l.map(|l| (l.height * scale).min(h))).fold(0.0f32, f32::max);
            for (page, light, alpha) in lights {
                if alpha <= 0.002 || reach <= 0.0 {
                    continue;
                }
                let area = Rect::new(0.0, 0.0, w, reach);
                let Some(light) = light else {
                    d.rect_brush(&Brush::Solid(colors::BLACK.with_alpha(alpha.min(1.0))), area, Blend::SrcOver);
                    continue;
                };
                let (pw, gh) = (page_width * scale, light.height * scale);
                let c = light.color;
                // At the page's strength, over black: one image per look.
                let fills = [
                    Brush::Solid(colors::BLACK),
                    Brush::radial(
                        vec![c.with_alpha(light.strength), c.with_alpha(light.strength * 0.3), Color::TRANSPARENT],
                        Some(Point::new(w + pw * 0.12, gh * 0.02)),
                        pw * 1.15,
                    ),
                    Brush::vertical(vec![Color::TRANSPARENT, colors::BLACK], gh * 0.55, gh),
                ]
                .map(|b| (area, b.resolve(w, reach)));
                // One per page: a new colour (the next song's) replaces that page's image.
                if let Some(image) = zui::paint::fills_image(hash_key(&("sidebar light", page)), w, reach, &fills) {
                    d.image(image, area, 0.0, alpha.min(1.0));
                }
            }
            // The player bar's cover light, carried on up from below: one light round the corner.
            if corner_light > 0.0 {
                let center = Point::new(CORNER_GLOW_X * scale, h + BAR_HEIGHT * scale / 2.0);
                let reach = CORNER_GLOW_REACH * scale;
                let from = (center.y - reach).max(0.0);
                d.rect_brush(&corner_glow(glow, corner_light, center, reach), Rect::new(0.0, from, w, h - from), Blend::SrcOver);
            }
        })
        // No logo or name: the window already says Zotify. Home sits level with the page title.
        .padding_top(24.0);
    ui.column(m, Arrangement::Start, Align::TOP_START, |ui| {
        let select = actions.select_tab.clone();
        nav_item(ui, compact, "Home", Icon::Home, Icon::HomeFilled, *place == SidebarPlace::TabRoot(Tab::Home), move || select(Tab::Home));
        let select = actions.select_tab.clone();
        nav_item(ui, compact, "Library", Icon::LibraryMusic, Icon::LibraryMusicFilled, *place == SidebarPlace::TabRoot(Tab::Library), move || {
            select(Tab::Library)
        });

        // Your playlists. The + sits right after the label, about its size; its smaller
        // button keeps the row as tall as before (padding makes up the difference).
        let (start, top, bottom) = if compact { (0.0, 28.0, 8.0) } else { (24.0, 33.0, 13.0) };
        ui.row(
            Modifier::new().fill_max_width().padding4(start, top, 0.0, bottom),
            if compact { Arrangement::Center } else { Arrangement::spaced_by(4.0) },
            Align::CENTER,
            |ui| {
                if !compact {
                    ui.text("Playlists", typography::LABEL_MEDIUM, colors::TEXT_TERTIARY, Modifier::new());
                }
                let new = actions.new_playlist.clone();
                let button = if compact { IconButton::new(Icon::Add).size(34.0, 20.0) } else { IconButton::new(Icon::Add).size(24.0, 16.0) };
                icon_circle_button(ui, button.tint(colors::TEXT_SECONDARY), Modifier::new().tag("New playlist"), move || new());
            },
        );
        let liked_selected = *place == SidebarPlace::Page(Route::Liked);
        let liked_playing = playing_list == Some("liked");
        let playing_list = playing_list.map(str::to_string);
        ui.lazy(LazyConfig::column(list).padding(PaddingValues::new(0.0, 0.0, 0.0, 16.0)), Modifier::new().weight(1.0), |scope| {
            let open = actions.open.clone();
            scope.item("liked", move |ui| {
                let open = open.clone();
                list_item(ui, compact, "Liked Songs", liked_selected, liked_playing, Modifier::new(), &|ui, size| liked_art(ui, size), move || {
                    open(Route::Liked)
                });
            });
            let images = images.clone();
            let open = actions.open.clone();
            let menu = actions.playlist_menu.clone();
            let playing_list = playing_list.clone();
            scope.items(
                playlists.as_slice(),
                |p| p.id.clone(),
                move |ui, playlist| {
                    let route = Route::Playlist(playlist.id.clone());
                    let selected = *place == SidebarPlace::Page(route.clone());
                    let playing = playing_list.as_deref() == Some(format!("playlist:{}", playlist.id).as_str());
                    let (id, name) = (playlist.id.clone(), playlist.name.clone());
                    let menu = menu.clone();
                    let m = Modifier::new().on_secondary_press(move |at| menu(id.clone(), name.clone(), at));
                    let open = open.clone();
                    let images = images.clone();
                    let cover = playlist.cover_art_id.clone();
                    let version = playlist.changed.clone();
                    list_item(
                        ui,
                        compact,
                        &playlist.name,
                        selected,
                        playing,
                        m,
                        &move |ui, size| {
                            cover_art(
                                ui,
                                &images,
                                cover.as_deref(),
                                CoverOptions::new(size).corner(6.0).placeholder(Icon::QueueMusic).version(version.clone()),
                                Modifier::new(),
                            )
                        },
                        move || open(route.clone()),
                    );
                },
            );
        });
    });
}

/// A sidebar row: a soft light under the mouse, and the usual press.
#[track_caller]
fn hover_row(ui: &mut Ui, m: Modifier, on_click: impl Fn() + 'static) -> Modifier {
    let hovered = ui.state(|| false);
    let cell = ui.remember(|| std::cell::Cell::new(false));
    let h = hovered.clone();
    let on = hovered.get();
    let light = ui
        .animate_color(if on { Color::WHITE.with_alpha(0.05) } else { Color::TRANSPARENT }, if on { motion::fade_in(60, 0) } else { motion::fade_in(220, 0) });
    let m = m.hoverable(&cell, move |v| h.set(v));
    pressable(ui, m, true, 0.98, on_click).clip(Shape::rounded(10.0)).background(light)
}

/// Home or Library: an icon that fills in, with a little squash-and-spring pop, when it becomes
/// the page you're on.
#[track_caller]
fn nav_item(ui: &mut Ui, compact: bool, text: &str, icon: Icon, selected_icon: Icon, selected: bool, on_click: impl Fn() + 'static) {
    let lit = ui.animate_float(if selected { 1.0 } else { 0.0 }, motion::fade_in(180, 0));
    let pop: Rc<Anim> = ui.remember(|| Anim::new(1.0));
    let was: Rc<Cell<bool>> = ui.remember(|| Cell::new(selected));
    if was.get() != selected {
        was.set(selected);
        if selected {
            let p = pop.clone();
            ui.side_effect(move || {
                p.snap_to(0.78);
                rt::spawn(async move {
                    p.animate_to(1.0, motion::pop()).await;
                });
            });
        }
    }
    let color = lerp(colors::TEXT_SECONDARY, colors::TEXT_PRIMARY, lit);
    let m = hover_row(ui, Modifier::new().fill_max_width().padding_h(12.0), on_click).padding_hv(if compact { 0.0 } else { 12.0 }, 10.0);
    ui.row(m, if compact { Arrangement::Center } else { Arrangement::Start }, Align::CENTER, |ui| {
        // contentDescription = text: the label of the icon-only (compact) item too.
        let p = pop.clone();
        let squash = Modifier::new().graphics_layer(move |l, _| {
            let s = p.value();
            l.scale_x = s;
            l.scale_y = s;
        });
        ui.icon(&(if selected { selected_icon } else { icon }).vector(), color, squash.size(24.0).tag(text));
        if !compact {
            ui.spacer(Modifier::new().width(16.0));
            ui.text(text, typography::TITLE_SMALL, color, Modifier::new());
        }
    });
}

/// Liked Songs or a playlist: its art and name. The one you're on is lit; the one playing glows.
#[track_caller]
#[allow(clippy::too_many_arguments)]
fn list_item(
    ui: &mut Ui,
    compact: bool,
    title: &str,
    selected: bool,
    playing: bool,
    modifier: Modifier,
    art: &dyn Fn(&mut Ui, f32),
    on_click: impl Fn() + 'static,
) {
    let accent = accent(ui);
    let glow = ui.animate_float(if playing { 1.0 } else { 0.0 }, motion::fade_in(300, 0));
    let back = ui.animate_color(if selected { Color::WHITE.with_alpha(0.07) } else { Color::TRANSPARENT }, motion::fade_in(180, 0));
    let m = modifier.fill_max_width().padding_h(12.0).clip(Shape::rounded(10.0)).background(back);
    let m = hover_row(ui, m, on_click).padding_hv(if compact { 0.0 } else { 8.0 }, 6.0);
    ui.row(m, if compact { Arrangement::Center } else { Arrangement::Start }, Align::CENTER, |ui| {
        art(ui, ART_SIZE);
        if !compact {
            ui.spacer(Modifier::new().width(12.0));
            ui.text_line(
                title,
                typography::BODY_MEDIUM,
                lerp(if selected { colors::TEXT_PRIMARY } else { colors::TEXT_SECONDARY }, accent, glow),
                Modifier::new(),
            );
        }
    });
}

/// Liked Songs' art: a heart on the accent color, like in Library.
#[track_caller]
pub fn liked_art(ui: &mut Ui, size: f32) {
    let accent = accent(ui);
    let shape = Shape::rounded(6.0);
    ui.boxed(
        Modifier::new().size(size).clip(shape).background_brush(Brush::linear(vec![accent, lerp(accent, Color::BLACK, 0.55)]), Shape::Rect).border(
            0.5,
            colors::HAIRLINE,
            shape,
        ),
        Align::CENTER,
        |ui| {
            ui.icon(&Icon::Favorite.vector(), Color::WHITE.with_alpha(0.92), Modifier::new().size(size * 0.5));
        },
    );
}
