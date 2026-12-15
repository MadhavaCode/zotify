//! Tours (UiTour.kt's command language): the real UI drawn offscreen at a fixed size, driven by
//! a command file, with screenshots saved as PNGs. No window, no input to anything else.
//!
//! `zotify-desktop --tour FILE --shots DIR`. Commands, one per line (# starts a comment):
//!   size W H [SCALE]   window size in dp (default 1280 820, scale 1)
//!   start              wait (up to 20 s) until the app has something on screen (signed in:
//!                      until the window would show, as the real one waits for its content)
//!   wait MS            let MS of time pass (frames drawn as needed)
//!   shot NAME          save DIR/NAME.png
//!   find TEXT          print every text (or tag) containing TEXT, with its bounds
//!   click TEXT | rclick TEXT | hover TEXT   at the middle of the first match
//!   clickat X Y        click at a point (dp)
//!   scroll TEXT DY     mouse wheel over TEXT (DY in lines, + = down)
//!   scrollat X Y DY    the same over the point (X, Y) dp
//!   drag TEXT DX DY    press on TEXT, move by (DX, DY) dp in steps, release
//!   dragat X Y DX DY   the same from the point (X, Y) dp
//!   key NAME           esc, enter, space, tab, f5, left, right, up, down, ctrl+f, ctrl+q,
//!                      alt+left, backspace (or UiTour.kt's Escape, Space, Enter, F5, CtrlF, AltLeft)
//!   type TEXT          types TEXT into the focused field
//!   frames MS          counts frames drawn over MS (ZOTIFY_TOUR_FRAME_MS: time between frames),
//!                      their CPU time and the pixels painted again
//!   record NAME        from now on every frame drawn is saved as DIR/NAME-NNN.ppm (frame by
//!                      frame); `record off` stops
//!   close | open       as closing the window (everything it lets go, let go) and opening it
//!   mem LABEL          prints the process's memory (resident, anonymous, file-backed)
//!   trim               gives the allocator's free memory back (malloc_trim)
//!   quit
//! Safety: quits after 2 minutes without a command, and if memory passes 2.5 GB.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use zrt::rt;
use zui::engine::Engine;
use zui::geom::Rect;
use zui::input::{Button, Key, KeyEvent, KeyMods};

use crate::app::App;
use crate::ui;

const IDLE_QUIT: Duration = Duration::from_secs(120);
const RSS_LIMIT_BYTES: u64 = 2_500 * 1024 * 1024;
const FRAME_MS: u64 = 16;

/// Time between frames (ms): 16, or ZOTIFY_TOUR_FRAME_MS (7 for a 144 Hz screen).
fn frame_ms() -> u64 {
    std::env::var("ZOTIFY_TOUR_FRAME_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(16)
}

struct Tour {
    engine: Engine,
    app: Rc<App>,
    size: (f32, f32),
    scale: f32,
    dirty: Rc<Cell<bool>>,
    draw_dirty: Rc<Cell<bool>>,
    started: Instant,
    frames_drawn: u64,
    /// CPU time of the frames drawn (ms): total and the longest, for `frames`.
    frame_ms: (f64, f64),
    /// Pixels painted again (the frames' damage), for `frames`.
    painted_px: u64,
    shots: PathBuf,
    quit: Rc<Cell<bool>>,
    /// As the window: not shown yet, waiting for its content (since when).
    revealing: Option<Instant>,
    /// `record`: the name frames are saved under and how many so far.
    recording: Option<(String, u32)>,
    /// `close`: no window, so no frames.
    closed: bool,
    /// As the window: what a burst of frames left behind goes once it's quiet.
    quiet: crate::quiet::QuietTrim,
}

fn rss_bytes() -> u64 {
    let statm = std::fs::read_to_string("/proc/self/statm").unwrap_or_default();
    let pages: u64 = statm.split_whitespace().nth(1).and_then(|p| p.parse().ok()).unwrap_or(0);
    pages * 4096
}

impl Tour {
    fn px(&self) -> (i32, i32) {
        ((self.size.0 * self.scale).round() as i32, (self.size.1 * self.scale).round() as i32)
    }

    /// Runs the executor and draws frames for [ms] of real time.
    fn pump(&mut self, ms: u64) {
        let end = Instant::now() + Duration::from_millis(ms);
        loop {
            rt::fire_timers();
            rt::run_ready();
            for request in zui::take_focus_requests() {
                match request {
                    Some(id) => self.engine.request_focus(id),
                    None => self.engine.clear_focus(),
                }
            }
            if !self.closed && (self.dirty.get() || self.draw_dirty.get()) {
                let rebuild = self.dirty.replace(false);
                self.draw_dirty.set(false);
                let (w, h) = self.px();
                let frame_ns = self.started.elapsed().as_nanos() as i64;
                let (app, quit) = (self.app.clone(), self.quit.clone());
                let started = Instant::now();
                let damage = self.engine.frame(w, h, self.scale, frame_ns, rebuild, &mut |u| {
                    let q = quit.clone();
                    ui::root::zotify_root(u, &app, Rc::new(move || q.set(true)));
                });
                let painted = damage.iter().map(|r| r.w.max(0) as u64 * r.h.max(0) as u64).sum::<u64>();
                self.painted_px += painted;
                self.quiet.frame_done(painted as i64, w as i64 * h as i64);
                let ms = started.elapsed().as_secs_f64() * 1000.0;
                self.frame_ms = (self.frame_ms.0 + ms, self.frame_ms.1.max(ms));
                self.frames_drawn += 1;
                if self.recording.is_some() {
                    self.save_recorded();
                }
                // As the window does: a running animation asks for the next frame.
                if zui::anim::any_running() {
                    self.dirty.set(true);
                }
                rt::run_ready();
                if let Some(opened) = self.revealing {
                    let whole = !ui::reveal::waiting() && !zui::anim::any_running() && !self.dirty.get() && !self.draw_dirty.get();
                    let waited = opened.elapsed().as_millis();
                    if whole || waited >= 1_000 {
                        self.revealing = None;
                        zui::anim::set_instant(false);
                        self.engine.hold_paint = false;
                        let (w, h) = self.px();
                        self.engine.paint(w, h, self.scale);
                        println!("window would show after {waited} ms{}", if whole { "" } else { " (still loading)" });
                    }
                }
            }
            let due = self.quiet.take_due();
            if (due.quiet || due.settled) && !self.closed {
                if due.quiet {
                    self.app.images.trim();
                }
                if due.settled {
                    self.app.images.settle();
                }
                crate::quiet::trim(&mut self.engine, due.settled);
            }
            if rss_bytes() > RSS_LIMIT_BYTES {
                eprintln!("tour: over the memory limit, quitting");
                crate::system::libc::exit_now(3);
            }
            let now = Instant::now();
            if now >= end {
                break;
            }
            std::thread::sleep(Duration::from_millis(frame_ms()).min(end - now));
        }
    }

    /// `record`: the frame just drawn, as a PPM (quick to write, so frames stay close).
    fn save_recorded(&mut self) {
        let Some((name, n)) = self.recording.as_mut() else { return };
        let Some(frame) = self.engine.renderer.frame() else { return };
        let path = self.shots.join(format!("{name}-{n:03}.ppm"));
        *n += 1;
        let mut out = format!("P6\n{} {}\n255\n", frame.width(), frame.height()).into_bytes();
        out.extend(frame.data().as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]));
        if let Err(e) = std::fs::write(&path, out) {
            eprintln!("record: {e}");
        }
    }

    fn find(&self, text: &str) -> Option<Rect> {
        let t = text.to_lowercase();
        self.engine.texts().iter().chain(self.engine.tags().iter()).find(|(s, _)| s.to_lowercase().contains(&t)).map(|(_, r)| *r)
    }

    fn point(&self, text: &str) -> Option<(f32, f32)> {
        self.find(text).map(|r| (r.x + r.w / 2.0, r.y + r.h / 2.0))
    }

    fn press(&mut self, (x, y): (f32, f32), button: Button) {
        self.engine.pointer_move(x, y);
        self.pump(FRAME_MS);
        self.engine.pointer_button(button, true);
        self.pump(60);
        self.engine.pointer_button(button, false);
        self.pump(FRAME_MS);
    }

    fn key(&mut self, name: &str) {
        // UiTour.kt's names too, so one tour file drives both apps.
        let name = match name {
            "Escape" => "esc",
            "Space" => "space",
            "Enter" => "enter",
            "F5" => "f5",
            "CtrlF" => "ctrl+f",
            "AltLeft" => "alt+left",
            other => other,
        };
        let mut mods = KeyMods::default();
        let mut key_name = name;
        for (prefix, set) in [("ctrl+", 0), ("alt+", 1), ("shift+", 2)] {
            if let Some(rest) = key_name.strip_prefix(prefix) {
                key_name = rest;
                match set {
                    0 => mods.ctrl = true,
                    1 => mods.alt = true,
                    _ => mods.shift = true,
                }
            }
        }
        let key = match key_name {
            "esc" | "escape" => Key::Escape,
            "enter" => Key::Enter,
            "space" => Key::Space,
            "tab" => Key::Tab,
            "f5" => Key::F5,
            "left" => Key::Left,
            "right" => Key::Right,
            "up" => Key::Up,
            "down" => Key::Down,
            "backspace" => Key::Backspace,
            s if s.chars().count() == 1 => Key::Char(s.chars().next().unwrap_or(' ')),
            other => {
                eprintln!("tour: unknown key {other}");
                return;
            }
        };
        let text = match key {
            Key::Space if !mods.ctrl && !mods.alt => Some(" ".to_string()),
            Key::Char(c) if !mods.ctrl && !mods.alt => Some(c.to_string()),
            _ => None,
        };
        self.engine.set_mods(mods);
        for down in [true, false] {
            let event = KeyEvent { key: key.clone(), down, repeat: false, text: if down { text.clone() } else { None }, mods };
            self.deliver(&event);
        }
        self.engine.set_mods(KeyMods::default());
        self.pump(FRAME_MS);
    }

    /// As the window does: the app's shortcuts first, then what's focused, then the app again.
    fn deliver(&mut self, event: &KeyEvent) {
        if event.down && event.mods.ctrl && event.key == Key::Char('q') {
            self.quit.set(true);
            return;
        }
        if ui::main_screen::preview_key(event) || self.engine.key(event) {
            return;
        }
        if event.down && event.key == Key::Tab && !event.mods.ctrl && !event.mods.alt {
            self.engine.move_focus(!event.mods.shift);
            return;
        }
        ui::main_screen::key(event);
    }

    fn run_line(&mut self, line: &str) -> Result<bool, String> {
        let (name, rest) = line.split_once(' ').map(|(a, b)| (a, b.trim())).unwrap_or((line, ""));
        let missing = |what: &str| format!("nothing called \"{what}\"");
        match name {
            "size" => {
                let v: Vec<f32> = rest.split_whitespace().filter_map(|s| s.parse().ok()).collect();
                if v.len() < 2 {
                    return Err("size W H [SCALE]".into());
                }
                self.size = (v[0], v[1]);
                if let Some(s) = v.get(2) {
                    self.scale = *s;
                }
                self.engine.full_repaint = true;
                self.dirty.set(true);
                self.pump(FRAME_MS * 2);
            }
            "start" => {
                let deadline = Instant::now() + Duration::from_secs(20);
                while Instant::now() < deadline && (self.engine.texts().is_empty() || self.revealing.is_some()) {
                    self.pump(100);
                }
                self.pump(500);
            }
            "wait" => self.pump(rest.parse().map_err(|_| "wait MS")?),
            "shot" => {
                self.pump(FRAME_MS);
                let path = self.shots.join(format!("{rest}.png"));
                let frame = self.engine.renderer.frame().ok_or("nothing drawn yet")?;
                // The frame is opaque (the window's black under everything): RGB is all of it.
                let rgb: Vec<u8> = frame.data().as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
                image::save_buffer(&path, &rgb, frame.width(), frame.height(), image::ExtendedColorType::Rgb8).map_err(|e| e.to_string())?;
                println!("shot {}", path.display());
            }
            "find" => {
                let t = rest.to_lowercase();
                for (s, r) in self.engine.texts().iter().chain(self.engine.tags().iter()) {
                    if s.to_lowercase().contains(&t) {
                        println!("found \"{s}\" at {:.0},{:.0} {:.0}x{:.0}", r.x / self.scale, r.y / self.scale, r.w / self.scale, r.h / self.scale);
                    }
                }
            }
            "click" | "rclick" => {
                let p = self.point(rest).ok_or_else(|| missing(rest))?;
                self.press(p, if name == "click" { Button::Primary } else { Button::Secondary });
            }
            "clickat" => {
                let v: Vec<f32> = rest.split_whitespace().filter_map(|s| s.parse().ok()).collect();
                if v.len() < 2 {
                    return Err("clickat X Y".into());
                }
                self.press((v[0] * self.scale, v[1] * self.scale), Button::Primary);
            }
            "hover" => {
                let (x, y) = self.point(rest).ok_or_else(|| missing(rest))?;
                self.engine.pointer_move(x, y);
                self.pump(FRAME_MS);
            }
            "scroll" | "scrollat" => {
                let (target, dy) = rest.rsplit_once(' ').ok_or("scroll TEXT DY")?;
                let dy: f32 = dy.parse().map_err(|_| "scroll TEXT DY")?;
                let (x, y) = if name == "scrollat" {
                    let v: Vec<f32> = target.split_whitespace().filter_map(|s| s.parse().ok()).collect();
                    if v.len() < 2 {
                        return Err("scrollat X Y DY".into());
                    }
                    (v[0] * self.scale, v[1] * self.scale)
                } else {
                    self.point(target).ok_or_else(|| missing(target))?
                };
                self.engine.pointer_move(x, y);
                self.engine.wheel(0.0, dy, false);
                self.pump(FRAME_MS);
            }
            "drag" | "dragat" => {
                let mut parts = rest.rsplitn(3, ' ');
                let dy: f32 = parts.next().and_then(|s| s.parse().ok()).ok_or("drag TEXT DX DY")?;
                let dx: f32 = parts.next().and_then(|s| s.parse().ok()).ok_or("drag TEXT DX DY")?;
                let target = parts.next().ok_or("drag TEXT DX DY")?;
                let (x, y) = if name == "dragat" {
                    let v: Vec<f32> = target.split_whitespace().filter_map(|s| s.parse().ok()).collect();
                    if v.len() < 2 {
                        return Err("dragat X Y DX DY".into());
                    }
                    (v[0] * self.scale, v[1] * self.scale)
                } else {
                    self.point(target).ok_or_else(|| missing(target))?
                };
                self.engine.pointer_move(x, y);
                self.engine.pointer_button(Button::Primary, true);
                self.pump(FRAME_MS);
                let steps = 20;
                for i in 1..=steps {
                    let k = i as f32 / steps as f32;
                    self.engine.pointer_move(x + dx * self.scale * k, y + dy * self.scale * k);
                    self.pump(FRAME_MS);
                }
                self.engine.pointer_button(Button::Primary, false);
                self.pump(FRAME_MS);
            }
            "key" => self.key(rest),
            "type" => {
                for c in rest.chars() {
                    let event = KeyEvent { key: Key::Char(c), down: true, repeat: false, text: Some(c.to_string()), mods: KeyMods::default() };
                    self.deliver(&event);
                    self.deliver(&KeyEvent { down: false, text: None, ..event });
                }
                self.pump(FRAME_MS);
            }
            "frames" => {
                let before = self.frames_drawn;
                self.frame_ms = (0.0, 0.0);
                self.painted_px = 0;
                self.pump(rest.parse().map_err(|_| "frames MS")?);
                let n = self.frames_drawn - before;
                let average = if n > 0 { self.frame_ms.0 / n as f64 } else { 0.0 };
                let painted = self.painted_px as f64 / 1e6;
                println!("frames {n} in {rest} ms (CPU per frame: {average:.1} ms average, {:.1} ms longest; {painted:.1} Mpx painted)", self.frame_ms.1);
            }
            "record" => {
                if let Some((name, n)) = self.recording.take() {
                    println!("recorded {n} frames as {name}");
                }
                if rest != "off" {
                    self.recording = Some((rest.to_string(), 0));
                }
            }
            "close" => {
                // What the window's host and the shell do when the window closes.
                self.closed = true;
                self.app.sync.set_watched(false);
                self.app.queue.save();
                self.app.images.release();
                self.app.audio_rest.window_shown(false);
                self.engine.reset();
                self.engine.release();
                self.quiet.cancel();
                crate::system::libc::trim_memory();
            }
            "open" => {
                self.closed = false;
                self.app.sync.set_watched(true);
                self.app.audio_rest.window_shown(true);
                self.dirty.set(true);
                self.pump(50);
            }
            "mem" => {
                let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
                let field = |name: &str| status.lines().find(|l| l.starts_with(name)).and_then(|l| l.split_whitespace().nth(1)).unwrap_or("?").to_string();
                println!("mem {rest}: rss {} kB, anon {} kB, file {} kB", field("VmRSS:"), field("RssAnon:"), field("RssFile:"));
                let (frames, scratch, shadows, layers) = self.engine.memory();
                let (fills, n) = zui::paint::fill_images_memory();
                println!(
                    "  images: window+layers {} kB, scratch {} kB, shadows {} kB, {layers} layers; fill images {} kB x{n}; covers {} kB",
                    frames / 1024,
                    scratch / 1024,
                    shadows / 1024,
                    fills / 1024,
                    self.app.images.memory_bytes() / 1024
                );
            }
            "trim" => crate::system::libc::trim_memory(),
            "quit" => return Ok(false),
            other => return Err(format!("unknown command {other}")),
        }
        Ok(!self.quit.get())
    }
}

pub fn run(file: &Path, shots: &Path) -> i32 {
    let started = Instant::now();
    let thread = std::thread::current();
    rt::init(move || thread.unpark());
    zui::text::init(crate::assets::GEIST);
    let dirty = Rc::new(Cell::new(true));
    let d = dirty.clone();
    zui::set_frame_hook(move || d.set(true));
    let d = dirty.clone();
    rt::set_redraw_hook(move || d.set(true));
    let draw_dirty = Rc::new(Cell::new(false));
    let d = draw_dirty.clone();
    zui::set_draw_hook(move || d.set(true));
    zui::set_window_focused(true);
    let script = match std::fs::read_to_string(file) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("tour: can't read {}: {e}", file.display());
            return 2;
        }
    };
    let _ = std::fs::create_dir_all(shots);
    let app = App::new();
    crate::connect_playback(&app, None, None);
    // As the window being open (Zotify lets the audio player go later then).
    app.audio_rest.window_shown(true);
    let revealing = app.signed_in().then(Instant::now);
    let hold = revealing.is_some();
    if hold {
        zui::anim::set_instant(true);
    }
    let mut tour = Tour {
        engine: Engine::new(ui::theme::colors::BLACK),
        app,
        size: (1280.0, 820.0),
        scale: 1.0,
        dirty,
        draw_dirty,
        started,
        frames_drawn: 0,
        painted_px: 0,
        recording: None,
        closed: false,
        quiet: Default::default(),
        frame_ms: (0.0, 0.0),
        shots: shots.to_path_buf(),
        quit: Rc::new(Cell::new(false)),
        revealing,
    };
    tour.engine.hold_paint = hold;
    let mut last_command = Instant::now();
    for (n, line) in script.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if last_command.elapsed() > IDLE_QUIT {
            eprintln!("tour: idle too long, quitting");
            break;
        }
        last_command = Instant::now();
        match tour.run_line(line) {
            Ok(true) => {}
            Ok(false) => break,
            // As UiTour.kt does: say what failed and carry on with the rest.
            Err(e) => eprintln!("tour: FAILED line {}: {line}: {e}", n + 1),
        }
    }
    // Leave things as they were found: nothing playing, the queue saved.
    let app = tour.app.clone();
    rt::block_on(rt::with_timeout_ms(4_000, async move {
        app.queue.pause();
        app.queue.save_now().await;
        app.engine.release();
    }));
    0
}
