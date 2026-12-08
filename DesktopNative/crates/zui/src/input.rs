//! Input: pointer events delivered along the hit path (child first, like Compose's Main pass;
//! Initial-pass handlers first, parent first), pointer capture while a button is down, hover
//! enter/exit, the mouse cursor, keyboard focus and key events.

use std::rc::Rc;

use crate::geom::Point;
use crate::modifier::{KeyFn, PointerFn};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Hash)]
pub enum Cursor {
    #[default]
    Default,
    Hand,
    Text,
    Grab,
    Grabbing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerKind {
    Press,
    Release,
    Move,
    Enter,
    Exit,
    Scroll,
    /// The gesture ended without a release reaching this handler (the window lost the
    /// pointer, or the handler went away).
    Cancel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Primary,
    Secondary,
    Middle,
    Back,
    Forward,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Buttons {
    pub primary: bool,
    pub secondary: bool,
    pub middle: bool,
    pub back: bool,
    pub forward: bool,
}

impl Buttons {
    pub fn any(&self) -> bool {
        self.primary || self.secondary || self.middle || self.back || self.forward
    }
    pub fn set(&mut self, button: Button, down: bool) {
        match button {
            Button::Primary => self.primary = down,
            Button::Secondary => self.secondary = down,
            Button::Middle => self.middle = down,
            Button::Back => self.back = down,
            Button::Forward => self.forward = down,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeyMods {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub logo: bool,
}

/// A pointer event as one handler sees it.
#[derive(Clone, Debug)]
pub struct PointerEvent {
    pub kind: PointerKind,
    /// In the handler's own coordinates (its modifier's rect, layers undone).
    pub position: Point,
    /// In the window.
    pub window: Point,
    /// The handler's area size.
    pub size: (f32, f32),
    pub buttons: Buttons,
    /// The button that changed (Press/Release).
    pub button: Option<Button>,
    /// Wheel: lines (or pixels when [precise]) to scroll; positive y = down/towards the end.
    pub scroll: (f32, f32),
    pub precise: bool,
    pub consumed: bool,
    pub time_ms: i64,
    pub mods: KeyMods,
    /// Whether the pointer is inside this handler's area.
    pub inside: bool,
}

impl PointerEvent {
    pub fn consume(&mut self) {
        self.consumed = true;
    }
}

/// Keys Zotify handles.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Key {
    Escape,
    Enter,
    Tab,
    Backspace,
    Delete,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Space,
    F5,
    BrowserBack,
    /// A character key (lowercase for letters).
    Char(char),
    Other,
}

#[derive(Clone, Debug)]
pub struct KeyEvent {
    pub key: Key,
    pub down: bool,
    pub repeat: bool,
    /// Text this key types (for text fields), if any.
    pub text: Option<String>,
    pub mods: KeyMods,
}

/// A pointer handler found by hit testing (which node and modifier, and how to reach its
/// coordinates).
#[derive(Clone)]
pub struct Hit {
    pub node_key: u64,
    pub mod_index: usize,
    pub handler: PointerFn,
    pub initial: bool,
    /// Window → handler coordinates.
    pub to_local: tiny_skia::Transform,
    pub size: (f32, f32),
    /// Where it can be hit (window; its clips).
    pub clip: crate::geom::Rect,
    /// The ancestry of the node (keys from the root), to find ancestors on the path.
    pub depth_path: Rc<[u64]>,
}

/// A key handler on the focus path.
#[derive(Clone)]
pub struct KeyTarget {
    pub node_key: u64,
    pub handler: KeyFn,
    pub preview: bool,
    pub depth_path: Rc<[u64]>,
}
