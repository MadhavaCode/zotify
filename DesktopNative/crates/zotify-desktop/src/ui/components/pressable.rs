//! Click with a springy "press in" instead of a ripple (Pressable.kt): it goes in fast and firm
//! and comes back with a little give; a quick click still shows a full press.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use zrt::rt::{self, Job};
use zui::anim::{Anim, Spec};
use zui::gesture::{Interaction, Tap};
use zui::input::Cursor;
use zui::modifier::Modifier;
use zui::ui::{State, Ui};

use crate::ui::theme::motion;

/// The shortest press you see, however quick the click.
const MIN_PRESS_MS: i64 = 90;

struct Press {
    scale: Rc<Anim>,
    tap: Rc<Tap>,
    presses: Cell<u32>,
    pressed_at: Cell<i64>,
    job: RefCell<Option<Job>>,
}

impl Drop for Press {
    fn drop(&mut self) {
        if let Some(job) = self.job.borrow_mut().take() {
            job.cancel();
        }
    }
}

/// Modifier.pressable(onClick, enabled, pressedScale): the scale layer, the hand cursor and the
/// click, added to [modifier].
#[track_caller]
pub fn pressable(ui: &mut Ui, modifier: Modifier, enabled: bool, pressed_scale: f32, on_click: impl Fn() + 'static) -> Modifier {
    pressable_with(ui, modifier, enabled, pressed_scale, None, on_click)
}

/// pressable with its interaction source watched: [pressed] holds whether it's held down.
#[track_caller]
pub fn pressable_with(
    ui: &mut Ui,
    modifier: Modifier,
    enabled: bool,
    pressed_scale: f32,
    pressed: Option<&State<bool>>,
    on_click: impl Fn() + 'static,
) -> Modifier {
    let pressed = pressed.cloned();
    let press: Rc<Press> = ui.remember(|| Press {
        scale: Rc::new(Anim::new(1.0)),
        tap: Rc::new(Tap::default()),
        presses: Cell::new(0),
        pressed_at: Cell::new(0),
        job: RefCell::new(None),
    });
    let scale = press.scale.clone();
    let p = press.clone();
    let on_interaction = move |interaction: Interaction| {
        let mut cancelled = false;
        match interaction {
            Interaction::Press => {
                if p.presses.get() == 0 {
                    p.pressed_at.set(rt::elapsed_ms());
                }
                p.presses.set(p.presses.get() + 1);
            }
            Interaction::Release => p.presses.set(p.presses.get().saturating_sub(1)),
            Interaction::Cancel => {
                p.presses.set(p.presses.get().saturating_sub(1));
                cancelled = true;
            }
        }
        if let Some(state) = &pressed {
            state.set(p.presses.get() > 0);
        }
        if let Some(job) = p.job.borrow_mut().take() {
            job.cancel();
        }
        let scale = p.scale.clone();
        let pressed = p.presses.get() > 0;
        let held = rt::elapsed_ms() - p.pressed_at.get();
        let job = rt::spawn(async move {
            if pressed {
                scale.animate_to(pressed_scale, motion::snappy()).await;
            } else if cancelled {
                // Became a drag: just let go, no bounce.
                scale.animate_to(1.0, motion::settle()).await;
            } else {
                if held < MIN_PRESS_MS {
                    scale.animate_to(pressed_scale, Spec::tween((MIN_PRESS_MS - held) as i32, 0, motion::emphasized())).await;
                }
                scale.animate_to(1.0, motion::release()).await;
            }
        });
        *p.job.borrow_mut() = Some(job);
    };
    modifier
        .graphics_layer(move |l, _| {
            let s = scale.value();
            l.scale_x = s;
            l.scale_y = s;
        })
        .then_if(enabled, |m| m.cursor(Cursor::Hand))
        .clickable(&press.tap, enabled, on_interaction, on_click)
}
