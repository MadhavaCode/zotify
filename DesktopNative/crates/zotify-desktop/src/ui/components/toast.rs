//! A short message floating above everything, then gone (Toast.kt). It takes no room; it rises
//! in with a little spring and sinks away; a new one while one shows swaps its text in place.

use std::rc::Rc;

use zotify_core::data::error::AppError;
use zrt::rt;
use zui::Color;
use zui::anim::Spec;
use zui::modifier::{Align, Arrangement, Modifier};
use zui::paint::Shape;
use zui::text::Overflow;
use zui::transition::{Change, ContentTransform, SizeTransform};
use zui::tree::{TextAlign, TextSpec};
use zui::ui::Ui;

use super::accent::accent;
use crate::assets::Icon;
use crate::ui::theme::{colors, motion, typography};

const SHOW_MS: i64 = 3_200;

/// Each message is its own (the same text twice shows twice).
#[derive(Clone, Debug)]
pub struct ToastMessage {
    pub id: u64,
    pub text: String,
    pub is_error: bool,
}

impl PartialEq for ToastMessage {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl ToastMessage {
    pub fn new(text: impl Into<String>, is_error: bool) -> ToastMessage {
        thread_local!(static NEXT: std::cell::Cell<u64> = const { std::cell::Cell::new(1) });
        let id = NEXT.with(|n| {
            let v = n.get();
            n.set(v + 1);
            v
        });
        ToastMessage { id, text: text.into(), is_error }
    }
    pub fn error(error: &AppError) -> ToastMessage {
        ToastMessage::new(error.summary(), true)
    }
}

#[track_caller]
pub fn toast(ui: &mut Ui, message: Option<ToastMessage>, on_shown: Rc<dyn Fn(&ToastMessage)>, modifier: Modifier) {
    let shown = ui.state(|| None::<ToastMessage>);
    let visible = ui.state(|| false);
    let key = message.as_ref().map(|m| m.id);
    let (s, v) = (shown.clone(), visible.clone());
    ui.launched_effect(&key, move || async move {
        let Some(message) = message else { return };
        s.set(Some(message.clone()));
        v.set(true);
        rt::sleep_ms(SHOW_MS).await;
        v.set(false);
        on_shown(&message);
    });
    let accent = accent(ui);
    let origin = (0.5, 1.0);
    let leave = Spec::tween(220, 0, motion::emphasized_accelerate());
    ui.boxed(modifier.fill_max_width(), Align::TOP_START, |ui| {
        ui.animated_visibility(
            visible.get(),
            &Change::none().fade(motion::fade_in(200, 0)).slide_v(motion::pop().with_threshold(1.0), |h| h / 2).scale_from(motion::pop(), 0.92, origin),
            &Change::none().fade(motion::fade_out(180)).slide_v(leave, |h| h / 3).scale_from(leave, 0.96, origin),
            Modifier::new(),
            |ui| {
                let Some(current) = shown.get() else { return };
                let shape = Shape::rounded(22.0);
                ui.boxed(
                    Modifier::new().fill_max_width().shadow_colored(18.0, shape, Color::BLACK, Color::BLACK).clip(shape).background(colors::SURFACE3).border(
                        1.0,
                        colors::HAIRLINE,
                        shape,
                    ),
                    Align::TOP_START,
                    |ui| {
                        let settle = motion::settle().with_threshold(1.0);
                        let key = current.id;
                        ui.animated_content(
                            current,
                            key,
                            move |_, _| {
                                ContentTransform::new(
                                    Change::none().fade(motion::fade_in(220, 40)).slide_v(settle, |h| h / 3),
                                    Change::none().fade(motion::fade_out(120)).slide_v(settle, |h| -h / 3),
                                )
                                .using(Some(SizeTransform { clip: false, spec: settle }))
                            },
                            Align::TOP_START,
                            Modifier::new(),
                            |ui, toast| {
                                ui.row(Modifier::new().fill_max_width().padding_hv(18.0, 14.0), Arrangement::Start, Align::CENTER, |ui| {
                                    let (icon, tint) = if toast.is_error { (Icon::Error, colors::ERROR) } else { (Icon::CheckCircle, accent) };
                                    ui.icon(&icon.vector(), tint, Modifier::new().size(18.0));
                                    ui.spacer(Modifier::new().width(10.0));
                                    ui.text_spec(
                                        TextSpec {
                                            text: Rc::from(toast.text.as_str()),
                                            style: typography::BODY_MEDIUM,
                                            color: colors::TEXT_PRIMARY,
                                            max_lines: 2,
                                            overflow: Overflow::Ellipsis,
                                            soft_wrap: true,
                                            align: TextAlign::Start,
                                            auto_size: None,
                                        },
                                        Modifier::new(),
                                    );
                                });
                            },
                        );
                    },
                );
            },
        );
    });
}
