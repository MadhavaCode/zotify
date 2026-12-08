//! A menu card that opens where it was asked for (a right-click, or under a ⋯ button), drawn in
//! the app over everything (Menu.kt). It pops out of that point and fades and shrinks back on
//! close; it stays inside the window; a click outside or Esc closes it; the last target's
//! content stays while it leaves.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use zrt::rt;
use zui::Color;
use zui::anim::{Anim, Spec};
use zui::geom::{Constraints, Point};
use zui::input::PointerKind;
use zui::modifier::{Align, Arrangement, Modifier};
use zui::paint::Shape;
use zui::ui::Ui;

use crate::ui::back::back_handler;
use crate::ui::theme::{colors, motion};

/// Space kept between a menu and the window's edges.
const MARGIN: f32 = 12.0;

struct MenuState<T> {
    last: RefCell<Option<T>>,
    /// Bumped whenever the target becomes a different one.
    shown_id: Cell<u64>,
    scale: Rc<Anim>,
    alpha: Rc<Anim>,
    origin: Rc<Cell<(f32, f32)>>,
}

#[track_caller]
pub fn menu_host<T: Clone + PartialEq + 'static>(
    ui: &mut Ui,
    target: Option<T>,
    at: impl Fn(&T) -> Option<Point>,
    on_dismiss: Rc<dyn Fn()>,
    width: f32,
    content: impl FnOnce(&mut Ui, &T),
) {
    let state: Rc<MenuState<T>> = ui.remember(|| MenuState {
        last: RefCell::new(None),
        shown_id: Cell::new(0),
        scale: Rc::new(Anim::new(0.86)),
        alpha: Rc::new(Anim::new(0.0)),
        origin: Rc::new(Cell::new((0.0, 0.0))),
    });
    if let Some(t) = &target
        && state.last.borrow().as_ref() != Some(t)
    {
        state.shown_id.set(state.shown_id.get() + 1);
    }
    let shown = match target.clone().or_else(|| state.last.borrow().clone()) {
        Some(s) => s,
        None => return,
    };
    if let Some(t) = &target {
        let s = state.clone();
        let t = t.clone();
        ui.side_effect(move || *s.last.borrow_mut() = Some(t));
    }
    let is_open = target.is_some();
    let s = state.clone();
    ui.launched_effect(&(state.shown_id.get(), is_open), move || async move {
        if is_open {
            let alpha = s.alpha.clone();
            let fade = rt::spawn(async move {
                alpha.animate_to(1.0, motion::fade_in(140, 0)).await;
            });
            s.scale.animate_to(1.0, motion::pop()).await;
            fade.join().await;
        } else {
            let alpha = s.alpha.clone();
            let fade = rt::spawn(async move {
                alpha.animate_to(0.0, motion::fade_out(120)).await;
            });
            s.scale.animate_to(0.94, Spec::tween(150, 0, motion::emphasized_accelerate())).await;
            fade.join().await;
            *s.last.borrow_mut() = None;
            s.scale.snap_to(0.86);
            zui::request_frame();
        }
    });
    let dismiss = on_dismiss.clone();
    back_handler(ui, is_open, move || dismiss());

    let anchor = at(&shown);
    let scale = ui.scale();
    ui.boxed(Modifier::new().fill_max_size(), Align::TOP_START, |ui| {
        // Anything outside the card: the first press closes the menu and goes no further.
        if is_open {
            let dismiss = on_dismiss.clone();
            ui.leaf(Modifier::new().fill_max_size().pointer_input(move |e| {
                if e.kind == PointerKind::Press {
                    e.consume();
                    dismiss();
                }
            }));
        }
        let origin = state.origin.clone();
        ui.custom(
            Modifier::new().fill_max_size(),
            move |l, c| {
                let margin = (MARGIN * scale).round() as i32;
                let max_h = (c.max_h - 2 * margin).max(0);
                let (cw, ch) = l.measure(0, Constraints::new(0, c.max_w, 0, max_h));
                let point = anchor.unwrap_or(Point::new(c.max_w as f32 / 2.0, c.max_h as f32 / 3.0));
                let (px, py) = (point.x as i32, point.y as i32);
                // Opens away from the nearer side; below the point if it fits, else above.
                let leftward = px > c.max_w / 2 || px + cw + margin > c.max_w;
                let x = (if leftward { px - cw } else { px }).clamp(margin, (c.max_w - cw - margin).max(margin));
                let y = (if py + ch + margin <= c.max_h { py } else { py - ch }).clamp(margin, (c.max_h - ch - margin).max(margin));
                origin.set((((px - x) as f32 / cw.max(1) as f32).clamp(0.0, 1.0), ((py - y) as f32 / ch.max(1) as f32).clamp(0.0, 1.0)));
                l.place(0, x, y);
                (c.max_w, c.max_h)
            },
            |ui| {
                let shape = Shape::rounded(18.0);
                let (sc, al, origin) = (state.scale.clone(), state.alpha.clone(), state.origin.clone());
                let m = Modifier::new()
                    .graphics_layer(move |l, _| {
                        l.alpha = al.value();
                        l.scale_x = sc.value();
                        l.scale_y = sc.value();
                        l.origin = origin.get();
                    })
                    .width(width)
                    .shadow_colored(24.0, shape, Color::BLACK, Color::BLACK)
                    .clip(shape)
                    .background(colors::SURFACE2)
                    .border(1.0, colors::HAIRLINE, shape)
                    // Presses on the card stay on the card.
                    .pointer_input(|_| {})
                    .padding_v(6.0);
                ui.column(m, Arrangement::Start, Align::TOP_START, |ui| content(ui, &shown));
            },
        );
    });
}
