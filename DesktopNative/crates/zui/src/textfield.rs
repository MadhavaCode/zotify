//! A one-line text field (BasicTextField / BasicSecureTextField with TextFieldState): caret
//! blinking 500 ms on / 500 ms off while focused, mouse selection (drag, double-click word,
//! triple-click all), keyboard editing (arrows, Home/End, Ctrl+arrows by word, Backspace/
//! Delete, Ctrl+A/C/X/V/Z/Y), the IME's text, and password mode (bullets, the last typed
//! character shown for 1.5 s).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use zrt::flow::StateFlow;
use zrt::rt::{self, Job};

use crate::color::Color;
use crate::geom::{Constraints, Point, Rect};
use crate::input::{Button, Cursor, Key, KeyEvent, PointerKind};
use crate::modifier::Modifier;
use crate::text::{self, Overflow, TextStyle};
use crate::ui::Ui;

const BLINK_MS: i64 = 500;
const REVEAL_MS: i64 = 1500;
const MULTI_CLICK_MS: i64 = 300;
const BULLET: char = '\u{2022}';

type ClipGet = fn() -> Option<String>;
type ClipPut = fn(&str);

thread_local! {
    static CLIPBOARD: Cell<Option<(ClipGet, ClipPut)>> = const { Cell::new(None) };
}

/// Where copy and paste go (the app's clipboard).
pub fn set_clipboard(get: ClipGet, put: ClipPut) {
    CLIPBOARD.with(|c| c.set(Some((get, put))));
}

fn clip_get() -> Option<String> {
    CLIPBOARD.with(|c| c.get()).and_then(|(get, _)| get())
}

fn clip_put(text: &str) {
    if let Some((_, put)) = CLIPBOARD.with(|c| c.get()) {
        put(text);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EditKind {
    Typing,
    Deleting,
    Other,
}

/// TextFieldState: the text (observable) and the selection, in characters.
pub struct TextFieldState {
    pub text: StateFlow<String>,
    /// (anchor, caret), character indices.
    selection: Cell<(usize, usize)>,
    undo: RefCell<Vec<(String, (usize, usize))>>,
    redo: RefCell<Vec<(String, (usize, usize))>>,
    last_edit: Cell<EditKind>,
    reveal: Rc<Cell<Option<usize>>>,
    reveal_job: RefCell<Option<Job>>,
    blink_on: Rc<Cell<bool>>,
    blink_job: RefCell<Option<Job>>,
    scroll: Cell<f32>,
    focused: Cell<bool>,
    focus_id: u64,
    clicks: Cell<(i64, u32)>,
    dragging: Cell<bool>,
    /// What a drag selects by (1 characters, 2 words, 3 everything) and where it started.
    drag_unit: Cell<(u32, usize, usize)>,
}

fn next_focus_id() -> u64 {
    thread_local! {
        static NEXT: Cell<u64> = const { Cell::new(0x7E57_0000_0000_0000) };
    }
    NEXT.with(|n| {
        let v = n.get() + 1;
        n.set(v);
        v
    })
}

impl TextFieldState {
    pub fn new(initial: &str) -> Rc<TextFieldState> {
        let len = initial.chars().count();
        Rc::new(TextFieldState {
            text: StateFlow::new(initial.to_string()),
            selection: Cell::new((len, len)),
            undo: RefCell::new(Vec::new()),
            redo: RefCell::new(Vec::new()),
            last_edit: Cell::new(EditKind::Other),
            reveal: Rc::new(Cell::new(None)),
            reveal_job: RefCell::new(None),
            blink_on: Rc::new(Cell::new(true)),
            blink_job: RefCell::new(None),
            scroll: Cell::new(0.0),
            focused: Cell::new(false),
            focus_id: next_focus_id(),
            clicks: Cell::new((0, 0)),
            dragging: Cell::new(false),
            drag_unit: Cell::new((1, 0, 0)),
        })
    }

    pub fn get(&self) -> String {
        self.text.get()
    }

    pub fn is_empty(&self) -> bool {
        self.text.with(|t| t.is_empty())
    }

    /// The focus target id (to focus it: zui::focus(id)).
    pub fn focus_id(&self) -> u64 {
        self.focus_id
    }

    pub fn is_focused(&self) -> bool {
        self.focused.get()
    }

    /// setTextAndPlaceCursorAtEnd.
    pub fn set_text(&self, text: &str) {
        self.push_undo(EditKind::Other);
        let len = text.chars().count();
        self.text.set(text.to_string());
        self.selection.set((len, len));
        self.changed();
    }

    /// clearText.
    pub fn clear(&self) {
        self.set_text("");
    }

    fn chars(&self) -> Vec<char> {
        self.text.with(|t| t.chars().collect())
    }

    fn range(&self) -> (usize, usize) {
        let (a, c) = self.selection.get();
        (a.min(c), a.max(c))
    }

    fn push_undo(&self, kind: EditKind) {
        if kind == EditKind::Other || kind != self.last_edit.get() {
            let mut undo = self.undo.borrow_mut();
            undo.push((self.text.get(), self.selection.get()));
            if undo.len() > 100 {
                undo.remove(0);
            }
            self.redo.borrow_mut().clear();
        }
        self.last_edit.set(kind);
    }

    fn replace(&self, start: usize, end: usize, with: &str, kind: EditKind) {
        self.push_undo(kind);
        let chars = self.chars();
        let mut s: String = chars[..start.min(chars.len())].iter().collect();
        s.push_str(with);
        s.extend(chars[end.min(chars.len())..].iter());
        let caret = start + with.chars().count();
        self.text.set(s);
        self.selection.set((caret, caret));
        self.changed();
    }

    fn insert(&self, typed: &str, secure: bool) {
        let (s, e) = self.range();
        self.replace(s, e, typed, EditKind::Typing);
        // Password fields show the character just typed for a moment.
        if secure && typed.chars().count() == 1 && s == e {
            self.reveal.set(Some(s));
            self.schedule_hide();
        } else {
            self.reveal.set(None);
        }
    }

    fn schedule_hide(&self) {
        let reveal = self.reveal.clone();
        let job = rt::spawn(async move {
            rt::sleep_ms(REVEAL_MS).await;
            reveal.set(None);
            crate::request_frame();
        });
        if let Some(old) = self.reveal_job.borrow_mut().replace(job) {
            old.cancel();
        }
    }

    fn changed(&self) {
        self.restart_blink();
        crate::request_frame();
    }

    fn select(&self, anchor: usize, caret: usize) {
        let len = self.text.with(|t| t.chars().count());
        let sel = (anchor.min(len), caret.min(len));
        if sel != self.selection.get() {
            self.selection.set(sel);
            self.last_edit.set(EditKind::Other);
            self.changed();
        }
    }

    pub fn select_all(&self) {
        let len = self.text.with(|t| t.chars().count());
        self.select(0, len);
    }

    fn undo(&self) {
        let Some((text, sel)) = self.undo.borrow_mut().pop() else {
            return;
        };
        self.redo.borrow_mut().push((self.text.get(), self.selection.get()));
        self.text.set(text);
        self.selection.set(sel);
        self.last_edit.set(EditKind::Other);
        self.changed();
    }

    fn redo(&self) {
        let Some((text, sel)) = self.redo.borrow_mut().pop() else {
            return;
        };
        self.undo.borrow_mut().push((self.text.get(), self.selection.get()));
        self.text.set(text);
        self.selection.set(sel);
        self.last_edit.set(EditKind::Other);
        self.changed();
    }

    /// Caret shown, then blinking (only while focused in a focused window).
    fn restart_blink(&self) {
        self.blink_on.set(true);
        if let Some(job) = self.blink_job.borrow_mut().take() {
            job.cancel();
        }
        if !self.focused.get() || !crate::window_focused() {
            return;
        }
        let blink = self.blink_on.clone();
        let job = rt::spawn(async move {
            loop {
                rt::sleep_ms(BLINK_MS).await;
                blink.set(false);
                crate::request_frame();
                rt::sleep_ms(BLINK_MS).await;
                blink.set(true);
                crate::request_frame();
            }
        });
        *self.blink_job.borrow_mut() = Some(job);
    }

    fn set_focused(&self, focused: bool) {
        if self.focused.replace(focused) == focused {
            return;
        }
        if !focused {
            self.reveal.set(None);
            if let Some(job) = self.blink_job.borrow_mut().take() {
                job.cancel();
            }
            self.dragging.set(false);
        } else {
            self.restart_blink();
        }
        crate::request_frame();
    }
}

impl Drop for TextFieldState {
    fn drop(&mut self) {
        if let Some(job) = self.blink_job.borrow_mut().take() {
            job.cancel();
        }
        if let Some(job) = self.reveal_job.borrow_mut().take() {
            job.cancel();
        }
    }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn word_left(chars: &[char], from: usize) -> usize {
    let mut i = from.min(chars.len());
    while i > 0 && !is_word(chars[i - 1]) {
        i -= 1;
    }
    while i > 0 && is_word(chars[i - 1]) {
        i -= 1;
    }
    i
}

fn word_right(chars: &[char], from: usize) -> usize {
    let mut i = from.min(chars.len());
    while i < chars.len() && !is_word(chars[i]) {
        i += 1;
    }
    while i < chars.len() && is_word(chars[i]) {
        i += 1;
    }
    i
}

fn word_at(chars: &[char], at: usize) -> (usize, usize) {
    if chars.is_empty() {
        return (0, 0);
    }
    let at = at.min(chars.len() - 1);
    let kind = is_word(chars[at]);
    let mut s = at;
    while s > 0 && is_word(chars[s - 1]) == kind && !chars[s - 1].is_whitespace() == !chars[at].is_whitespace() {
        s -= 1;
    }
    let mut e = at + 1;
    while e < chars.len() && is_word(chars[e]) == kind && !chars[e].is_whitespace() == !chars[at].is_whitespace() {
        e += 1;
    }
    (s, e)
}

/// How a field looks and what it does.
#[derive(Clone)]
pub struct FieldOptions {
    pub style: TextStyle,
    pub color: Color,
    pub cursor: Color,
    /// Selection highlight (Material: primary at 40 %).
    pub selection: Color,
    /// Password field; Some(true) shows the text.
    pub secure: Option<bool>,
    pub enabled: bool,
    /// The keyboard action (Enter).
    pub on_submit: Option<Rc<dyn Fn()>>,
    /// Keys before the field sees them (onPreviewKeyEvent on the field).
    pub on_preview_key: Option<Rc<dyn Fn(&KeyEvent) -> bool>>,
    pub on_focus: Option<Rc<dyn Fn(bool)>>,
}

impl FieldOptions {
    pub fn new(style: TextStyle, color: Color, cursor: Color, selection: Color) -> FieldOptions {
        FieldOptions { style, color, cursor, selection, secure: None, enabled: true, on_submit: None, on_preview_key: None, on_focus: None }
    }
}

/// What's drawn: the shown string and how its characters map to the text's.
fn shown(state: &TextFieldState, secure: Option<bool>) -> (String, Vec<usize>) {
    let preedit = if state.focused.get() { crate::preedit() } else { String::new() };
    let chars = state.chars();
    let caret = state.selection.get().1.min(chars.len());
    let mut out = String::new();
    // byte offset of each text char index (and of the end) in `out`.
    let mut map = Vec::with_capacity(chars.len() + 1);
    for (i, c) in chars.iter().enumerate() {
        if i == caret && !preedit.is_empty() {
            out.push_str(&preedit);
        }
        map.push(out.len());
        let c = match secure {
            Some(false) if state.reveal.get() != Some(i) => BULLET,
            _ => *c,
        };
        out.push(c);
    }
    if caret == chars.len() && !preedit.is_empty() {
        out.push_str(&preedit);
    }
    map.push(out.len());
    (out, map)
}

impl Ui<'_> {
    /// BasicTextField (one line): fills the width it's given (at least its text), as tall as one
    /// line of [options.style].
    #[track_caller]
    pub fn text_field(&mut self, state: &Rc<TextFieldState>, options: &FieldOptions, modifier: Modifier) {
        let scale = self.scale();
        let secure = options.secure;
        let (shown_text, map) = shown(state, secure);
        let paragraph = text::layout(&shown_text, &options.style, scale, None, 1, Overflow::Clip, false);
        let line = paragraph.lines.first().cloned();
        let height = paragraph.height.ceil() as i32;
        let text_w = paragraph.width;
        let caret_w = (2.0 * scale).floor().max(1.0);

        let st = state.clone();
        let on_focus = options.on_focus.clone();
        let focus = move |f: bool| {
            st.set_focused(f);
            crate::set_text_input_active(f);
            if let Some(cb) = &on_focus {
                cb(f);
            }
        };

        // Pointer: place the caret, select by dragging, double/triple click.
        let st = state.clone();
        let line_p = line.clone();
        let map_p = map.clone();
        let enabled = options.enabled;
        let pointer = move |e: &mut crate::input::PointerEvent| {
            if !enabled {
                return;
            }
            let index_at = |x: f32| -> usize {
                let Some(line) = &line_p else { return 0 };
                let byte = text::index_at(line, x + st.scroll.get());
                map_p.iter().position(|b| *b >= byte).unwrap_or(map_p.len() - 1)
            };
            match e.kind {
                PointerKind::Press if e.button == Some(Button::Primary) && !e.consumed => {
                    e.consume();
                    crate::focus(st.focus_id);
                    let at = index_at(e.position.x);
                    let (last, count) = st.clicks.get();
                    let count = if e.time_ms - last <= MULTI_CLICK_MS { count % 3 + 1 } else { 1 };
                    st.clicks.set((e.time_ms, count));
                    let chars = st.chars();
                    match count {
                        2 => {
                            let (s, en) = word_at(&chars, at);
                            st.select(s, en);
                            st.drag_unit.set((2, s, en));
                        }
                        3 => {
                            st.select_all();
                            st.drag_unit.set((3, 0, chars.len()));
                        }
                        _ => {
                            if e.mods.shift {
                                st.select(st.selection.get().0, at);
                            } else {
                                st.select(at, at);
                            }
                            st.drag_unit.set((1, st.selection.get().0, st.selection.get().0));
                        }
                    }
                    st.dragging.set(true);
                }
                PointerKind::Move if st.dragging.get() && e.buttons.primary => {
                    let at = index_at(e.position.x);
                    let chars = st.chars();
                    match st.drag_unit.get() {
                        (2, s, en) => {
                            let (ws, we) = word_at(&chars, at);
                            if at < s { st.select(en, ws) } else { st.select(s, we.max(en)) }
                        }
                        (3, _, _) => {}
                        (_, anchor, _) => st.select(anchor, at),
                    }
                }
                PointerKind::Release | PointerKind::Cancel => st.dragging.set(false),
                _ => {}
            }
        };

        // Keys.
        let st = state.clone();
        let submit = options.on_submit.clone();
        let preview = options.on_preview_key.clone();
        let key = move |e: &KeyEvent| -> bool {
            if let Some(p) = &preview
                && p(e)
            {
                return true;
            }
            if !e.down || !enabled {
                return false;
            }
            let chars = st.chars();
            let len = chars.len();
            let (anchor, caret) = st.selection.get();
            let (s, en) = st.range();
            let ctrl = e.mods.ctrl;
            let shift = e.mods.shift;
            let move_to = |to: usize| {
                if shift { st.select(anchor, to) } else { st.select(to, to) }
            };
            match &e.key {
                Key::Enter => {
                    if let Some(f) = &submit {
                        f();
                    }
                    return true;
                }
                Key::Left => {
                    let to = if ctrl {
                        word_left(&chars, caret)
                    } else if s != en && !shift {
                        s
                    } else {
                        caret.saturating_sub(1)
                    };
                    move_to(to);
                    return true;
                }
                Key::Right => {
                    let to = if ctrl {
                        word_right(&chars, caret)
                    } else if s != en && !shift {
                        en
                    } else {
                        (caret + 1).min(len)
                    };
                    move_to(to);
                    return true;
                }
                Key::Home | Key::Up => {
                    move_to(0);
                    return true;
                }
                Key::End | Key::Down => {
                    move_to(len);
                    return true;
                }
                Key::Backspace => {
                    if s != en {
                        st.replace(s, en, "", EditKind::Deleting);
                    } else if caret > 0 {
                        let from = if ctrl { word_left(&chars, caret) } else { caret - 1 };
                        st.replace(from, caret, "", EditKind::Deleting);
                    }
                    st.reveal.set(None);
                    return true;
                }
                Key::Delete => {
                    if s != en {
                        st.replace(s, en, "", EditKind::Deleting);
                    } else if caret < len {
                        let to = if ctrl { word_right(&chars, caret) } else { caret + 1 };
                        st.replace(caret, to, "", EditKind::Deleting);
                    }
                    st.reveal.set(None);
                    return true;
                }
                Key::Char(c) if ctrl && !e.mods.alt => {
                    match c {
                        'a' => st.select_all(),
                        'c' => {
                            if secure.is_none() && s != en {
                                clip_put(&chars[s..en].iter().collect::<String>());
                            }
                        }
                        'x' => {
                            if secure.is_none() && s != en {
                                clip_put(&chars[s..en].iter().collect::<String>());
                                st.replace(s, en, "", EditKind::Other);
                            }
                        }
                        'v' => {
                            if let Some(t) = clip_get() {
                                let one_line: String = t.chars().filter(|c| *c != '\n' && *c != '\r').collect();
                                st.replace(s, en, &one_line, EditKind::Other);
                                st.reveal.set(None);
                            }
                        }
                        'z' => {
                            if shift {
                                st.redo()
                            } else {
                                st.undo()
                            }
                        }
                        'y' => st.redo(),
                        _ => return false,
                    }
                    return true;
                }
                _ => {}
            }
            if let Some(t) = &e.text
                && !ctrl
                && !e.mods.alt
                && !t.is_empty()
            {
                st.insert(t, secure.is_some());
                return true;
            }
            false
        };

        // Drawing: selection, text, caret; scrolled to keep the caret in view.
        let st = state.clone();
        let opts = options.clone();
        let para = paragraph.clone();
        let draw = move |d: &mut crate::record::DrawScope| {
            let (w, h) = d.size;
            let Some(line) = &line else { return };
            let x_of = |i: usize| text::caret_x(line, map.get(i).copied().unwrap_or(0));
            let (anchor, caret) = st.selection.get();
            let caret_x = x_of(caret);
            // Keep the caret visible (TextFieldScrollerPosition).
            let max_scroll = (text_w + caret_w - w).max(0.0);
            let mut scroll = st.scroll.get().min(max_scroll);
            if st.focused.get() {
                if caret_x - scroll > w - caret_w {
                    scroll = caret_x + caret_w - w;
                } else if caret_x - scroll < 0.0 {
                    scroll = caret_x;
                }
            }
            let scroll = scroll.clamp(0.0, max_scroll);
            st.scroll.set(scroll);
            let (s, e) = (anchor.min(caret), anchor.max(caret));
            if s != e && st.focused.get() {
                let x0 = x_of(s) - scroll;
                let x1 = x_of(e) - scroll;
                d.rect(opts.selection, Rect::new(x0, 0.0, x1 - x0, para.height));
            }
            d.text(para.clone(), Point::new(-scroll, 0.0), opts.color);
            if st.focused.get() && crate::window_focused() && s == e && st.blink_on.get() {
                let cx = (caret_x - scroll + caret_w / 2.0).min(w - caret_w / 2.0).max(caret_w / 2.0);
                let cx = if caret_w as i32 % 2 == 1 { cx.floor() + 0.5 } else { cx.round() };
                d.line(opts.cursor, Point::new(cx, 0.0), Point::new(cx, para.height.min(h.max(para.height))), caret_w);
            }
        };

        let st_id = state.focus_id;
        let m = modifier.focusable(st_id, focus).on_key(key).pointer_input(pointer).cursor(Cursor::Text).clip_to_bounds().draw_behind(draw);
        self.custom(
            m,
            move |_, c: Constraints| {
                let w = if c.has_bounded_width() { c.max_w } else { c.constrain_w((text_w + caret_w).ceil() as i32) };
                (c.constrain_w(w), c.constrain_h(height))
            },
            |_| {},
        );
    }
}
