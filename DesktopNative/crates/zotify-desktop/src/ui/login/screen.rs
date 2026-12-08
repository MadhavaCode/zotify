//! The phone's login screen, centred in the window (LoginScreen.kt). Enter signs in, Tab moves
//! between fields, and the first empty field has the cursor when it opens.

use std::cell::RefCell;
use std::rc::Rc;

use zrt::rt;
use zui::anim::{Anim, Spec};
use zui::geom::INF;
use zui::input::Key;
use zui::modifier::{Align, Arrangement, Modifier};
use zui::paint::{Corner, Image, Shape};
use zui::scroll::ScrollState;
use zui::transition::Change;
use zui::tree::ContentScale;
use zui::ui::Ui;

use super::aurora::aurora_background;
use super::view_model::LoginViewModel;
use crate::assets::{self, Icon};
use crate::ui::components::buttons::{IconButton, icon_circle_button, primary_button};
use crate::ui::components::fields::{ZFieldOptions, z_text_field};
use crate::ui::images;
use crate::ui::theme::{colors, motion, typography};

const ENTRANCE_START_MS: i64 = 60;
const ENTRANCE_STAGGER_MS: i64 = 55;
const ENTRANCE_RISE: f32 = 18.0;
/// The phone's form width.
const FORM_WIDTH: f32 = 400.0;
/// How hard the form is flicked sideways (dp/s): about 14 dp at the first swing.
const SHAKE_FLICK: f32 = 420.0;

/// One progress (0 → 1) per part, started a beat apart; runs once when the screen first shows.
#[track_caller]
fn remember_entrance(ui: &mut Ui, parts: usize) -> Rc<Vec<Rc<Anim>>> {
    let steps: Rc<Vec<Rc<Anim>>> = ui.remember(|| (0..parts).map(|_| Rc::new(Anim::new(0.0))).collect());
    let s = steps.clone();
    ui.launched_effect(&(), move || async move {
        let mut jobs = Vec::new();
        for (i, step) in s.iter().enumerate() {
            let step = step.clone();
            jobs.push(rt::spawn(async move {
                rt::sleep_ms(ENTRANCE_START_MS + i as i64 * ENTRANCE_STAGGER_MS).await;
                step.animate_to(1.0, motion::settle()).await;
            }));
        }
        for job in jobs {
            job.join().await;
        }
    });
    steps
}

/// Part [index] of an entrance: fades and rises into place, or with [pop] grows in.
fn entrance(m: Modifier, steps: &Rc<Vec<Rc<Anim>>>, index: usize, pop: bool, scale: f32) -> Modifier {
    let step = steps[index].clone();
    m.graphics_layer(move |l, _| {
        let t = step.value();
        l.alpha = t.clamp(0.0, 1.0);
        if pop {
            let grow = 0.86 + 0.14 * t;
            l.scale_x = grow;
            l.scale_y = grow;
        } else {
            l.translation_y = (1.0 - t) * ENTRANCE_RISE * scale;
        }
    })
}

thread_local! {
    static MARK: RefCell<Option<(u32, Rc<Image>)>> = const { RefCell::new(None) };
}

/// The Z mark decoded at [px] (once per size).
fn mark(px: u32) -> Option<Rc<Image>> {
    MARK.with(|m| {
        if let Some((size, image)) = &*m.borrow()
            && *size == px
        {
            return Some(image.clone());
        }
        let image = Image::new(images::decode(assets::MARK, px, px)?);
        *m.borrow_mut() = Some((px, image.clone()));
        Some(image)
    })
}

#[track_caller]
pub fn login_screen(ui: &mut Ui, vm: &Rc<LoginViewModel>) {
    let state = vm.state.get();
    let show_password = ui.state(|| false);
    let scale = ui.scale();

    // Shake the form when sign-in fails: a flick sideways that wobbles out on a loose spring.
    let shake: Rc<Anim> = ui.remember(|| Anim::new(0.0));
    let sh = shake.clone();
    let failures = state.failures;
    ui.launched_effect(&failures, move || async move {
        if failures == 0 {
            return;
        }
        sh.animate_to_with_velocity(0.0, Spec::spring_t(0.25, 900.0, 0.1), SHAKE_FLICK).await;
    });

    let steps = remember_entrance(ui, 6);

    // The cursor starts in the first field still to fill (usually the password).
    let v = vm.clone();
    ui.launched_effect(&"focus", move || async move {
        let field = if v.server.get().trim().is_empty() {
            &v.server
        } else if v.username.get().trim().is_empty() {
            &v.username
        } else {
            &v.password
        };
        zui::focus(field.focus_id());
    });

    let v = vm.clone();
    let submit: Rc<dyn Fn()> = Rc::new(move || {
        zui::clear_focus();
        v.submit();
    });

    let scroll: Rc<ScrollState> = (*ui.remember(ScrollState::new)).clone();
    ui.boxed(Modifier::new().fill_max_size().background(colors::BLACK), Align::TOP_START, |ui| {
        aurora_background(ui, Modifier::new().fill_max_size());
        ui.box_with_constraints(Modifier::new().fill_max_size(), Align::CENTER, |ui, c| {
            let max_h_dp = if c.max_h == INF { f32::INFINITY } else { c.max_h as f32 / scale };
            let column = Modifier::new().fill_max_width().height_in(max_h_dp, f32::INFINITY).vertical_scroll(&scroll, scale).padding_hv(24.0, 40.0);
            ui.column(column, Arrangement::Center, Align::TOP_CENTER, |ui| {
                let s = submit.clone();
                let form = Modifier::new().width_in(0.0, FORM_WIDTH).on_preview_key(move |e| {
                    if e.down && e.key == Key::Enter {
                        s();
                        true
                    } else {
                        false
                    }
                });
                ui.column(form, Arrangement::Start, Align::TOP_START, |ui| {
                    logo_mark(ui, entrance(Modifier::new(), &steps, 0, true, scale));
                    ui.spacer(Modifier::new().height(28.0));
                    ui.text("Zotify", typography::DISPLAY_LARGE, colors::TEXT_PRIMARY, entrance(Modifier::new(), &steps, 1, false, scale));
                    ui.text(
                        "Your music, streamed from home.",
                        typography::BODY_LARGE,
                        colors::TEXT_SECONDARY,
                        entrance(Modifier::new().padding_top(6.0), &steps, 2, false, scale),
                    );
                    ui.spacer(Modifier::new().height(40.0));

                    let sh = shake.clone();
                    let fields = entrance(Modifier::new(), &steps, 3, false, scale).graphics_layer(move |l, _| l.translation_x = sh.value() * scale);
                    ui.column(fields, Arrangement::Start, Align::TOP_START, |ui| {
                        let enabled = !state.loading;
                        z_text_field(
                            ui,
                            &vm.server,
                            ZFieldOptions { label: "Server".into(), icon: Icon::Dns, enabled, secure: false, revealed: false, on_submit: None },
                            Modifier::new(),
                            None,
                        );
                        ui.spacer(Modifier::new().height(12.0));
                        z_text_field(
                            ui,
                            &vm.username,
                            ZFieldOptions { label: "Username".into(), icon: Icon::Person, enabled, secure: false, revealed: false, on_submit: None },
                            Modifier::new(),
                            None,
                        );
                        ui.spacer(Modifier::new().height(12.0));
                        let shown = show_password.get();
                        let toggle = show_password.clone();
                        let eye = move |ui: &mut Ui| {
                            let t = toggle.clone();
                            icon_circle_button(
                                ui,
                                IconButton::new(if shown { Icon::VisibilityOff } else { Icon::Visibility }).tint(colors::TEXT_TERTIARY).size(44.0, 20.0),
                                Modifier::new(),
                                move || t.set(!t.get()),
                            );
                        };
                        z_text_field(
                            ui,
                            &vm.password,
                            ZFieldOptions {
                                label: "Password".into(),
                                icon: Icon::Lock,
                                enabled,
                                secure: true,
                                revealed: shown,
                                on_submit: Some(submit.clone()),
                            },
                            Modifier::new(),
                            Some(&eye),
                        );
                    });

                    // The note opens a space under the form, then fades in as it settles.
                    let last_error: Rc<RefCell<String>> = ui.remember(|| RefCell::new(String::new()));
                    if let Some(e) = &state.error {
                        *last_error.borrow_mut() = e.clone();
                    }
                    let settle = motion::settle().with_threshold(1.0);
                    let note = last_error.borrow().clone();
                    ui.animated_visibility(
                        state.error.is_some(),
                        &Change::none().size_v(settle, -1.0).fade(motion::fade_in(240, 60)).scale_from(motion::pop(), 0.96, (0.5, 0.0)),
                        &Change::none().size_v(settle, -1.0).fade(motion::fade_out(120)),
                        Modifier::new(),
                        move |ui| error_note(ui, &note),
                    );

                    ui.spacer(Modifier::new().height(24.0));
                    let label = if state.slow {
                        "Waking up server…"
                    } else if state.loading {
                        "Connecting…"
                    } else {
                        "Sign in"
                    };
                    let s = submit.clone();
                    primary_button(ui, label, entrance(Modifier::new().fill_max_width(), &steps, 4, false, scale), None, state.loading, true, move || s());
                    ui.row(entrance(Modifier::new().fill_max_width().padding_top(20.0), &steps, 5, false, scale), Arrangement::Center, Align::CENTER, |ui| {
                        ui.icon(&Icon::Lock.vector(), colors::TEXT_TERTIARY, Modifier::new().size(13.0));
                        ui.spacer(Modifier::new().width(6.0));
                        ui.text("Your password never leaves this computer", typography::LABEL_MEDIUM, colors::TEXT_TERTIARY, Modifier::new());
                    });
                });
            });
        });
    });
}

/// The app icon: the Z on a black tile.
#[track_caller]
fn logo_mark(ui: &mut Ui, modifier: Modifier) {
    let shape = Shape::Rounded([Corner::Percent(24.0); 4]);
    let px = (54.0 * ui.scale()).round() as u32;
    ui.boxed(modifier.size(84.0).clip(shape).background(colors::ICON_BLACK).border(1.0, colors::HAIRLINE, shape), Align::CENTER, |ui| {
        if let Some(image) = mark(px) {
            ui.image(&image, ContentScale::Fit, 1.0, Modifier::new().size(54.0));
        }
    });
}

#[track_caller]
fn error_note(ui: &mut Ui, message: &str) {
    let shape = Shape::rounded(14.0);
    ui.row(
        Modifier::new()
            .padding_top(14.0)
            .fill_max_width()
            .clip(shape)
            .background(colors::ERROR.with_alpha(0.10))
            .border(1.0, colors::ERROR.with_alpha(0.22), shape)
            .padding_hv(14.0, 12.0),
        Arrangement::Start,
        Align::CENTER,
        |ui| {
            ui.icon(&Icon::Error.vector(), colors::ERROR, Modifier::new().size(18.0));
            ui.spacer(Modifier::new().width(10.0));
            ui.text(message, typography::BODY_MEDIUM, colors::TEXT_PRIMARY, Modifier::new());
        },
    );
}
