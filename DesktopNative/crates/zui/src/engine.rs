//! One window's UI: builds frames, lays them out, records and paints them, and routes input
//! to what was drawn. No windowing here: the app feeds it sizes, time and input, and shows the
//! frame image.

use std::collections::HashMap;
use std::rc::Rc;

use crate::color::Color;
use crate::geom::{IRect, Point, Rect};
use crate::input::{Button, Buttons, Cursor, Hit, KeyEvent, KeyMods, PointerEvent, PointerKind};
use crate::modifier::{Align, Modifier};
use crate::record::Recorder;
use crate::render::{Light, Renderer};
use crate::tree::{Kind, Tree};
use crate::ui::{ConstraintsWatch, Store, Ui};

/// Input state carried between events.
#[derive(Default)]
struct Pointer {
    position: Option<Point>,
    buttons: Buttons,
    mods: KeyMods,
    /// While a button is down: the handlers that got the press.
    captured: Vec<(u64, usize)>,
    /// Handlers under the pointer (for enter/exit).
    hovered: Vec<(u64, usize)>,
}

pub struct Engine {
    pub tree: Tree,
    store: Store,
    recorder: Recorder,
    pub renderer: Renderer,
    pointer: Pointer,
    focused: Option<u64>,
    focus_changes: Vec<(u64, bool)>,
    /// The focused target's callback, kept so a target that leaves the UI still hears it lost
    /// focus (Typing.kt's onDispose: a field removed while focused stops counting as typing).
    focused_callback: Option<(u64, Rc<dyn Fn(bool)>)>,
    sizes: HashMap<u64, (i32, i32)>,
    pub size: (i32, i32),
    pub scale: f32,
    /// Paint everything next frame (after a resize or when the window shows again).
    pub full_repaint: bool,
    /// Frames are built, laid out and recorded but not painted (nothing shows them yet); the
    /// first one painted after is painted whole.
    pub hold_paint: bool,
    /// Frames built (for tests and measurements).
    pub frames: u64,
}

impl Engine {
    pub fn new(background: Color) -> Engine {
        Engine {
            tree: Tree::default(),
            store: Store::default(),
            recorder: Recorder::default(),
            renderer: Renderer::new(background),
            pointer: Pointer::default(),
            focused: None,
            focus_changes: Vec::new(),
            focused_callback: None,
            sizes: HashMap::new(),
            size: (0, 0),
            scale: 1.0,
            full_repaint: true,
            hold_paint: false,
            frames: 0,
        }
    }

    /// Builds, lays out, records and paints a frame. Returns the damaged rects (empty when
    /// nothing changed on screen).
    /// With [rebuild] false (only draw-time values changed) the last frame's tree is recorded
    /// and painted again without building it.
    pub fn frame(&mut self, w: i32, h: i32, scale: f32, frame_ns: i64, rebuild: bool, build: &mut dyn FnMut(&mut Ui)) -> Vec<IRect> {
        self.frames += 1;
        // withFrameNanos callbacks first: what they change is built into this frame.
        let rebuild = crate::anim::run_frame_callbacks(frame_ns) || rebuild;
        let same_size = (w, h) == self.size && scale == self.scale;
        if !same_size {
            self.full_repaint = true;
        }
        if !rebuild && same_size && !self.tree.nodes.is_empty() {
            crate::anim::tick(frame_ns);
            return self.paint(w, h, scale);
        }
        self.size = (w, h);
        self.scale = scale;
        crate::anim::tick(frame_ns);
        let mut after: Vec<Box<dyn FnOnce()>> = Vec::new();
        let mut watches: Vec<ConstraintsWatch> = Vec::new();
        for _pass in 0..4 {
            self.tree.clear();
            self.tree.scale = scale;
            self.store.begin();
            after.clear();
            watches.clear();
            {
                let mut ui = Ui::new(&mut self.tree, &mut self.store, (w, h), &mut after, &mut watches);
                ui.node_at(0x0000_0000_0000_0001, Kind::Box { align: Align::TOP_START, propagate_min: true }, Modifier::new(), |ui| {
                    build(ui);
                    ui.build_overlays();
                });
            }
            self.tree.layout(0, w, h);
            for watch in &watches {
                let actual = self.tree.nodes.get(watch.node).map(|n| n.constraints);
                if actual.is_some() && actual != watch.used {
                    watch.cell.set(actual);
                    self.tree.rebuild = true;
                }
            }
            if !self.tree.rebuild {
                break;
            }
        }
        // Clean-ups of what left, then effects of this frame.
        for f in self.store.sweep() {
            f();
        }
        for f in after {
            f();
        }
        crate::text::trim();
        self.record(w, h);
        // Size and placement callbacks.
        let sized: Vec<_> = std::mem::take(&mut self.recorder.sized);
        let mut seen = HashMap::new();
        for (f, key, size) in sized {
            if self.sizes.get(&key) != Some(&size) {
                f(size.0, size.1);
            }
            seen.insert(key, size);
        }
        self.sizes = seen;
        let placed: Vec<_> = std::mem::take(&mut self.recorder.placed);
        for (f, rect) in placed {
            f(rect);
        }
        // Focus: a focused target that left the UI loses focus.
        if let Some(id) = self.focused
            && !self.recorder.focusables.iter().any(|f| f.id == id)
        {
            self.focused = None;
            self.focus_changes.push((id, false));
        }
        self.deliver_focus_changes();
        self.paint_recorded(w, h, scale)
    }

    /// Records and paints the current tree again (e.g. once [hold_paint] is lifted).
    pub fn paint(&mut self, w: i32, h: i32, scale: f32) -> Vec<IRect> {
        self.record(w, h);
        self.recorder.sized.clear();
        self.recorder.placed.clear();
        self.paint_recorded(w, h, scale)
    }

    /// Records the tree into the display list (what draws where).
    fn record(&mut self, w: i32, h: i32) {
        crate::paint::begin_record();
        self.recorder.record(&self.tree, 0, w as f32, h as f32);
        crate::paint::end_record();
    }

    fn paint_recorded(&mut self, w: i32, h: i32, scale: f32) -> Vec<IRect> {
        if self.hold_paint {
            self.full_repaint = true;
            self.update_hover();
            return Vec::new();
        }
        let light = Light::for_window(w as f32, h as f32, scale);
        let full = std::mem::take(&mut self.full_repaint);
        let damage = self.renderer.render(&self.recorder.list, w.max(1) as u32, h.max(1) as u32, light, full).to_vec();
        // What's under a still pointer may have changed.
        self.update_hover();
        damage
    }

    /// What the renderer holds (see [Renderer::memory]).
    pub fn memory(&self) -> (usize, usize, usize, usize) {
        self.renderer.memory()
    }

    /// The window went quiet (nothing moving): lets go of what only painting needed (see
    /// [Renderer::trim]). Nothing changes on screen.
    pub fn trim(&mut self) {
        self.renderer.trim();
    }

    /// The window has been quiet a while: as [trim], and the images of pages you can't go
    /// back to ([Renderer::settle]), the glow images not on screen, and the images list items
    /// were kept as since they faded in (drawn straight from the next frame, which this asks
    /// for if there are any: the rows look the same, and their images go). Quick navigation
    /// keeps them all (a tab switch or scroll right after copies them, as before).
    pub fn settle(&mut self) {
        self.renderer.trim();
        self.renderer.settle();
        crate::paint::trim_fill_images();
        if crate::lazy::settle_items() {
            crate::request_frame();
        }
    }

    /// Frees memory while the window is closed (next frame paints everything).
    pub fn release(&mut self) {
        self.renderer.release();
        self.recorder.clear();
        self.tree.nodes = Vec::new();
        self.full_repaint = true;
        crate::text::release_caches();
        crate::paint::release_fill_images();
    }

    /// Forgets all remembered UI state (running clean-ups).
    pub fn reset(&mut self) {
        for f in self.store.clear() {
            f();
        }
    }

    pub fn cursor(&self) -> Cursor {
        let Some(p) = self.pointer.position else {
            return Cursor::Default;
        };
        self.recorder.cursors.iter().rev().find(|(r, _, _, _)| r.contains(p)).map(|(_, _, c, _)| *c).unwrap_or_default()
    }

    /// Text and tags on screen (for tours and tests).
    pub fn texts(&self) -> &[(Rc<str>, Rect)] {
        &self.recorder.texts
    }
    pub fn tags(&self) -> &[(Rc<str>, Rect)] {
        &self.recorder.tags
    }

    // Pointer

    fn hits_at(&self, p: Point) -> Vec<Hit> {
        let inside = |h: &Hit| -> bool {
            if !h.clip.contains(p) {
                return false;
            }
            let mut q = tiny_skia::Point::from_xy(p.x, p.y);
            h.to_local.map_point(&mut q);
            q.x >= 0.0 && q.y >= 0.0 && q.x < h.size.0 && q.y < h.size.1
        };
        let hits = &self.recorder.hits;
        let Some(top) = hits.iter().rposition(inside) else {
            return Vec::new();
        };
        let target = &hits[top];
        let mut path: Vec<Hit> = hits[..=top]
            .iter()
            .filter(|h| {
                inside(h)
                    && (h.node_key == target.node_key && h.mod_index <= target.mod_index
                        || target.depth_path.contains(&h.node_key) && h.depth_path.len() <= target.depth_path.len())
            })
            .cloned()
            .collect();
        // Main pass order: deepest first, inner modifiers first.
        path.sort_by(|a, b| b.depth_path.len().cmp(&a.depth_path.len()).then(b.mod_index.cmp(&a.mod_index)));
        path
    }

    fn find(&self, key: (u64, usize)) -> Option<Hit> {
        self.recorder.hits.iter().find(|h| h.node_key == key.0 && h.mod_index == key.1).cloned()
    }

    fn event(&self, hit: &Hit, kind: PointerKind, window: Point, button: Option<Button>, scroll: (f32, f32), precise: bool) -> PointerEvent {
        let mut q = tiny_skia::Point::from_xy(window.x, window.y);
        hit.to_local.map_point(&mut q);
        let inside = hit.clip.contains(window) && q.x >= 0.0 && q.y >= 0.0 && q.x < hit.size.0 && q.y < hit.size.1;
        PointerEvent {
            kind,
            position: Point::new(q.x, q.y),
            window,
            size: hit.size,
            buttons: self.pointer.buttons,
            button,
            scroll,
            precise,
            consumed: false,
            time_ms: zrt::rt::elapsed_ms(),
            mods: self.pointer.mods,
            inside,
        }
    }

    /// Delivers to [handlers] (Main order given): Initial-pass ones first, parent first.
    fn deliver(&self, handlers: &[Hit], kind: PointerKind, window: Point, button: Option<Button>, scroll: (f32, f32), precise: bool) -> bool {
        let mut consumed = false;
        for hit in handlers.iter().rev().filter(|h| h.initial) {
            let mut e = self.event(hit, kind, window, button, scroll, precise);
            e.consumed = consumed;
            (hit.handler)(&mut e);
            consumed |= e.consumed;
        }
        for hit in handlers.iter().filter(|h| !h.initial) {
            let mut e = self.event(hit, kind, window, button, scroll, precise);
            e.consumed = consumed;
            (hit.handler)(&mut e);
            consumed |= e.consumed;
        }
        consumed
    }

    pub fn set_mods(&mut self, mods: KeyMods) {
        self.pointer.mods = mods;
    }

    pub fn pointer_move(&mut self, x: f32, y: f32) {
        let p = Point::new(x, y);
        self.pointer.position = Some(p);
        if !self.pointer.captured.is_empty() {
            let handlers: Vec<Hit> = self.pointer.captured.iter().filter_map(|k| self.find(*k)).collect();
            self.deliver(&handlers, PointerKind::Move, p, None, (0.0, 0.0), false);
            return;
        }
        self.update_hover();
        let path = self.hits_at(p);
        self.deliver(&path, PointerKind::Move, p, None, (0.0, 0.0), false);
    }

    /// The pointer left the window.
    pub fn pointer_leave(&mut self) {
        let Some(p) = self.pointer.position.take() else {
            return;
        };
        if self.pointer.captured.is_empty() {
            let old = std::mem::take(&mut self.pointer.hovered);
            let handlers: Vec<Hit> = old.iter().filter_map(|k| self.find(*k)).collect();
            self.deliver(&handlers, PointerKind::Exit, p, None, (0.0, 0.0), false);
        }
    }

    fn update_hover(&mut self) {
        if !self.pointer.captured.is_empty() {
            return;
        }
        let Some(p) = self.pointer.position else {
            return;
        };
        let path = self.hits_at(p);
        let now: Vec<(u64, usize)> = path.iter().map(|h| (h.node_key, h.mod_index)).collect();
        let old = std::mem::replace(&mut self.pointer.hovered, now.clone());
        let exits: Vec<Hit> = old.iter().filter(|k| !now.contains(k)).filter_map(|k| self.find(*k)).collect();
        let enters: Vec<Hit> = path.iter().filter(|h| !old.contains(&(h.node_key, h.mod_index))).cloned().collect();
        if !exits.is_empty() {
            self.deliver(&exits, PointerKind::Exit, p, None, (0.0, 0.0), false);
        }
        if !enters.is_empty() {
            self.deliver(&enters, PointerKind::Enter, p, None, (0.0, 0.0), false);
        }
    }

    pub fn pointer_button(&mut self, button: Button, down: bool) {
        let Some(p) = self.pointer.position else {
            return;
        };
        if down {
            let first = !self.pointer.buttons.any();
            self.pointer.buttons.set(button, true);
            let path = if first {
                let path = self.hits_at(p);
                self.pointer.captured = path.iter().map(|h| (h.node_key, h.mod_index)).collect();
                path
            } else {
                self.pointer.captured.iter().filter_map(|k| self.find(*k)).collect()
            };
            self.deliver(&path, PointerKind::Press, p, Some(button), (0.0, 0.0), false);
        } else {
            self.pointer.buttons.set(button, false);
            let handlers: Vec<Hit> = self.pointer.captured.iter().filter_map(|k| self.find(*k)).collect();
            self.deliver(&handlers, PointerKind::Release, p, Some(button), (0.0, 0.0), false);
            if !self.pointer.buttons.any() {
                self.pointer.captured.clear();
                self.update_hover();
            }
        }
    }

    /// The window lost the pointer mid-gesture: everything pressed gets a cancel.
    pub fn pointer_cancel(&mut self) {
        let p = self.pointer.position.unwrap_or_default();
        let handlers: Vec<Hit> = self.pointer.captured.iter().filter_map(|k| self.find(*k)).collect();
        self.pointer.buttons = Buttons::default();
        self.pointer.captured.clear();
        self.deliver(&handlers, PointerKind::Cancel, p, None, (0.0, 0.0), false);
    }

    /// Mouse wheel: [dy] > 0 scrolls towards the end. Lines unless [precise] (pixels).
    pub fn wheel(&mut self, dx: f32, dy: f32, precise: bool) {
        let Some(p) = self.pointer.position else {
            return;
        };
        let path = self.hits_at(p);
        self.deliver(&path, PointerKind::Scroll, p, None, (dx, dy), precise);
    }

    pub fn pointer_position(&self) -> Option<Point> {
        self.pointer.position
    }

    // Focus and keys

    pub fn focused(&self) -> Option<u64> {
        self.focused
    }

    pub fn request_focus(&mut self, id: u64) {
        if self.focused == Some(id) {
            return;
        }
        if let Some(old) = self.focused.replace(id) {
            self.focus_changes.push((old, false));
        }
        self.focus_changes.push((id, true));
        self.deliver_focus_changes();
        crate::request_frame();
    }

    pub fn clear_focus(&mut self) {
        if let Some(old) = self.focused.take() {
            self.focus_changes.push((old, false));
            self.deliver_focus_changes();
            crate::request_frame();
        }
    }

    fn deliver_focus_changes(&mut self) {
        crate::set_focused(self.focused);
        let changes = std::mem::take(&mut self.focus_changes);
        for (id, focused) in changes {
            let current = self.recorder.focusables.iter().find(|f| f.id == id).and_then(|t| t.on_focus.clone());
            let kept = self.focused_callback.as_ref().filter(|(k, _)| *k == id).map(|(_, f)| f.clone());
            if let Some(f) = current.or(kept) {
                f(focused);
            }
        }
        self.focused_callback =
            self.focused.and_then(|id| self.recorder.focusables.iter().find(|f| f.id == id).and_then(|t| t.on_focus.clone().map(|f| (id, f))));
    }

    /// Moves focus to the next (or previous) focus target in the window.
    pub fn move_focus(&mut self, forward: bool) -> bool {
        let targets = &self.recorder.focusables;
        if targets.is_empty() {
            return false;
        }
        let current = self.focused.and_then(|id| targets.iter().position(|t| t.id == id));
        let next = match (current, forward) {
            (Some(i), true) => (i + 1) % targets.len(),
            (Some(i), false) => (i + targets.len() - 1) % targets.len(),
            (None, true) => 0,
            (None, false) => targets.len() - 1,
        };
        let id = targets[next].id;
        self.request_focus(id);
        true
    }

    /// Delivers a key along the focus path: preview handlers root first, then key handlers
    /// from the focused node up. Returns whether one handled it.
    pub fn key(&mut self, event: &KeyEvent) -> bool {
        let Some(focused) = self.focused else {
            return false;
        };
        let Some(target) = self.recorder.focusables.iter().find(|f| f.id == focused) else {
            return false;
        };
        let path = target.depth_path.clone();
        let on_path = |key: u64| path.contains(&key);
        let mut previews: Vec<_> = self.recorder.keys.iter().filter(|k| k.preview && on_path(k.node_key)).cloned().collect();
        previews.sort_by_key(|k| k.depth_path.len());
        for k in previews {
            if (k.handler)(event) {
                return true;
            }
        }
        let mut handlers: Vec<_> = self.recorder.keys.iter().filter(|k| !k.preview && on_path(k.node_key)).cloned().collect();
        handlers.sort_by_key(|k| std::cmp::Reverse(k.depth_path.len()));
        for k in handlers {
            if (k.handler)(event) {
                return true;
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use super::Engine;
    use crate::Color;
    use crate::modifier::{Align, Modifier};

    /// A frame built twice (a BoxWithConstraints learns its constraints on the first pass) must
    /// still run the effects first queued in it, exactly once.
    #[test]
    fn effects_run_when_a_frame_is_built_twice() {
        let mut engine = Engine::new(Color::BLACK);
        let ran = Rc::new(Cell::new(0));
        let disposed = Rc::new(Cell::new(0));
        let (r, d) = (ran.clone(), disposed.clone());
        let mut build = move |ui: &mut crate::ui::Ui| {
            let (r, d) = (r.clone(), d.clone());
            ui.box_with_constraints(Modifier::new().fill_max_size(), Align::TOP_START, move |ui, _| {
                let (r, d) = (r.clone(), d.clone());
                ui.disposable_effect(&(), move || {
                    r.set(r.get() + 1);
                    Box::new(move || d.set(d.get() + 1))
                });
            });
        };
        engine.frame(300, 200, 1.0, 0, true, &mut build);
        assert_eq!(ran.get(), 1);
        engine.frame(300, 200, 1.0, 16_000_000, true, &mut build);
        engine.frame(400, 200, 1.0, 32_000_000, true, &mut build);
        assert_eq!(ran.get(), 1);
        assert_eq!(disposed.get(), 0);
    }
}
