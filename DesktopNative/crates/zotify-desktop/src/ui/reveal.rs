//! What the window waits for before it's first shown: a newly opened window appears whole (its
//! page, covers and accent color in place) rather than filling in on screen. Whatever is still
//! getting the first screen ready holds a [Hold]; the window shows once none is left (or after a
//! moment, whatever is missing).

use std::cell::Cell;

thread_local! {
    static HOLDS: Cell<usize> = const { Cell::new(0) };
}

/// Held while something on screen is still on its way; dropping it lets go.
pub struct Hold(());

impl Hold {
    pub fn new() -> Hold {
        HOLDS.with(|h| h.set(h.get() + 1));
        Hold(())
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        HOLDS.with(|h| h.set(h.get().saturating_sub(1)));
        // The window may be waiting for this one.
        zui::request_frame();
    }
}

/// Whether anything is still on its way.
pub fn waiting() -> bool {
    HOLDS.with(|h| h.get() > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn holds_count_until_dropped() {
        assert!(!waiting());
        let a = Hold::new();
        let b = Hold::new();
        drop(a);
        assert!(waiting());
        drop(b);
        assert!(!waiting());
    }
}
