//! Zotify for the Linux desktop (Main.kt): one instance, a window that can close while music
//! plays on, the desktop's media controls, and a quit that always saves first.

// Callbacks are spelled out where they're stored (Rc<dyn Fn(..)>): clearer here than aliases.
#![allow(clippy::type_complexity)]

mod app;
mod assets;
mod audio_rest;
mod host;
mod names;
mod quiet;
mod system;
mod tour;
mod ui;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use winit::event_loop::EventLoop;

use app::App;
use host::{Host, HostEvent, HostHandle, Shell};
use system::mpris::{self, Claim, Command, Mpris};
use zotify_core::data::session_store::SessionState;
use zrt::rt::{self, Job};
use zui::input::{Key, KeyEvent};
use zui::ui::Ui;

/// Quitting never takes longer than this, whatever the server or mpv do.
const SHUT_DOWN_MS: i64 = 6_000;

struct ZotifyShell {
    app: Rc<App>,
    handle: HostHandle,
    mpris: Option<Rc<Mpris>>,
}

impl Shell for ZotifyShell {
    /// Signed in, the window opens with Home whole; the login has its own entrance.
    fn hold_first_frame(&mut self) -> bool {
        self.app.signed_in()
    }

    fn still_loading(&mut self) -> bool {
        ui::reveal::waiting()
    }

    fn build(&mut self, ui: &mut Ui) {
        let handle = self.handle.clone();
        ui::root::zotify_root(ui, &self.app, Rc::new(move || handle.send(HostEvent::Quit)));
    }

    fn preview_key(&mut self, event: &KeyEvent) -> bool {
        if event.down && event.mods.ctrl && event.key == Key::Char('q') {
            self.handle.send(HostEvent::Quit);
            return true;
        }
        ui::main_screen::preview_key(event)
    }

    fn key(&mut self, event: &KeyEvent) -> bool {
        ui::main_screen::key(event)
    }

    fn window_shown(&mut self, shown: bool) {
        // While the window is open, Zotify follows what your other devices play, live.
        self.app.sync.set_watched(shown);
        self.app.audio_rest.window_shown(shown);
        if !shown {
            // Closing the window saves where you are and shares it with your other devices.
            self.app.queue.save();
            // Decoded covers go with the window (the disk cache stays).
            self.app.images.release();
        }
    }

    fn quiet(&mut self) {
        self.app.images.trim();
    }

    fn settled(&mut self) {
        self.app.images.settle();
    }

    fn window_focused(&mut self, focused: bool) {
        // Coming back to Zotify: catch up with your other devices (e.g. music paused on the phone).
        if focused && self.app.signed_in() {
            self.app.queue.pull_from_other_devices();
            // Hearts that couldn't load (e.g. started offline) come back now.
            self.app.favorites.refresh_if_needed();
        }
    }

    /// Closing the window keeps Zotify running while you're signed in, so music plays on and
    /// opening it again takes a fraction of a second. Signed out, there's nothing to keep.
    fn keep_running_without_window(&mut self) -> bool {
        self.app.signed_in()
    }

    /// Saves the queue, tells your other devices where you stopped, and stops the audio.
    fn shut_down(&mut self) {
        let app = self.app.clone();
        let steps = async move {
            app.queue.pause();
            app.volume.save_now();
            app.queue.save_now().await;
            app.sync.finish(2_000).await;
            app.engine.release();
        };
        if rt::block_on(rt::with_timeout_ms(SHUT_DOWN_MS, steps)).is_none() {
            eprintln!("Zotify: quitting took too long; stopping anyway");
        }
        if let Some(m) = &self.mpris {
            m.close();
        }
    }

    fn back_button(&mut self) {
        ui::main_screen::back_button();
    }
}

/// The queue starts once you're signed in; the media controls follow the player.
fn connect_playback(app: &Rc<App>, mpris: Option<&Rc<Mpris>>, handle: Option<&HostHandle>) {
    let signed_in = Rc::new(std::cell::Cell::new(false));
    let start = {
        let (app, signed_in) = (app.clone(), signed_in.clone());
        move |state: &SessionState| {
            let now = matches!(state, SessionState::LoggedIn(_));
            if now && !signed_in.get() {
                app.queue.start();
            }
            signed_in.set(now);
        }
    };
    start(&app.session.state.get());
    app.session.state.subscribe(start);

    let (Some(mpris), Some(handle)) = (mpris, handle) else {
        return;
    };
    let (a, h) = (app.clone(), handle.clone());
    mpris.set_controls(move |command| {
        let queue = &a.queue;
        match command {
            Command::Raise => h.send(HostEvent::Raise),
            Command::Quit => h.send(HostEvent::Quit),
            Command::Play => {
                if a.signed_in() {
                    queue.play();
                }
            }
            Command::Pause => queue.pause(),
            Command::PlayPause => {
                if a.signed_in() {
                    queue.toggle_play_pause();
                }
            }
            Command::Next => queue.skip_to_next(),
            Command::Previous => queue.skip_to_previous(false),
            Command::SeekTo(ms) => queue.seek_to(ms),
            Command::SetShuffle(enabled) => queue.set_shuffle(enabled, 0),
            Command::SetVolume(heard) => a.volume.set(heard as f32, a.volume.get().level),
        }
    });
    // Zotify's own volume, for the desktop's media widgets.
    let m = mpris.clone();
    // In whole percent, so a drag sends a few dozen changes, not one per pixel.
    let tell = move |v: &zotify_core::playback::volume::VolumeLevel| m.set_volume((v.heard() as f64 * 100.0).round() / 100.0);
    tell(&app.volume.get());
    app.volume.state.subscribe(tell);
    // Every change of the player, and the cover of each new song (saved as a file).
    let cover_job: Rc<RefCell<Option<(Option<String>, Job)>>> = Rc::new(RefCell::new(None));
    let follow = {
        let (mpris, app) = (mpris.clone(), app.clone());
        move |state: &zotify_core::playback::state::PlayerState| {
            mpris.update(state);
            let song = state.now_playing.as_ref().map(|n| n.song_id.clone());
            let mut job = cover_job.borrow_mut();
            if job.as_ref().is_some_and(|(id, _)| *id == song) {
                return;
            }
            if let Some((_, old)) = job.take() {
                old.cancel();
            }
            let (mpris, files) = (mpris.clone(), app.cover_files.clone());
            let cover = state.now_playing.as_ref().and_then(|n| n.cover_art_id.clone());
            let id = song.clone();
            let task = rt::spawn(async move {
                let Some(id) = id else { return };
                let path = match cover {
                    Some(c) => files.file(&c).await.map(|p| p.to_string_lossy().into_owned()),
                    None => None,
                };
                mpris.set_cover(&id, path);
            });
            *job = Some((song, task));
        }
    };
    follow(&app.queue.state.get());
    app.queue.state.subscribe(follow);
}

/// SIGTERM and SIGINT quit the same way as Ctrl+Q (saving first). They're blocked here, before
/// any thread starts, so every thread inherits that; one thread waits for them.
fn block_quit_signals() -> libc::sigset_t {
    // SAFETY: plain libc calls on a set we own; done before any other thread exists.
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGTERM);
        libc::sigaddset(&mut set, libc::SIGINT);
        libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
        set
    }
}

fn wait_for_quit_signals(set: libc::sigset_t, handle: HostHandle) {
    let spawned = std::thread::Builder::new().name("signals".into()).spawn(move || {
        loop {
            let mut signal = 0;
            // SAFETY: sigwait reads the set and writes one int.
            if unsafe { libc::sigwait(&set, &mut signal) } == 0 {
                handle.send(HostEvent::Quit);
            }
        }
    });
    if spawned.is_err() {
        eprintln!("Zotify: couldn't watch for quit signals");
    }
}

thread_local! {
    static CLIPBOARD: RefCell<Option<arboard::Clipboard>> = const { RefCell::new(None) };
}

/// Copy and paste in text fields. The clipboard is kept for the app's life: on Wayland, what
/// Zotify copied is served from it.
fn set_up_clipboard() {
    fn with<R>(f: impl FnOnce(&mut arboard::Clipboard) -> Option<R>) -> Option<R> {
        CLIPBOARD.with(|c| {
            let mut c = c.borrow_mut();
            if c.is_none() {
                *c = arboard::Clipboard::new().ok();
            }
            c.as_mut().and_then(f)
        })
    }
    zui::textfield::set_clipboard(
        || with(|c| c.get_text().ok()),
        |text| {
            with(|c| c.set_text(text.to_string()).ok());
        },
    );
}

fn main() {
    let started = Instant::now();
    system::libc::limit_malloc_arenas();
    system::memory::note_lasting_mappings();
    system::libc::no_gl_driver();
    let args: Vec<String> = std::env::args().collect();
    let arg = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).map(std::path::PathBuf::from);
    if let Some(file) = arg("--tour") {
        let shots = arg("--shots").unwrap_or_else(|| std::path::PathBuf::from("."));
        system::libc::exit_now(tour::run(&file, &shots));
    }
    let measure_startup = args.iter().any(|a| a == "--measure-startup");
    let signals = block_quit_signals();
    let event_loop = match EventLoop::<HostEvent>::with_user_event().build() {
        Ok(l) => l,
        Err(e) => {
            eprintln!("Zotify: no display to open a window on: {e}");
            std::process::exit(1);
        }
    };
    let proxy = event_loop.create_proxy();
    let handle = HostHandle::new(proxy.clone());
    rt::init(move || {
        let _ = proxy.send_event(HostEvent::Wake);
    });
    // The bus name is claimed on its own thread while the rest gets ready.
    let claim = mpris::claim();
    zui::text::init(assets::GEIST);
    set_up_clipboard();
    let mpris = match claim.wait() {
        Claim::Got(m) => Some(Rc::new(m)),
        Claim::Taken => {
            // Zotify is already running: show its window instead.
            mpris::raise_running();
            system::libc::exit_now(0);
        }
        Claim::NoBus(e) => {
            eprintln!("Zotify: no session bus ({e}); running without media controls");
            None
        }
    };
    wait_for_quit_signals(signals, handle.clone());
    let app = App::new();
    connect_playback(&app, mpris.as_ref(), Some(&handle));
    let shell = ZotifyShell { app, handle, mpris };
    let mut host = Host::new(shell, started, measure_startup);
    if let Err(e) = event_loop.run_app(&mut host) {
        eprintln!("Zotify: the window loop stopped: {e}");
    }
    system::libc::exit_now(0);
}
