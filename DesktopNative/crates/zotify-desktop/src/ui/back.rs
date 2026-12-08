//! "Back" on the desktop (Esc, the mouse's back button, Alt+←), handed to whatever is on top:
//! an open menu or dialog first, then the page (Back.kt).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use zui::ui::Ui;

struct Entry {
    enabled: Cell<bool>,
    on_back: RefCell<Rc<dyn Fn()>>,
}

#[derive(Default)]
pub struct BackDispatcher {
    entries: RefCell<Vec<Rc<Entry>>>,
}

impl BackDispatcher {
    /// Goes back once. False if nothing wanted it.
    pub fn back(&self) -> bool {
        let top = self.entries.borrow().iter().rev().find(|e| e.enabled.get()).cloned();
        match top {
            Some(entry) => {
                let f = entry.on_back.borrow().clone();
                f();
                true
            }
            None => false,
        }
    }
}

/// BackHandler(enabled) { onBack }: the newest one on screen goes first.
#[track_caller]
pub fn back_handler(ui: &mut Ui, enabled: bool, on_back: impl Fn() + 'static) {
    let Some(dispatcher) = ui.local::<BackDispatcher>() else {
        return;
    };
    let entry: Rc<Rc<Entry>> = ui.remember(|| Rc::new(Entry { enabled: Cell::new(enabled), on_back: RefCell::new(Rc::new(|| {})) }));
    let entry: Rc<Entry> = (*entry).clone();
    *entry.on_back.borrow_mut() = Rc::new(on_back);
    let e = entry.clone();
    ui.side_effect(move || e.enabled.set(enabled));
    let e = entry.clone();
    ui.disposable_effect(&(), move || {
        dispatcher.entries.borrow_mut().push(e.clone());
        Box::new(move || dispatcher.entries.borrow_mut().retain(|x| !Rc::ptr_eq(x, &e)))
    });
}
