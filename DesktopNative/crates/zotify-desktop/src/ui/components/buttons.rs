//! Buttons (Buttons.kt): the white call-to-action pill, the dark glass pill, the shuffle toggle
//! and round icon buttons, all with the springy press. On the desktop each also answers the
//! mouse: it lights softly while the pointer is over it, so a click lands where you meant.

use std::rc::Rc;

use zui::Color;
use zui::color::lerp;
use zui::modifier::{Align, Arrangement, Modifier};
use zui::paint::Shape;
use zui::text::Overflow;
use zui::transition::{Change, ContentTransform, SizeTransform};
use zui::tree::{TextAlign, TextSpec};
use zui::ui::{State, Ui, hash_key};

use super::accent::accent;
use super::pressable::pressable;
use crate::assets::Icon;
use crate::ui::theme::{colors, motion, typography};

/// Whether the pointer is over what [hover] (the modifier) is on, eased: 0 off, 1 over.
/// Lights at once, lets go gently (as rows do).
#[track_caller]
pub fn hover_light(ui: &mut Ui, enabled: bool) -> (f32, Modifier) {
    let hovered: State<bool> = ui.state(|| false);
    let cell = ui.remember(|| std::cell::Cell::new(false));
    let on = hovered.get() && enabled;
    let light = ui.animate_float(if on { 1.0 } else { 0.0 }, if on { motion::fade_in(90, 0) } else { motion::fade_in(240, 0) });
    let h = hovered.clone();
    (light, Modifier::new().hoverable(&cell, move |v| h.set(v)))
}

/// The main call to action: a white pill with black text; a spinner while [loading].
#[track_caller]
pub fn primary_button(ui: &mut Ui, text: &str, modifier: Modifier, icon: Option<Icon>, loading: bool, enabled: bool, on_click: impl Fn() + 'static) {
    pill_button(ui, text, modifier, icon, loading, enabled, colors::TEXT_PRIMARY, colors::BLACK, Color::TRANSPARENT, 54.0, on_click);
}

/// A quieter pill: dark glass with a hairline edge.
#[track_caller]
pub fn secondary_button(ui: &mut Ui, text: &str, modifier: Modifier, icon: Option<Icon>, height: f32, on_click: impl Fn() + 'static) {
    pill_button(ui, text, modifier, icon, false, true, colors::SURFACE2, colors::TEXT_PRIMARY, colors::HAIRLINE, height, on_click);
}

/// Shuffle on/off: off it's the white pill (or with [quiet] the dark glass one); on it glows in
/// the accent and reads "Shuffle on".
#[track_caller]
pub fn shuffle_button(ui: &mut Ui, on: bool, loading: bool, modifier: Modifier, quiet: bool, on_click: impl Fn() + 'static) {
    let accent = accent(ui);
    let onness = ui.animate_float(if on { 1.0 } else { 0.0 }, motion::fade_in(300, 0));
    let off_container = if quiet { colors::SURFACE2 } else { colors::TEXT_PRIMARY };
    let off_content = if quiet { colors::TEXT_PRIMARY } else { colors::BLACK };
    let off_border = if quiet { colors::HAIRLINE } else { Color::TRANSPARENT };
    pill_button(
        ui,
        if on { "Shuffle on" } else { "Shuffle" },
        modifier,
        Some(Icon::Shuffle),
        loading,
        true,
        lerp(off_container, accent.with_alpha(0.16), onness),
        lerp(off_content, accent, onness),
        lerp(off_border, accent.with_alpha(0.55), onness),
        54.0,
        on_click,
    );
}

#[track_caller]
#[allow(clippy::too_many_arguments)]
fn pill_button(
    ui: &mut Ui,
    text: &str,
    modifier: Modifier,
    icon: Option<Icon>,
    loading: bool,
    enabled: bool,
    container: Color,
    content: Color,
    border: Color,
    height: f32,
    on_click: impl Fn() + 'static,
) {
    let background = ui.animate_color(if enabled { container } else { container.mul_alpha(0.4) }, motion::fade_in(200, 0));
    // Under the pointer the pill takes a little of its text's color: lighter when dark, a
    // shade deeper when white.
    let (hover, hover_mod) = hover_light(ui, enabled && !loading);
    let background = lerp(background, content.with_alpha(background.alpha()), 0.08 * hover);
    let m = pressable(ui, modifier.height(height).then(hover_mod), enabled && !loading, 0.97, on_click);
    let m = m.clip(Shape::CIRCLE).background(background).border(1.0, border, Shape::CIRCLE).padding_h(14.0);
    let target = (loading, text.to_string());
    ui.boxed(m, Align::CENTER, move |ui| {
        let key = hash_key(&target);
        ui.animated_content(
            target,
            key,
            |_, _| {
                ContentTransform::new(Change::none().fade(motion::fade_in(220, 50)).scale(motion::pop(), 0.9), Change::none().fade(motion::fade_out(110)))
                    .using(Some(SizeTransform { clip: false, spec: motion::settle().with_threshold(1.0) }))
            },
            Align::TOP_START,
            Modifier::new(),
            move |ui, (is_loading, label)| {
                ui.row(Modifier::new(), Arrangement::Center, Align::CENTER, |ui| {
                    if *is_loading {
                        ui.progress_indicator(content, 2.0, Modifier::new().size(18.0));
                        ui.spacer(Modifier::new().width(12.0));
                    } else if let Some(icon) = icon {
                        ui.icon(&icon.vector(), content, Modifier::new().size(20.0));
                        ui.spacer(Modifier::new().width(10.0));
                    }
                    // Shrinks a little rather than cut off when the pill is narrow.
                    ui.text_spec(
                        TextSpec {
                            text: Rc::from(label.as_str()),
                            style: typography::LABEL_LARGE,
                            color: content,
                            max_lines: 1,
                            overflow: Overflow::Clip,
                            soft_wrap: false,
                            align: TextAlign::Start,
                            auto_size: Some((11.0, 0.25)),
                        },
                        Modifier::new(),
                    );
                });
            },
        );
    });
}

/// A round button the height of the pills beside it, in the same dark glass (a page's ⋯ next
/// to Play and Shuffle).
#[track_caller]
pub fn round_glass_button(ui: &mut Ui, icon: Icon, modifier: Modifier, on_click: impl Fn() + 'static) {
    let (hover, hover_mod) = hover_light(ui, true);
    let background = lerp(colors::SURFACE2, colors::TEXT_PRIMARY.with_alpha(colors::SURFACE2.alpha()), 0.08 * hover);
    let m = pressable(ui, modifier.size(54.0).then(hover_mod), true, 0.9, on_click);
    let m = m.clip(Shape::CIRCLE).background(background).border(1.0, colors::HAIRLINE, Shape::CIRCLE);
    ui.boxed(m, Align::CENTER, move |ui| {
        ui.icon(&icon.vector(), colors::TEXT_PRIMARY, Modifier::new().size(24.0));
    });
}

/// IconCircleButton: a round icon button with a springy press.
pub struct IconButton {
    pub icon: Icon,
    pub size: f32,
    pub icon_size: f32,
    pub enabled: bool,
    pub tint: Color,
}

impl IconButton {
    pub fn new(icon: Icon) -> IconButton {
        IconButton { icon, size: 44.0, icon_size: 24.0, enabled: true, tint: colors::TEXT_PRIMARY }
    }
    pub fn size(mut self, size: f32, icon_size: f32) -> Self {
        self.size = size;
        self.icon_size = icon_size;
        self
    }
    pub fn tint(mut self, tint: Color) -> Self {
        self.tint = tint;
        self
    }
}

#[track_caller]
pub fn icon_circle_button(ui: &mut Ui, b: IconButton, modifier: Modifier, on_click: impl Fn() + 'static) {
    // A soft disc lights behind the icon under the pointer.
    let (hover, hover_mod) = hover_light(ui, b.enabled);
    let m = pressable(ui, modifier.size(b.size).then(hover_mod), b.enabled, 0.86, on_click);
    let m = m.clip(Shape::CIRCLE).then_if(hover > 0.0, |m| m.background(Color::WHITE.with_alpha(0.08 * hover)));
    let tint = if b.enabled { b.tint } else { b.tint.mul_alpha(0.35) };
    ui.boxed(m, Align::CENTER, move |ui| {
        ui.icon(&b.icon.vector(), tint, Modifier::new().size(b.icon_size));
    });
}
