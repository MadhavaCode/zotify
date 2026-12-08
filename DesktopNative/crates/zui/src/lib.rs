//! zui: the small UI engine Zotify's desktop app is drawn with. It follows Jetpack Compose's
//! rules closely (layout, modifiers, springs, text metrics) so the Kotlin screens port almost
//! line by line, but draws on the CPU into one window buffer and repaints only what changed.

// Callbacks are spelled out where they're stored (Rc<dyn Fn(..)>): clearer here than aliases.
#![allow(clippy::type_complexity)]

pub mod anim;
pub mod color;
pub mod engine;
pub mod geom;
pub mod gesture;
mod gradient;
pub mod input;
pub mod lazy;
pub mod modifier;
pub mod paint;
pub mod progress;
pub mod record;
pub mod render;
pub mod scroll;
pub mod text;
pub mod textfield;
pub mod transition;
pub mod tree;
pub mod ui;
pub mod vector;
pub mod velocity;

pub use color::Color;

thread_local! {
    static FRAME_HOOK: std::cell::RefCell<Option<std::rc::Rc<dyn Fn()>>> = const { std::cell::RefCell::new(None) };
    static DRAW_HOOK: std::cell::RefCell<Option<std::rc::Rc<dyn Fn()>>> = const { std::cell::RefCell::new(None) };
}

/// Sets what [request_draw] calls.
pub fn set_draw_hook(hook: impl Fn() + 'static) {
    DRAW_HOOK.with(|h| *h.borrow_mut() = Some(std::rc::Rc::new(hook)));
}

/// Only something read while drawing changed (a draw closure's cell): paint again without
/// building the frame (a progress line moving on).
pub fn request_draw() {
    let hook = DRAW_HOOK.with(|h| h.borrow().clone());
    if let Some(hook) = hook {
        hook();
    }
}

/// Sets what [request_frame] calls (the window asks for a redraw).
pub fn set_frame_hook(hook: impl Fn() + 'static) {
    FRAME_HOOK.with(|h| *h.borrow_mut() = Some(std::rc::Rc::new(hook)));
}

thread_local! {
    static OFFSCREEN: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// Runs [f] (building part of the frame) marked off screen when [offscreen].
pub fn offscreen_while<T>(offscreen: bool, f: impl FnOnce() -> T) -> T {
    if !offscreen {
        return f();
    }
    OFFSCREEN.with(|o| o.set(o.get() + 1));
    let out = f();
    OFFSCREEN.with(|o| o.set(o.get() - 1));
    out
}

/// Whether what's being built now is off screen: a list item built ahead of scrolling into
/// view (its pictures can load without anyone waiting on them).
pub fn building_offscreen() -> bool {
    OFFSCREEN.with(|o| o.get() > 0)
}

/// Something on screen changed: draw a new frame soon.
pub fn request_frame() {
    let hook = FRAME_HOOK.with(|h| h.borrow().clone());
    if let Some(hook) = hook {
        hook();
    }
}

/// Window-level state the app and widgets share with the window host: focus requests, whether
/// a text field wants the keyboard (IME), the IME's preedit text, the window's focus.
mod window_state {
    use std::cell::{Cell, RefCell};

    thread_local! {
        pub(crate) static FOCUS_REQUESTS: RefCell<Vec<Option<u64>>> = const { RefCell::new(Vec::new()) };
        pub(crate) static FOCUSED: Cell<Option<u64>> = const { Cell::new(None) };
        pub(crate) static TEXT_INPUT: Cell<bool> = const { Cell::new(false) };
        pub(crate) static PREEDIT: RefCell<String> = const { RefCell::new(String::new()) };
        pub(crate) static WINDOW_FOCUSED: Cell<bool> = const { Cell::new(false) };
    }
}

/// Asks for keyboard focus on the focus target [id] (applied before the next event or frame).
pub fn focus(id: u64) {
    window_state::FOCUS_REQUESTS.with(|r| r.borrow_mut().push(Some(id)));
    request_frame();
}

/// Takes keyboard focus away from whatever has it.
pub fn clear_focus() {
    window_state::FOCUS_REQUESTS.with(|r| r.borrow_mut().push(None));
    request_frame();
}

/// The focus requests waiting (the window host applies them).
pub fn take_focus_requests() -> Vec<Option<u64>> {
    window_state::FOCUS_REQUESTS.with(|r| std::mem::take(&mut *r.borrow_mut()))
}

/// The focus target that has the keyboard.
pub fn focused() -> Option<u64> {
    window_state::FOCUSED.with(|f| f.get())
}

pub(crate) fn set_focused(id: Option<u64>) {
    window_state::FOCUSED.with(|f| f.set(id));
}

/// Whether a text field has the keyboard (the window turns IME on).
pub fn text_input_active() -> bool {
    window_state::TEXT_INPUT.with(|t| t.get())
}

pub fn set_text_input_active(active: bool) {
    window_state::TEXT_INPUT.with(|t| t.set(active));
}

/// Text the IME is composing.
pub fn preedit() -> String {
    window_state::PREEDIT.with(|p| p.borrow().clone())
}

pub fn set_preedit(text: String) {
    let changed = window_state::PREEDIT.with(|p| {
        let mut p = p.borrow_mut();
        if *p != text {
            *p = text;
            true
        } else {
            false
        }
    });
    if changed {
        request_frame();
    }
}

/// Whether the window has keyboard focus (the caret blinks only then).
pub fn window_focused() -> bool {
    window_state::WINDOW_FOCUSED.with(|f| f.get())
}

pub fn set_window_focused(focused: bool) {
    window_state::WINDOW_FOCUSED.with(|f| f.set(focused));
    request_frame();
}
