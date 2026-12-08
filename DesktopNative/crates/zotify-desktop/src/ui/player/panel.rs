//! Now playing beside the page (NowPlayingPanel.kt): the cover, title and heart, then Up next
//! with drag-to-reorder and remove.

use std::rc::Rc;

use zotify_core::data::urls::cover_size;
use zotify_core::playback::queue::QueueEntry;
use zotify_core::playback::state::PlayerState;
use zrt::flow::StateFlow;
use zui::geom::Rect;
use zui::modifier::{Align, Arrangement, Modifier};
use zui::paint::Shape;
use zui::transition::{Change, ContentTransform};
use zui::ui::{Ui, hash_key};

use crate::assets::Icon;
use crate::ui::components::accent::{accent, vividness};
use crate::ui::components::chrome::ambient_glow;
use crate::ui::components::cover_art::{CoverOptions, cover_art};
use crate::ui::components::state_views::message_view;
use crate::ui::images::Images;
use crate::ui::player::bar::heart_button;
use crate::ui::player::up_next::{UpNextActions, up_next_list};
use crate::ui::theme::{colors, motion, typography};

/// The panel's width beside the page.
pub const PANEL_WIDTH: f32 = 340.0;

const PANEL_PADDING: f32 = 24.0;

#[track_caller]
#[allow(clippy::too_many_arguments)]
pub fn now_playing_panel(
    ui: &mut Ui,
    images: &Rc<Images>,
    state: &PlayerState,
    liked: bool,
    on_toggle_like: Rc<dyn Fn()>,
    up_next: &StateFlow<Rc<Vec<QueueEntry>>>,
    actions: &UpNextActions,
    modifier: Modifier,
) {
    let accent = accent(ui);
    let scale = ui.scale();
    let m = modifier.fill_max_size().background(colors::BLACK).draw_behind(move |d| d.rect(colors::HAIRLINE, Rect::new(0.0, 0.0, scale, d.size.1)));
    ui.boxed(m, Align::TOP_START, |ui| {
        ambient_glow(ui, accent, 0.34 * (0.45 + 0.55 * vividness(accent)), Modifier::new().fill_max_width().height(420.0));
        let Some(song) = state.now_playing.clone() else {
            message_view(
                ui,
                Icon::MusicNote,
                "Nothing playing",
                "Pick a song, or Shuffle on Home.",
                Modifier::new().align(Align::CENTER),
                colors::TEXT_SECONDARY,
                None,
            );
            return;
        };
        ui.column(Modifier::new().fill_max_size().padding_top(PANEL_PADDING), Arrangement::Start, Align::TOP_START, |ui| {
            let images2 = images.clone();
            let like = on_toggle_like.clone();
            let ahead: Vec<String> = [state.next_cover_art_id.clone(), state.previous_cover_art_id.clone()].into_iter().flatten().collect();
            ui.animated_content(
                song.clone(),
                hash_key(&song.song_id),
                |_, _| ContentTransform::new(Change::none().fade(motion::fade_in(260, 0)), Change::none().fade(motion::fade_out(160))),
                Align::TOP_START,
                Modifier::new(),
                move |ui, shown| {
                    ui.column(Modifier::new().fill_max_width().padding_h(PANEL_PADDING), Arrangement::Start, Align::TOP_START, |ui| {
                        let shape = Shape::rounded(14.0);
                        cover_art(
                            ui,
                            &images2,
                            shown.cover_art_id.as_deref(),
                            CoverOptions::by_modifier().corner(14.0).pixels(cover_size::LARGE).ahead(ahead.clone()),
                            Modifier::new().fill_max_width().aspect_ratio(1.0).shadow_colored(30.0, shape, accent, accent),
                        );
                        ui.spacer(Modifier::new().height(20.0));
                        ui.row(Modifier::new(), Arrangement::Start, Align::CENTER, |ui| {
                            ui.column(Modifier::new().weight(1.0), Arrangement::Start, Align::TOP_START, |ui| {
                                ui.text_spec(
                                    zui::tree::TextSpec {
                                        text: Rc::from(shown.title.as_str()),
                                        style: typography::TITLE_LARGE,
                                        color: colors::TEXT_PRIMARY,
                                        max_lines: 2,
                                        overflow: zui::tree::Overflow::Ellipsis,
                                        soft_wrap: true,
                                        align: zui::tree::TextAlign::Start,
                                        auto_size: None,
                                    },
                                    Modifier::new(),
                                );
                                ui.spacer(Modifier::new().height(4.0));
                                ui.text_line(shown.artist.as_str(), typography::BODY_MEDIUM, colors::TEXT_SECONDARY, Modifier::new());
                            });
                            ui.spacer(Modifier::new().width(8.0));
                            heart_button(ui, liked, 44.0, like.clone());
                        });
                    });
                },
            );
            ui.spacer(Modifier::new().height(20.0));
            up_next_list(ui, images, up_next, state.shuffle, actions, Modifier::new().weight(1.0).padding_h(4.0));
        });
    });
}
