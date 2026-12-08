//! Clicks, taps and hover, as Compose desktop's clickable / detectTapGestures / hoverable do
//! them: only the primary mouse button starts a tap; a press already taken by something inside
//! doesn't; leaving the area cancels; releasing inside clicks.

use std::cell::Cell;
use std::rc::Rc;

use crate::input::{Button, PointerEvent, PointerKind};
use crate::modifier::Modifier;

/// What a press went through (PressInteraction).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Interaction {
    Press,
    Release,
    Cancel,
}

/// One clickable's state between events.
#[derive(Default)]
pub struct Tap {
    down: Cell<bool>,
}

impl Tap {
    pub fn is_down(&self) -> bool {
        self.down.get()
    }

    /// Handles [e]; returns what happened: the interaction (if any) and whether it clicked.
    pub fn handle(&self, e: &mut PointerEvent, enabled: bool) -> (Option<Interaction>, bool) {
        match e.kind {
            PointerKind::Press => {
                if self.down.get() {
                    // Another button while held: Compose keeps waiting for the primary's release.
                    return (None, false);
                }
                let first = e.button == Some(Button::Primary) && {
                    let b = e.buttons;
                    !(b.secondary || b.middle || b.back || b.forward)
                };
                if !enabled || !first || e.consumed || !e.inside {
                    return (None, false);
                }
                e.consume();
                self.down.set(true);
                (Some(Interaction::Press), false)
            }
            PointerKind::Move => {
                if !self.down.get() {
                    return (None, false);
                }
                if e.consumed || !e.inside {
                    self.down.set(false);
                    return (Some(Interaction::Cancel), false);
                }
                (None, false)
            }
            PointerKind::Release => {
                if !self.down.get() || e.button != Some(Button::Primary) {
                    return (None, false);
                }
                self.down.set(false);
                if e.consumed || !e.inside {
                    return (Some(Interaction::Cancel), false);
                }
                e.consume();
                (Some(Interaction::Release), enabled)
            }
            PointerKind::Cancel => {
                if self.down.replace(false) {
                    (Some(Interaction::Cancel), false)
                } else {
                    (None, false)
                }
            }
            _ => (None, false),
        }
    }
}

impl Modifier {
    /// clickable without indication: [on_click] on a primary click; [on_interaction] hears
    /// presses, releases and cancels.
    pub fn clickable(self, tap: &Rc<Tap>, enabled: bool, on_interaction: impl Fn(Interaction) + 'static, on_click: impl Fn() + 'static) -> Modifier {
        let tap = tap.clone();
        self.pointer_input(move |e| {
            let (interaction, clicked) = tap.handle(e, enabled);
            if let Some(i) = interaction {
                on_interaction(i);
            }
            if clicked {
                on_click();
            }
        })
    }

    /// pointerInput { detectTapGestures(onTap) }: taps anywhere inside; presses are consumed
    /// (so nothing behind sees them).
    pub fn on_tap(self, tap: &Rc<Tap>, on_tap: impl Fn() + 'static) -> Modifier {
        self.clickable(tap, true, |_| {}, on_tap)
    }

    /// hoverable: [on_hover] hears the pointer coming in (true) and going out (false).
    pub fn hoverable(self, hovered: &Rc<Cell<bool>>, on_hover: impl Fn(bool) + 'static) -> Modifier {
        let hovered = hovered.clone();
        self.pointer_input(move |e| match e.kind {
            PointerKind::Enter => {
                if !hovered.replace(true) {
                    on_hover(true);
                }
            }
            PointerKind::Exit if hovered.replace(false) => {
                on_hover(false);
            }
            _ => {}
        })
    }

    /// A press with the secondary button (right-click): [f] gets the press position in the
    /// window. The press is consumed.
    pub fn on_secondary_press(self, f: impl Fn(crate::geom::Point) + 'static) -> Modifier {
        self.pointer_input(move |e| {
            if e.kind == PointerKind::Press && e.button == Some(Button::Secondary) && e.buttons.secondary && e.inside {
                e.consume();
                f(e.window);
            }
        })
    }
}
