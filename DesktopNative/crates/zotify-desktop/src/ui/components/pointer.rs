//! Where something sits in the window, so a menu can open beside it (Pointer.kt).

use std::cell::Cell;
use std::rc::Rc;

use zui::geom::{Point, Rect};
use zui::modifier::Modifier;
use zui::ui::Ui;

/// Tracked as it's placed, read only when clicked.
#[derive(Clone, Default)]
pub struct Anchor(Rc<Cell<Option<Rect>>>);

impl Anchor {
    pub fn modifier(&self, m: Modifier) -> Modifier {
        let cell = self.0.clone();
        m.on_placed(move |r| cell.set(Some(r)))
    }
    /// Its bottom-right corner in the window.
    pub fn bottom_end(&self) -> Option<Point> {
        self.0.get().map(|r| Point::new(r.right(), r.bottom()))
    }
    pub fn rect(&self) -> Option<Rect> {
        self.0.get()
    }
}

#[track_caller]
pub fn remember_anchor(ui: &mut Ui) -> Anchor {
    (*ui.remember(Anchor::default)).clone()
}
