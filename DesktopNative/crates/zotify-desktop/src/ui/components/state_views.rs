//! Loading, empty and error states (StateViews.kt).

use std::rc::Rc;

use zotify_core::data::error::AppError;
use zrt::rt;
use zui::Color;
use zui::anim::Anim;
use zui::geom::{Point, Rect};
use zui::modifier::{Align, Arrangement, Modifier};
use zui::paint::{Blend, Brush, Shape};
use zui::tree::{TextAlign, TextSpec};
use zui::ui::Ui;

use super::buttons::secondary_button;
use super::chrome::SCREEN_GUTTER;
use crate::assets::Icon;
use crate::ui::theme::{colors, motion, typography};

const SHIMMER_MS: i64 = 1_400;
const PLACEHOLDER_DELAY_MS: i64 = 180;

#[track_caller]
fn centered_text(ui: &mut Ui, text: &str, style: zui::text::TextStyle, color: Color) {
    ui.text_spec(
        TextSpec {
            text: Rc::from(text),
            style,
            color,
            max_lines: usize::MAX,
            overflow: zui::text::Overflow::Clip,
            soft_wrap: true,
            align: TextAlign::Center,
            auto_size: None,
        },
        Modifier::new(),
    );
}

/// A centered message with an icon, for errors and empty states.
#[track_caller]
#[allow(clippy::too_many_arguments)]
pub fn message_view(ui: &mut Ui, icon: Icon, title: &str, message: &str, modifier: Modifier, icon_tint: Color, action: Option<(&str, Rc<dyn Fn()>)>) {
    ui.column(modifier.fill_max_width().padding_hv(40.0, 48.0), Arrangement::Start, Align::TOP_CENTER, |ui| {
        ui.boxed(
            Modifier::new().size(72.0).clip(Shape::CIRCLE).background(colors::SURFACE2).border(1.0, colors::HAIRLINE, Shape::CIRCLE),
            Align::CENTER,
            |ui| {
                ui.icon(&icon.vector(), icon_tint, Modifier::new().size(30.0));
            },
        );
        ui.spacer(Modifier::new().height(22.0));
        centered_text(ui, title, typography::TITLE_LARGE, colors::TEXT_PRIMARY);
        ui.spacer(Modifier::new().height(6.0));
        centered_text(ui, message, typography::BODY_MEDIUM, colors::TEXT_SECONDARY);
        if let Some((text, on_action)) = action {
            ui.spacer(Modifier::new().height(24.0));
            secondary_button(ui, text, Modifier::new(), Some(Icon::Refresh), 44.0, move || on_action());
        }
    });
}

/// Modifier.shimmer(): a soft band of light sweeping across placeholders while something loads.
#[track_caller]
pub fn shimmer(ui: &mut Ui, modifier: Modifier) -> Modifier {
    let sweep = ui.infinite_ms(SHIMMER_MS) / SHIMMER_MS as f32;
    modifier.graphics_layer(|l, _| l.offscreen = true).draw_over(move |d| {
        let (w, h) = d.size;
        let band = w * 0.55;
        // Slants slightly, crossing the width (and a band either side) once per sweep.
        let x = -band + (w + band * 2.0) * sweep;
        let brush = Brush::Linear {
            colors: vec![Color::TRANSPARENT, Color::WHITE.with_alpha(0.07), Color::TRANSPARENT],
            stops: None,
            start: Point::new(x - band / 2.0, 0.0),
            end: Point::new(x + band / 2.0, band * 0.35),
        };
        d.rect_brush(&brush, Rect::new(0.0, 0.0, w, h), Blend::SrcAtop);
    })
}

/// Placeholders fade in only if loading takes a moment (a flash of one looks like a flicker).
#[track_caller]
pub fn appear_after_a_moment(ui: &mut Ui, modifier: Modifier) -> Modifier {
    let alpha: Rc<Anim> = ui.remember(|| Anim::new(0.0));
    let a = alpha.clone();
    ui.launched_effect(&(), move || async move {
        rt::sleep_ms(PLACEHOLDER_DELAY_MS).await;
        a.animate_to(1.0, motion::fade_in(300, 0)).await;
    });
    modifier.graphics_layer(move |l, _| l.alpha = alpha.value())
}

/// Placeholder rows, shaped like songs, shimmering while the first page loads.
#[track_caller]
pub fn song_row_skeletons(ui: &mut Ui, count: usize) {
    let m = appear_after_a_moment(ui, Modifier::new());
    let m = shimmer(ui, m);
    song_row_shapes(ui, count, m);
}

/// An album, playlist or artist page still loading: its parts as soft shapes where they'll be.
#[track_caller]
pub fn collection_skeleton(ui: &mut Ui, round: bool) {
    let m = appear_after_a_moment(ui, Modifier::new().fill_max_width());
    let m = shimmer(ui, m);
    ui.column(m, Arrangement::Start, Align::TOP_START, |ui| {
        ui.boxed(Modifier::new().fill_max_width().padding_top(4.0), Align::CENTER, |ui| {
            let size = if round { 210.0 } else { 236.0 };
            ui.leaf(Modifier::new().size(size).clip(if round { Shape::CIRCLE } else { Shape::rounded(14.0) }).background(colors::SURFACE2));
        });
        ui.column(Modifier::new().padding4(SCREEN_GUTTER, 28.0, SCREEN_GUTTER, 0.0), Arrangement::Start, Align::TOP_START, |ui| {
            ui.leaf(Modifier::new().fill_max_width_fraction(0.62).height(30.0).clip(Shape::CIRCLE).background(colors::SURFACE2));
            ui.spacer(Modifier::new().height(14.0));
            ui.leaf(Modifier::new().fill_max_width_fraction(0.42).height(12.0).clip(Shape::CIRCLE).background(colors::SURFACE1));
            ui.spacer(Modifier::new().height(24.0));
            ui.row(Modifier::new(), Arrangement::spaced_by(12.0), Align::TOP_START, |ui| {
                for _ in 0..2 {
                    ui.leaf(Modifier::new().weight(1.0).height(54.0).clip(Shape::CIRCLE).background(colors::SURFACE2));
                }
            });
            ui.spacer(Modifier::new().height(16.0));
        });
        song_row_shapes(ui, 6, Modifier::new());
    });
}

#[track_caller]
fn song_row_shapes(ui: &mut Ui, count: usize, modifier: Modifier) {
    ui.column(modifier, Arrangement::Start, Align::TOP_START, |ui| {
        for index in 0..count {
            ui.row(Modifier::new().fill_max_width().padding_hv(SCREEN_GUTTER, 10.0), Arrangement::Start, Align::CENTER, |ui| {
                ui.leaf(Modifier::new().size(50.0).clip(Shape::rounded(8.0)).background(colors::SURFACE2));
                ui.spacer(Modifier::new().width(14.0));
                ui.column(Modifier::new(), Arrangement::Start, Align::TOP_START, |ui| {
                    ui.leaf(
                        Modifier::new().fill_max_width_fraction(0.42 + (index % 3) as f32 * 0.12).height(13.0).clip(Shape::CIRCLE).background(colors::SURFACE2),
                    );
                    ui.spacer(Modifier::new().height(9.0));
                    ui.leaf(
                        Modifier::new().fill_max_width_fraction(0.25 + (index % 2) as f32 * 0.1).height(11.0).clip(Shape::CIRCLE).background(colors::SURFACE1),
                    );
                });
            });
        }
    });
}

/// The small spinner at the end of a list while the next page loads.
#[track_caller]
pub fn loading_more(ui: &mut Ui) {
    ui.boxed(Modifier::new().fill_max_width().padding(20.0), Align::CENTER, |ui| {
        ui.progress_indicator(colors::TEXT_SECONDARY, 2.0, Modifier::new().size(22.0));
    });
}

/// Why something couldn't load, with a way out: try again, or sign in again.
#[track_caller]
pub fn error_view(ui: &mut Ui, error: &AppError, on_retry: Rc<dyn Fn()>, on_sign_out: Rc<dyn Fn()>) {
    let (icon, tint) = match error {
        AppError::TailscaleOff | AppError::Unreachable | AppError::Offline | AppError::Timeout => (Icon::CloudOff, colors::TEXT_SECONDARY),
        AppError::WrongLogin => (Icon::Lock, colors::ERROR),
        _ => (Icon::Error, colors::ERROR),
    };
    if *error == AppError::WrongLogin {
        message_view(
            ui,
            icon,
            "Login no longer works",
            "Your password may have changed. Sign in again.",
            Modifier::new(),
            tint,
            Some(("Sign in again", on_sign_out)),
        );
    } else {
        message_view(ui, icon, error.title(), error.message(), Modifier::new(), tint, Some(("Try again", on_retry)));
    }
}

/// Placeholder tiles, two per row, shimmering while a grid loads.
#[track_caller]
pub fn grid_skeletons(ui: &mut Ui, rows: usize) {
    let m = appear_after_a_moment(ui, Modifier::new());
    let m = shimmer(ui, m).padding_h(SCREEN_GUTTER);
    ui.column(m, Arrangement::Start, Align::TOP_START, |ui| {
        for _ in 0..rows {
            ui.row(Modifier::new().padding_bottom(26.0), Arrangement::spaced_by(16.0), Align::TOP_START, |ui| {
                for _ in 0..2 {
                    ui.column(Modifier::new().weight(1.0), Arrangement::Start, Align::TOP_START, |ui| {
                        ui.leaf(Modifier::new().fill_max_width().aspect_ratio(1.0).clip(Shape::rounded(10.0)).background(colors::SURFACE2));
                        ui.spacer(Modifier::new().height(10.0));
                        ui.leaf(Modifier::new().fill_max_width_fraction(0.7).height(12.0).clip(Shape::CIRCLE).background(colors::SURFACE2));
                    });
                }
            });
        }
    });
}
