//! Text fields (SearchField.kt, ZTextField.kt).

use std::rc::Rc;

use zui::color::lerp;
use zui::input::Key;
use zui::modifier::{Align, Arrangement, Modifier};
use zui::paint::Shape;
use zui::textfield::{FieldOptions, TextFieldState};
use zui::transition::Change;
use zui::ui::Ui;

use super::buttons::{IconButton, icon_circle_button};
use super::chrome::SCREEN_GUTTER;
use crate::assets::Icon;
use crate::ui::theme::{colors, motion, typography};

fn field_options() -> FieldOptions {
    FieldOptions::new(typography::BODY_LARGE, colors::TEXT_PRIMARY, colors::TEXT_PRIMARY, colors::TEXT_PRIMARY.with_alpha(0.4))
}

/// Search pill with a clear button, showing [placeholder] while empty.
#[track_caller]
pub fn search_field(ui: &mut Ui, state: &Rc<TextFieldState>, placeholder: &str, modifier: Modifier) {
    let focused = state.is_focused();
    let empty = state.is_empty();
    let shape = Shape::CIRCLE;
    // Focus lifts the pill a shade and lights its edge and icon, easing rather than switching;
    // the pointer over it does a little of the same, so it reads as the place to click.
    let (hover, hover_mod) = super::buttons::hover_light(ui, !focused);
    let lit = ui.animate_float(if focused { 1.0 } else { 0.0 }, motion::fade_in(220, 0)).max(0.35 * hover);
    let m = modifier
        .fill_max_width()
        .padding_h(SCREEN_GUTTER)
        .then(hover_mod)
        .height(52.0)
        .clip(shape)
        .background(lerp(colors::SURFACE1, colors::SURFACE2, lit))
        .border(1.0, lerp(colors::HAIRLINE, colors::TEXT_PRIMARY.with_alpha(0.3), lit), shape)
        .padding4(16.0, 0.0, 4.0, 0.0);
    let placeholder = placeholder.to_string();
    let state = state.clone();
    ui.row(m, Arrangement::Start, Align::CENTER, move |ui| {
        ui.icon(&Icon::Search.vector(), lerp(colors::TEXT_TERTIARY, colors::TEXT_PRIMARY, lit), Modifier::new().size(20.0));
        ui.spacer(Modifier::new().width(12.0));
        ui.boxed(Modifier::new().weight(1.0), Align::CENTER_START, |ui| {
            if empty {
                ui.text_line(placeholder.as_str(), typography::BODY_LARGE, colors::TEXT_TERTIARY, Modifier::new());
            }
            let mut options = field_options();
            options.on_submit = Some(Rc::new(zui::clear_focus));
            // Esc leaves the field (the search stays).
            options.on_preview_key = Some(Rc::new(|e| {
                if e.key == Key::Escape && e.down {
                    zui::clear_focus();
                    true
                } else {
                    false
                }
            }));
            ui.text_field(&state, &options, Modifier::new().fill_max_width());
        });
        let st = state.clone();
        ui.animated_visibility(
            !empty,
            &Change::none().fade(motion::fade_in(180, 0)).scale(motion::pop(), 0.5),
            &Change::none().fade(motion::fade_out(120)).scale(motion::fade_out(160), 0.5),
            Modifier::new(),
            move |ui| {
                icon_circle_button(ui, IconButton::new(Icon::Close).tint(colors::TEXT_SECONDARY).size(42.0, 20.0), Modifier::new(), move || st.clear());
            },
        );
    });
}

/// A dark glass text field whose label floats up when you type; [secure] makes it a password
/// field ([revealed] shows the text).
pub struct ZFieldOptions {
    pub label: String,
    pub icon: Icon,
    pub enabled: bool,
    pub secure: bool,
    pub revealed: bool,
    pub on_submit: Option<Rc<dyn Fn()>>,
}

#[track_caller]
pub fn z_text_field(ui: &mut Ui, state: &Rc<TextFieldState>, o: ZFieldOptions, modifier: Modifier, trailing: Option<&dyn Fn(&mut Ui)>) {
    let focused = state.is_focused();
    let raised = ui.animate_float(if focused || !state.is_empty() { 1.0 } else { 0.0 }, motion::settle());
    let border = ui.animate_color(if focused { colors::TEXT_PRIMARY.with_alpha(0.35) } else { colors::HAIRLINE }, motion::fade_in(200, 0));
    let icon_color = ui.animate_color(if focused { colors::TEXT_PRIMARY } else { colors::TEXT_TERTIARY }, motion::fade_in(200, 0));
    let shape = Shape::rounded(16.0);
    let scale = ui.scale();
    let m = modifier.fill_max_width().height(62.0).clip(shape).background(colors::SURFACE1.with_alpha(0.78)).border(1.0, border, shape).padding4(
        18.0,
        0.0,
        if trailing.is_some() { 6.0 } else { 18.0 },
        0.0,
    );
    ui.row(m, Arrangement::Start, Align::CENTER, |ui| {
        ui.icon(&o.icon.vector(), icon_color, Modifier::new().size(20.0));
        ui.spacer(Modifier::new().width(14.0));
        ui.boxed(Modifier::new().weight(1.0), Align::CENTER_START, |ui| {
            ui.text_line(
                o.label.as_str(),
                typography::BODY_LARGE,
                if focused { colors::TEXT_SECONDARY } else { colors::TEXT_TERTIARY },
                Modifier::new().graphics_layer(move |l, _| {
                    let s = 1.0 - 0.28 * raised;
                    l.scale_x = s;
                    l.scale_y = s;
                    l.origin = (0.0, 0.5);
                    l.translation_y = -11.0 * scale * raised;
                }),
            );
            let mut options = field_options();
            options.enabled = o.enabled;
            options.secure = if o.secure { Some(o.revealed) } else { None };
            options.on_submit = o.on_submit.clone();
            ui.text_field(
                state,
                &options,
                Modifier::new().fill_max_width().graphics_layer(move |l, _| {
                    l.translation_y = 9.0 * scale * raised;
                    l.alpha = raised;
                }),
            );
        });
        if let Some(t) = trailing {
            t(ui);
        }
    });
}
