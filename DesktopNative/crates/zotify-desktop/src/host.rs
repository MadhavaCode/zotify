//! The window: opens and closes it (the process outlives it while music plays), turns winit's
//! events into zui input, draws frames only when something changed, and presents only the
//! damaged pixels. Between events the main thread sleeps: no timer runs unless an animation or
//! a scheduled task needs one.
//!
//! A newly opened window isn't shown until its content is whole: frames are built offscreen
//! (animations landing at once) until nothing the first screen needs is on its way, or
//! [REVEAL_MAX_MS] has passed, and that frame is the first one presented.

use std::collections::VecDeque;
use std::num::NonZeroU32;
use std::rc::Rc;
use std::time::Instant;

use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition};
use winit::event::{ElementState, Ime, MouseButton, MouseScrollDelta, StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoopProxy};
use winit::keyboard::{Key as WKey, ModifiersState, NamedKey};
use winit::window::{CursorIcon, Window, WindowId};

use zrt::rt;
use zui::engine::Engine;
use zui::geom::IRect;
use zui::input::{Button, Cursor, Key, KeyEvent, KeyMods};
use zui::ui::Ui;

use crate::names;

/// Wakes the window's thread from anywhere.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostEvent {
    /// The executor has work.
    Wake,
    /// Show the window (open it, or bring it forward).
    Raise,
    /// Save and quit.
    Quit,
}

/// A handle to the window's thread, usable from any thread.
#[derive(Clone)]
pub struct HostHandle {
    proxy: EventLoopProxy<HostEvent>,
}

impl HostHandle {
    pub fn new(proxy: EventLoopProxy<HostEvent>) -> HostHandle {
        HostHandle { proxy }
    }
    pub fn send(&self, event: HostEvent) {
        // The loop is gone only while quitting: nothing left to wake.
        let _ = self.proxy.send_event(event);
    }
}

/// The longest a newly opened window waits for its content before showing anyway.
const REVEAL_MAX_MS: i64 = 1_000;

/// What the app does with the window.
pub trait Shell {
    /// Whether a newly opened window waits until its content is ready before it shows.
    fn hold_first_frame(&mut self) -> bool;
    /// Whether anything the window's first frame needs is still on its way.
    fn still_loading(&mut self) -> bool;
    /// Builds the window's content.
    fn build(&mut self, ui: &mut Ui);
    /// Keys before anything focused sees them (the window's onPreviewKeyEvent).
    fn preview_key(&mut self, event: &KeyEvent) -> bool;
    /// Keys nothing focused took (the window's onKeyEvent).
    fn key(&mut self, event: &KeyEvent) -> bool;
    /// The window was opened (true) or closed (false).
    fn window_shown(&mut self, shown: bool);
    /// The window gained or lost keyboard focus.
    fn window_focused(&mut self, focused: bool);
    /// Asked to close: true keeps Zotify running without a window.
    fn keep_running_without_window(&mut self) -> bool;
    /// Saves everything and stops; the process ends right after.
    fn shut_down(&mut self);
    /// The pointer pressed the mouse's back button (Back.kt).
    fn back_button(&mut self);
    /// The window went quiet after a burst of frames: let go of what it no longer shows.
    fn quiet(&mut self);
    /// The window has been quiet a while: let go of what only pages left behind used.
    fn settled(&mut self);
}

struct Open {
    window: Rc<Window>,
    surface: softbuffer::Surface<Rc<Window>, Rc<Window>>,
    /// Damage of the last frames presented, newest first (for buffers older than one frame).
    history: VecDeque<Vec<IRect>>,
    buffer_size: (u32, u32),
    cursor: Cursor,
    focused: bool,
    ime_allowed: bool,
}

pub struct Host<S: Shell> {
    shell: S,
    engine: Engine,
    open: Option<Open>,
    context: Option<softbuffer::Context<Rc<Window>>>,
    /// Whether a window should be open.
    wanted: bool,
    /// A frame is needed (state changed, input, animation).
    dirty: Rc<std::cell::Cell<bool>>,
    /// Only draw-time values changed: paint without building.
    draw_dirty: Rc<std::cell::Cell<bool>>,
    redraw_requested: bool,
    mods: ModifiersState,
    quitting: bool,
    /// Startup measurement.
    started: Instant,
    first_frame_logged: bool,
    measure_startup: bool,
    measure_presented: bool,
    frame_stats: bool,
    /// Prints every event that wakes the window's thread (ZOTIFY_TRACE_EVENTS=1).
    trace_events: bool,
    /// Last pointer position (physical px), for button events.
    pointer: Option<PhysicalPosition<f64>>,
    /// While a newly opened window waits for its content: when it was opened.
    revealing: Option<Instant>,
    /// Gives back what a burst of frames left behind once the window goes quiet.
    quiet: crate::quiet::QuietTrim,
}

impl<S: Shell> Host<S> {
    pub fn new(shell: S, started: Instant, measure_startup: bool) -> Host<S> {
        let dirty = Rc::new(std::cell::Cell::new(true));
        let d = dirty.clone();
        zui::set_frame_hook(move || d.set(true));
        let d = dirty.clone();
        rt::set_redraw_hook(move || d.set(true));
        let draw_dirty = Rc::new(std::cell::Cell::new(false));
        let d = draw_dirty.clone();
        zui::set_draw_hook(move || d.set(true));
        Host {
            draw_dirty,
            shell,
            engine: Engine::new(crate::ui::theme::colors::BLACK),
            open: None,
            context: None,
            // ZOTIFY_TEST_START_CLOSED=1 starts as if the window had been closed (measuring).
            wanted: std::env::var_os("ZOTIFY_TEST_START_CLOSED").is_none(),
            dirty,
            redraw_requested: false,
            mods: ModifiersState::empty(),
            quitting: false,
            started,
            first_frame_logged: false,
            measure_startup,
            measure_presented: false,
            frame_stats: std::env::var_os("ZOTIFY_FRAME_STATS").is_some(),
            trace_events: std::env::var_os("ZOTIFY_TRACE_EVENTS").is_some(),
            pointer: None,
            revealing: None,
            quiet: Default::default(),
        }
    }

    fn open_window(&mut self, event_loop: &ActiveEventLoop) {
        if self.open.is_some() {
            return;
        }
        let mut attributes = Window::default_attributes()
            .with_title("Zotify")
            .with_inner_size(LogicalSize::new(1280.0, 820.0))
            .with_min_inner_size(LogicalSize::new(720.0, 520.0))
            .with_visible(true);
        // WindowPosition(Alignment.Center), where the platform lets apps place windows (X11; a
        // Wayland compositor places them itself and reports no primary monitor).
        if let Some(monitor) = event_loop.primary_monitor() {
            let (area, at, scale) = (monitor.size(), monitor.position(), monitor.scale_factor());
            let (w, h) = ((1280.0 * scale) as i32, (820.0 * scale) as i32);
            let x = at.x + (area.width as i32 - w).max(0) / 2;
            let y = at.y + (area.height as i32 - h).max(0) / 2;
            attributes = attributes.with_position(winit::dpi::PhysicalPosition::new(x, y));
        }
        {
            use winit::platform::startup_notify::{EventLoopExtStartupNotify, WindowAttributesExtStartupNotify};
            if let Some(token) = event_loop.read_token_from_env() {
                attributes = attributes.with_activation_token(token);
            }
            // SAFETY: called on the main thread before any other thread reads the environment.
            unsafe { std::env::remove_var("XDG_ACTIVATION_TOKEN") };
        }
        {
            use winit::platform::wayland::WindowAttributesExtWayland;
            attributes = WindowAttributesExtWayland::with_name(attributes, names::APP_ID, names::APP_ID);
        }
        {
            use winit::platform::x11::WindowAttributesExtX11;
            attributes = WindowAttributesExtX11::with_name(attributes, names::APP_ID, names::APP_ID);
            if let Some(icon) = crate::assets::window_icon() {
                attributes = attributes.with_window_icon(Some(icon));
            }
        }
        let window = match event_loop.create_window(attributes) {
            Ok(w) => Rc::new(w),
            Err(e) => {
                eprintln!("Zotify: couldn't open the window: {e}");
                if !self.shell.keep_running_without_window() {
                    self.quit(event_loop);
                }
                self.wanted = false;
                return;
            }
        };
        if self.context.is_none() {
            match softbuffer::Context::new(window.clone()) {
                Ok(c) => self.context = Some(c),
                Err(e) => {
                    eprintln!("Zotify: no drawing surface: {e}");
                    self.quit(event_loop);
                    return;
                }
            }
        }
        let Some(context) = &self.context else { return };
        let surface = match softbuffer::Surface::new(context, window.clone()) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("Zotify: no drawing surface: {e}");
                self.quit(event_loop);
                return;
            }
        };
        self.open = Some(Open {
            window: window.clone(),
            surface,
            history: VecDeque::new(),
            buffer_size: (0, 0),
            cursor: Cursor::Default,
            focused: false,
            ime_allowed: false,
        });
        self.engine.full_repaint = true;
        self.dirty.set(true);
        if self.shell.hold_first_frame() {
            self.revealing = Some(Instant::now());
            zui::anim::set_instant(true);
            self.engine.hold_paint = true;
            // Shows by then whatever is still missing.
            rt::spawn(async {
                rt::sleep_ms(REVEAL_MAX_MS).await;
                zui::request_frame();
            });
        }
        self.shell.window_shown(true);
        window.request_redraw();
        self.redraw_requested = true;
    }

    fn close_window(&mut self, event_loop: &ActiveEventLoop) {
        if self.open.is_none() {
            return;
        }
        if !self.shell.keep_running_without_window() {
            self.quit(event_loop);
            return;
        }
        self.drop_window();
    }

    fn drop_window(&mut self) {
        let Some(open) = self.open.take() else { return };
        self.shell.window_shown(false);
        drop(open);
        // Remembered UI state goes with the window (as each Compose window was its own
        // application); the next window starts fresh in a fraction of a second.
        self.engine.reset();
        self.engine.release();
        self.quiet.cancel();
        self.context = None;
        self.revealing = None;
        zui::anim::set_instant(false);
        self.engine.hold_paint = false;
        crate::system::libc::trim_memory();
        self.wanted = false;
        self.redraw_requested = false;
    }

    fn raise(&mut self, event_loop: &ActiveEventLoop) {
        self.wanted = true;
        match &self.open {
            None => self.open_window(event_loop),
            Some(open) => {
                open.window.set_minimized(false);
                open.window.focus_window();
                crate::system::hyprland::focus();
            }
        }
    }

    fn quit(&mut self, event_loop: &ActiveEventLoop) {
        if self.quitting {
            return;
        }
        self.quitting = true;
        if self.open.is_some() {
            self.drop_window();
        }
        self.shell.shut_down();
        event_loop.exit();
    }

    fn draw(&mut self, event_loop: &ActiveEventLoop) {
        self.redraw_requested = false;
        let Some(open) = &mut self.open else { return };
        let size = open.window.inner_size();
        let (w, h) = (size.width.max(1), size.height.max(1));
        let scale = open.window.scale_factor() as f32;
        let frame_start = Instant::now();
        // Animation time: monotonic, never going back.
        let frame_ns = (frame_start.duration_since(self.started).as_nanos() as i64).max(zui::anim::frame_time_ns());
        // Run what's ready first (results that arrived, effects), so the frame shows them.
        rt::run_ready();
        let rebuild = self.dirty.replace(false);
        self.draw_dirty.set(false);
        let shell = &mut self.shell;
        let mut damage = self.engine.frame(w as i32, h as i32, scale, frame_ns, rebuild, &mut |ui| shell.build(ui));
        // Work the frame started (effects) may already want another.
        rt::run_ready();
        if let Some(opened) = self.revealing {
            // Whole: nothing on its way, nothing moving, nothing changed since this frame.
            let whole = !self.shell.still_loading() && !zui::anim::any_running() && !self.dirty.get() && !self.draw_dirty.get();
            let waited = opened.elapsed().as_millis() as i64;
            if !whole && waited < REVEAL_MAX_MS {
                if zui::anim::any_running() {
                    self.dirty.set(true);
                }
                return;
            }
            self.revealing = None;
            zui::anim::set_instant(false);
            // Built offscreen until now: paint it whole, once.
            self.engine.hold_paint = false;
            damage = self.engine.paint(w as i32, h as i32, scale);
            if self.trace_events || self.frame_stats {
                eprintln!("window shown after {waited} ms{}", if whole { "" } else { " (still loading)" });
            }
        }
        let painted: i64 = damage.iter().map(|r| r.area()).sum();
        self.quiet.frame_done(painted, w as i64 * h as i64);
        let Some(open) = &mut self.open else { return };
        let cursor = self.engine.cursor();
        if cursor != open.cursor {
            open.cursor = cursor;
            open.window.set_cursor(cursor_icon(cursor));
        }
        let want_ime = zui::text_input_active();
        if want_ime != open.ime_allowed {
            open.ime_allowed = want_ime;
            open.window.set_ime_allowed(want_ime);
        }
        let resized = open.buffer_size != (w, h);
        if damage.is_empty() && !resized {
            self.after_frame(frame_start, 0, event_loop);
            return;
        }
        if resized {
            let (Some(nw), Some(nh)) = (NonZeroU32::new(w), NonZeroU32::new(h)) else {
                return;
            };
            if let Err(e) = open.surface.resize(nw, nh) {
                eprintln!("Zotify: couldn't resize the drawing surface: {e}");
                return;
            }
            open.buffer_size = (w, h);
            open.history.clear();
        }
        let Some(frame) = self.engine.renderer.frame() else {
            return;
        };
        let mut buffer = match open.surface.buffer_mut() {
            Ok(b) => b,
            Err(e) => {
                eprintln!("Zotify: couldn't draw: {e}");
                return;
            }
        };
        let age = buffer.age() as usize;
        let full = IRect::new(0, 0, w as i32, h as i32);
        // What this buffer is missing: this frame's damage plus the frames since it was shown.
        let mut copy: Vec<IRect> = if resized || age == 0 || age > open.history.len() + 1 {
            vec![full]
        } else {
            let mut rects = damage.clone();
            for older in open.history.iter().take(age - 1) {
                rects.extend(older.iter().copied());
            }
            rects
        };
        if copy.is_empty() {
            copy.push(full);
        }
        let mut area = 0i64;
        for r in &copy {
            let r = r.intersect(&full);
            if r.is_empty() {
                continue;
            }
            area += r.area();
            copy_rect(frame, &mut buffer, w as usize, r);
        }
        let present: Vec<softbuffer::Rect> = if resized || age == 0 {
            vec![to_rect(full)]
        } else {
            damage
                .iter()
                .filter_map(|r| {
                    let r = r.intersect(&full);
                    if r.is_empty() { None } else { Some(to_rect(r)) }
                })
                .collect()
        };
        open.window.pre_present_notify();
        if let Err(e) = buffer.present_with_damage(&present) {
            eprintln!("Zotify: couldn't show the frame: {e}");
        }
        open.history.push_front(damage);
        open.history.truncate(3);
        self.after_frame(frame_start, area, event_loop);
    }

    fn after_frame(&mut self, frame_start: Instant, area: i64, event_loop: &ActiveEventLoop) {
        if !self.first_frame_logged {
            self.first_frame_logged = true;
            let since_main = self.started.elapsed().as_secs_f64() * 1000.0;
            let since_exec = exec_ms();
            match since_exec {
                Some(ms) => {
                    eprintln!("Zotify: first frame after {ms:.1} ms (main + {since_main:.1} ms)")
                }
                None => eprintln!("Zotify: first frame {since_main:.1} ms after main"),
            }
            if self.measure_startup {
                // Wait for the compositor's frame callback: the frame is on screen.
                self.measure_presented = true;
                if let Some(open) = &self.open {
                    open.window.request_redraw();
                }
                return;
            }
        }
        if self.frame_stats {
            eprintln!("frame {:.2} ms, {} px damaged", frame_start.elapsed().as_secs_f64() * 1000.0, area);
        }
        if zui::anim::any_running() {
            self.dirty.set(true);
        }
        let _ = event_loop;
    }

    fn mods(&self) -> KeyMods {
        KeyMods { shift: self.mods.shift_key(), ctrl: self.mods.control_key(), alt: self.mods.alt_key(), logo: self.mods.super_key() }
    }

    fn deliver_key(&mut self, event: KeyEvent) {
        if self.shell.preview_key(&event) {
            return;
        }
        if self.engine.key(&event) {
            return;
        }
        if event.down && event.key == Key::Tab && !event.mods.ctrl && !event.mods.alt {
            self.engine.move_focus(!event.mods.shift);
            return;
        }
        self.shell.key(&event);
    }

    fn apply_requests(&mut self) {
        for request in zui::take_focus_requests() {
            match request {
                Some(id) => self.engine.request_focus(id),
                None => self.engine.clear_focus(),
            }
        }
    }
}

impl<S: Shell> ApplicationHandler<HostEvent> for Host<S> {
    fn new_events(&mut self, _event_loop: &ActiveEventLoop, cause: StartCause) {
        if self.trace_events {
            eprintln!("{:>8.1} wake: {cause:?}", self.started.elapsed().as_secs_f64() * 1000.0);
        }
        if let StartCause::ResumeTimeReached { .. } = cause {
            rt::fire_timers();
        }
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.wanted && self.open.is_none() && !self.quitting {
            self.open_window(event_loop);
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: HostEvent) {
        match event {
            HostEvent::Wake => {}
            HostEvent::Raise => self.raise(event_loop),
            HostEvent::Quit => self.quit(event_loop),
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        if self.trace_events {
            eprintln!("{:>8.1}   event: {event:?}", self.started.elapsed().as_secs_f64() * 1000.0);
        }
        if self.open.is_none() {
            return;
        }
        match event {
            WindowEvent::CloseRequested => self.close_window(event_loop),
            WindowEvent::RedrawRequested => {
                if self.measure_presented {
                    let since_main = self.started.elapsed().as_secs_f64() * 1000.0;
                    match exec_ms() {
                        Some(ms) => eprintln!("Zotify: first frame on screen after {ms:.1} ms (main + {since_main:.1} ms)"),
                        None => {
                            eprintln!("Zotify: first frame on screen {since_main:.1} ms after main")
                        }
                    }
                    crate::system::libc::exit_now(0);
                }
                self.draw(event_loop);
            }
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                self.engine.full_repaint = true;
                self.dirty.set(true);
            }
            WindowEvent::Focused(focused) => {
                if let Some(open) = &mut self.open {
                    open.focused = focused;
                }
                zui::set_window_focused(focused);
                self.shell.window_focused(focused);
            }
            WindowEvent::ModifiersChanged(m) => {
                self.mods = m.state();
                let mods = self.mods();
                self.engine.set_mods(mods);
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.pointer = Some(position);
                self.engine.pointer_move(position.x as f32, position.y as f32);
            }
            WindowEvent::CursorLeft { .. } => {
                self.pointer = None;
                self.engine.pointer_leave();
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let down = state == ElementState::Pressed;
                let button = match button {
                    MouseButton::Left => Button::Primary,
                    MouseButton::Right => Button::Secondary,
                    MouseButton::Middle => Button::Middle,
                    MouseButton::Back => Button::Back,
                    MouseButton::Forward => Button::Forward,
                    MouseButton::Other(_) => return,
                };
                if down && button == Button::Back {
                    self.shell.back_button();
                }
                self.engine.pointer_button(button, down);
            }
            WindowEvent::MouseWheel { delta, .. } => match delta {
                MouseScrollDelta::LineDelta(x, y) => self.engine.wheel(-x, -y, false),
                MouseScrollDelta::PixelDelta(p) => self.engine.wheel(-(p.x as f32), -(p.y as f32), true),
            },
            WindowEvent::KeyboardInput { event, is_synthetic, .. } => {
                if is_synthetic {
                    return;
                }
                let key = map_key(&event.logical_key);
                let text = event.text.as_ref().map(|t| t.to_string()).filter(|t| !t.chars().any(|c| c.is_control()));
                let e = KeyEvent { key, down: event.state == ElementState::Pressed, repeat: event.repeat, text, mods: self.mods() };
                self.deliver_key(e);
            }
            WindowEvent::Ime(ime) => match ime {
                Ime::Commit(text) => {
                    let e = KeyEvent { key: Key::Other, down: true, repeat: false, text: Some(text), mods: KeyMods::default() };
                    self.engine.key(&e);
                }
                Ime::Preedit(text, _) => zui::set_preedit(text),
                Ime::Enabled | Ime::Disabled => {}
            },
            _ => {}
        }
        self.apply_requests();
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        rt::run_ready();
        let due = self.quiet.take_due();
        if (due.quiet || due.settled) && self.open.is_some() {
            if due.quiet {
                self.shell.quiet();
            }
            if due.settled {
                self.shell.settled();
            }
            crate::quiet::trim(&mut self.engine, due.settled);
        }
        self.apply_requests();
        if self.quitting {
            return;
        }
        if (self.dirty.get() || self.draw_dirty.get())
            && !self.redraw_requested
            && let Some(open) = &self.open
        {
            open.window.request_redraw();
            self.redraw_requested = true;
        }
        if self.open.is_none() {
            // No window: animations have nothing to show.
            self.dirty.set(false);
            self.draw_dirty.set(false);
        }
        match rt::next_deadline() {
            Some(deadline) => event_loop.set_control_flow(ControlFlow::WaitUntil(deadline)),
            None => event_loop.set_control_flow(ControlFlow::Wait),
        }
    }
}

/// Milliseconds since the launcher started us (ZOTIFY_T0 = `date +%s%N`), if it said.
fn exec_ms() -> Option<f64> {
    let t0: i128 = std::env::var("ZOTIFY_T0").ok()?.trim().parse().ok()?;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos() as i128;
    Some((now - t0) as f64 / 1e6)
}

fn to_rect(r: IRect) -> softbuffer::Rect {
    softbuffer::Rect {
        x: r.x.max(0) as u32,
        y: r.y.max(0) as u32,
        width: NonZeroU32::new(r.w.max(1) as u32).unwrap_or(NonZeroU32::MIN),
        height: NonZeroU32::new(r.h.max(1) as u32).unwrap_or(NonZeroU32::MIN),
    }
}

/// Copies [r] of the RGBA frame into the window's 0RGB buffer.
fn copy_rect(frame: &tiny_skia::Pixmap, buffer: &mut [u32], stride: usize, r: IRect) {
    let data = frame.data();
    let fw = frame.width() as usize;
    for y in r.y..r.y + r.h {
        let y = y as usize;
        let src = &data[(y * fw + r.x as usize) * 4..(y * fw + (r.x + r.w) as usize) * 4];
        let dst = &mut buffer[y * stride + r.x as usize..y * stride + (r.x + r.w) as usize];
        for (d, s) in dst.iter_mut().zip(src.as_chunks::<4>().0) {
            *d = (s[0] as u32) << 16 | (s[1] as u32) << 8 | s[2] as u32;
        }
    }
}

fn cursor_icon(cursor: Cursor) -> CursorIcon {
    match cursor {
        Cursor::Default => CursorIcon::Default,
        Cursor::Hand => CursorIcon::Pointer,
        Cursor::Text => CursorIcon::Text,
        Cursor::Grab => CursorIcon::Grab,
        Cursor::Grabbing => CursorIcon::Grabbing,
    }
}

fn map_key(key: &WKey) -> Key {
    match key {
        WKey::Named(named) => match named {
            NamedKey::Escape => Key::Escape,
            NamedKey::Enter => Key::Enter,
            NamedKey::Tab => Key::Tab,
            NamedKey::Backspace => Key::Backspace,
            NamedKey::Delete => Key::Delete,
            NamedKey::ArrowLeft => Key::Left,
            NamedKey::ArrowRight => Key::Right,
            NamedKey::ArrowUp => Key::Up,
            NamedKey::ArrowDown => Key::Down,
            NamedKey::Home => Key::Home,
            NamedKey::End => Key::End,
            NamedKey::PageUp => Key::PageUp,
            NamedKey::PageDown => Key::PageDown,
            NamedKey::Space => Key::Space,
            NamedKey::F5 => Key::F5,
            NamedKey::BrowserBack => Key::BrowserBack,
            _ => Key::Other,
        },
        WKey::Character(s) => {
            let mut chars = s.chars();
            match (chars.next(), chars.next()) {
                (Some(' '), None) => Key::Space,
                (Some(c), None) => Key::Char(c.to_lowercase().next().unwrap_or(c)),
                _ => Key::Other,
            }
        }
        _ => Key::Other,
    }
}
