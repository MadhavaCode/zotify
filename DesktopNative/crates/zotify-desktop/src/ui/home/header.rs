//! Your initial in a circle, beside Home's title (HomeHeader.kt): click for who's signed in,
//! sign out, and quit.

use std::rc::Rc;

use zui::Color;
use zui::anim::Spec;
use zui::color::lerp;
use zui::geom::Constraints;
use zui::input::PointerKind;
use zui::modifier::{Align, Arrangement, Modifier};
use zui::paint::Shape;
use zui::transition::{Change, Visibility};
use zui::ui::Ui;

use crate::assets::Icon;
use crate::ui::back::back_handler;
use crate::ui::components::buttons::hover_light;
use crate::ui::components::pointer::remember_anchor;
use crate::ui::components::pressable::pressable;
use crate::ui::theme::{colors, motion, typography};

const AVATAR: f32 = 40.0;
/// Room around the menu (left and below) so its shadow isn't cut off at the popup's edge.
const SHADOW_ROOM: f32 = 16.0;
/// The menu's top-right corner, under the avatar (the shadow room is on the other sides).
const FROM_AVATAR: (f32, f32) = (1.0, 0.0);

#[track_caller]
pub fn account_button(ui: &mut Ui, username: &str, server: &str, on_sign_out: Rc<dyn Fn()>, on_quit: Rc<dyn Fn()>) {
    let menu_open = ui.state(|| false);
    // Esc (and the mouse's back button) closes it, like the other menus.
    let m = menu_open.clone();
    back_handler(ui, menu_open.get(), move || m.set(false));
    let visible: Rc<Visibility> = (*ui.remember(|| Visibility::new(false))).clone();
    let enter = Change::none().fade(motion::fade_in(160, 0)).scale_from(motion::pop(), 0.82, FROM_AVATAR);
    let exit = Change::none().fade(motion::fade_out(130)).scale_from(Spec::tween(160, 0, motion::emphasized_accelerate()), 0.9, FROM_AVATAR);
    visible.set(menu_open.get(), &enter, &exit);
    let anchor = remember_anchor(ui);

    let m = menu_open.clone();
    // Under the pointer (or while its menu is open) the circle lifts a shade and its edge lights.
    let (hover, hover_mod) = hover_light(ui, true);
    let lit = hover.max(ui.animate_float(if menu_open.get() { 1.0 } else { 0.0 }, motion::fade_in(160, 0)));
    let avatar = anchor.modifier(Modifier::new().size(AVATAR)).then(hover_mod);
    let avatar = pressable(ui, avatar, true, 0.9, move || m.set(true)).clip(Shape::CIRCLE).background(lerp(colors::SURFACE2, colors::SURFACE3, lit)).border(
        1.0,
        lerp(colors::HAIRLINE, colors::TEXT_PRIMARY.with_alpha(0.3), lit),
        Shape::CIRCLE,
    );
    let initial = username.chars().next().map(|c| c.to_uppercase().collect::<String>()).unwrap_or_else(|| "?".to_string());
    ui.boxed(avatar, Align::CENTER, |ui| {
        ui.text(initial, typography::LABEL_LARGE, colors::TEXT_PRIMARY, Modifier::new());
    });

    // Kept while it animates away. A click outside or back closes it.
    if visible.is_present() {
        let (username, server) = (username.to_string(), server.to_string());
        let open = menu_open.clone();
        ui.popup(move |ui| {
            let Some(rect) = anchor.rect() else { return };
            let scale = ui.scale();
            // Popup(focusable): a press outside closes it and goes no further.
            let o = open.clone();
            ui.leaf(Modifier::new().fill_max_size().pointer_input(move |e| {
                if e.kind == PointerKind::Press {
                    e.consume();
                    o.set(false);
                }
            }));
            // Alignment.TopEnd, offset (0, AVATAR + 8): the popup's right edge on the avatar's,
            // its top below it.
            let below = ((AVATAR + 8.0) * scale).round();
            ui.custom(
                Modifier::new().fill_max_size(),
                move |l, c| {
                    let (w, _) = l.measure(0, Constraints::new(0, c.max_w, 0, c.max_h));
                    let x = (rect.right().round() as i32 - w).max(0);
                    let y = (rect.y + below) as i32;
                    l.place(0, x, y);
                    (c.max_w, c.max_h)
                },
                |ui| {
                    let (o1, o2, o3) = (open.clone(), open.clone(), open.clone());
                    let (sign_out, quit) = (on_sign_out.clone(), on_quit.clone());
                    ui.visibility_node(&visible, Modifier::new(), |ui| {
                        account_menu(
                            ui,
                            &username,
                            &server,
                            Rc::new(move || o1.set(false)),
                            Rc::new(move || {
                                o2.set(false);
                                sign_out();
                            }),
                            Rc::new(move || {
                                o3.set(false);
                                quit();
                            }),
                        );
                    });
                },
            );
        });
    }
}

#[track_caller]
fn account_menu(ui: &mut Ui, username: &str, server: &str, on_dismiss: Rc<dyn Fn()>, on_sign_out: Rc<dyn Fn()>, on_quit: Rc<dyn Fn()>) {
    let shape = Shape::rounded(20.0);
    let m = Modifier::new()
        // The room left for the shadow is part of the popup: a click there counts as outside.
        .pointer_input(move |e| match e.kind {
            PointerKind::Press if e.inside && !e.consumed => e.consume(),
            PointerKind::Release if e.inside && !e.consumed => {
                e.consume();
                on_dismiss();
            }
            _ => {}
        })
        .padding4(SHADOW_ROOM, 0.0, 0.0, SHADOW_ROOM)
        .width(260.0)
        .shadow_colored(24.0, shape, Color::BLACK, Color::BLACK)
        .clip(shape)
        .background(colors::SURFACE2)
        .border(1.0, colors::HAIRLINE, shape)
        // Clicks on the card that miss its rows stay on the card.
        .pointer_input(|e| {
            if matches!(e.kind, PointerKind::Press | PointerKind::Release) && e.inside {
                e.consume();
            }
        })
        .padding_v(6.0);
    ui.column(m, Arrangement::Start, Align::TOP_START, |ui| {
        ui.column(Modifier::new().padding_hv(18.0, 12.0), Arrangement::Start, Align::TOP_START, |ui| {
            ui.text_line(username, typography::TITLE_SMALL, colors::TEXT_PRIMARY, Modifier::new());
            ui.spacer(Modifier::new().height(2.0));
            ui.text_line(server, typography::BODY_SMALL, colors::TEXT_SECONDARY, Modifier::new());
        });
        ui.leaf(Modifier::new().padding_v(4.0).fill_max_width().height(1.0).background(colors::HAIRLINE));
        menu_row(ui, Icon::Logout, "Sign out", on_sign_out, None);
        // Closing the window keeps music playing; this stops Zotify altogether.
        menu_row(ui, Icon::Close, "Quit Zotify", on_quit, Some("Ctrl+Q"));
    });
}

#[track_caller]
fn menu_row(ui: &mut Ui, icon: Icon, text: &str, on_click: Rc<dyn Fn()>, shortcut: Option<&str>) {
    let hovered = ui.state(|| false);
    let cell = ui.remember(|| std::cell::Cell::new(false));
    let on = hovered.get();
    let highlight = ui
        .animate_color(if on { Color::WHITE.with_alpha(0.06) } else { Color::TRANSPARENT }, if on { motion::fade_in(60, 0) } else { motion::fade_in(220, 0) });
    let h = hovered.clone();
    let m = Modifier::new().fill_max_width().hoverable(&cell, move |v| h.set(v));
    let m = pressable(ui, m, true, 0.97, move || on_click()).background(highlight).padding_hv(18.0, 12.0);
    ui.row(m, Arrangement::Start, Align::CENTER, |ui| {
        ui.icon(&icon.vector(), colors::TEXT_PRIMARY, Modifier::new().size(20.0));
        ui.spacer(Modifier::new().width(14.0));
        ui.text(text, typography::BODY_LARGE, colors::TEXT_PRIMARY, Modifier::new().weight(1.0));
        if let Some(s) = shortcut {
            ui.text(s, typography::BODY_SMALL, colors::TEXT_TERTIARY, Modifier::new());
        }
    });
}
