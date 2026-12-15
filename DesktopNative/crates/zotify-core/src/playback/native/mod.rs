//! Zotify's own audio player: fetches the song (into a nameless file), decodes it (Opus with
//! libopus, MP3 with libmpg123: [codec]) and sends it to the sound server over its socket, all
//! on one thread of its own ([player]) that wakes about once a second while playing. It needs
//! a few hundred kilobytes where libmpv needed tens of megabytes (mpv brings its whole media
//! stack along) and a fraction of the processor time. Anything else (another format, a
//! missing library, no sound server) is played by libmpv instead ([crate::playback::engine]).
//!
//! Call everything from the main thread; events come back on it through [Listener].

mod codec;
mod fetch;
mod mpg123;
mod opus;
mod player;
mod pulse;

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::os::fd::{FromRawFd, OwnedFd};
use std::rc::{Rc, Weak};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::playback::engine::Listener;
use crate::playback::mpv::NONE;
use crate::rt::{self, MainHandle};
use player::{Clock, Command, Report, Shared};

/// mpv's volume scale: 0–100, heard as cubic (half way sounds about half as loud).
fn gain_of(percent: f64) -> f32 {
    (percent.clamp(0.0, 100.0) / 100.0).powi(3) as f32
}

thread_local! {
    /// The engine, for reports posted from the audio thread (they can't carry an Rc).
    static ENGINE: RefCell<Weak<NativeEngine>> = const { RefCell::new(Weak::new()) };
}

pub struct NativeEngine {
    main: MainHandle,
    listener: RefCell<Option<Weak<dyn Listener>>>,
    /// The volume as a gain on the samples (0–1).
    gain: Cell<f32>,
    /// Silent testing (ZOTIFY_TEST_VOLUME): every sample is also multiplied by this, so the
    /// volume still works (and is tested) while nothing is heard.
    test_gain: Option<f32>,
    shared: RefCell<Option<Arc<Shared>>>,
    thread: RefCell<Option<JoinHandle<()>>>,
    current_key: Cell<i64>,
    next_key: Cell<i64>,
    /// Called instead of reporting a song this player couldn't play (not one it couldn't fetch).
    fallback: RefCell<Option<Box<dyn Fn(i64, String)>>>,
}

impl NativeEngine {
    /// [test_volume]: a fixed volume (0–100) for silent tests.
    pub fn new(test_volume: Option<i32>) -> Rc<NativeEngine> {
        let test_gain = test_volume.map(|v| gain_of(v as f64));
        let engine = Rc::new(NativeEngine {
            main: rt::main_handle(),
            listener: RefCell::new(None),
            gain: Cell::new(1.0),
            test_gain,
            shared: RefCell::new(None),
            thread: RefCell::new(None),
            current_key: Cell::new(NONE),
            next_key: Cell::new(NONE),
            fallback: RefCell::new(None),
        });
        ENGINE.with(|cell| *cell.borrow_mut() = Rc::downgrade(&engine));
        engine
    }

    pub fn set_listener(&self, listener: Weak<dyn Listener>) {
        *self.listener.borrow_mut() = Some(listener);
    }

    pub fn set_fallback(&self, fallback: impl Fn(i64, String) + 'static) {
        *self.fallback.borrow_mut() = Some(Box::new(fallback));
    }

    fn listener(&self) -> Option<Rc<dyn Listener>> {
        self.listener.borrow().as_ref().and_then(Weak::upgrade)
    }

    fn send(&self, command: Command) {
        if let Some(shared) = self.shared.borrow().as_ref() {
            shared.send(command);
        }
    }

    /// The volume as mpv hears it (0–100, cubic: half way sounds about half as loud).
    pub fn set_volume(&self, percent: f64) {
        let gain = gain_of(percent);
        if gain != self.gain.get() {
            self.gain.set(gain);
            self.send(Command::Gain(gain));
        }
    }

    pub fn current_key(&self) -> i64 {
        self.current_key.get()
    }

    pub fn next_key(&self) -> i64 {
        self.next_key.get()
    }

    pub fn is_running(&self) -> bool {
        self.shared.borrow().is_some()
    }

    /// Starts the audio thread if it isn't running. Err if this player can't work here (no
    /// sound server): then libmpv plays instead.
    pub fn start(&self) -> Result<(), String> {
        if self.is_running() {
            return Ok(());
        }
        // A thread resting from before: it ends at once (it only closes its connection).
        if let Some(thread) = self.thread.borrow_mut().take() {
            let _ = thread.join();
        }
        let pulse = pulse::Pulse::connect("Zotify").map_err(|e| format!("no sound server ({e})"))?;
        // SAFETY: eventfd has no preconditions; a negative result is an error.
        let fd = unsafe { libc::eventfd(0, libc::EFD_NONBLOCK | libc::EFD_CLOEXEC) };
        if fd < 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        // SAFETY: a fresh descriptor that nothing else owns.
        let wake = unsafe { OwnedFd::from_raw_fd(fd) };
        let shared = Arc::new(Shared { commands: Mutex::new(VecDeque::new()), wake, clock: Mutex::new(Clock::idle()) });
        let directory = crate::dirs::cache().join("audio");
        let agent = crate::data::api::http_agent();
        let main = self.main.clone();
        let thread_shared = shared.clone();
        let gain = self.gain.get();
        let test_gain = self.test_gain;
        let thread = std::thread::Builder::new()
            .name("zotify-audio".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                player::run(pulse, thread_shared, agent, directory, gain, test_gain, move |report| {
                    main.post(move || {
                        let engine = ENGINE.with(|cell| cell.borrow().upgrade());
                        if let Some(engine) = engine {
                            engine.handle(report);
                        }
                    });
                })
            })
            .map_err(|e| e.to_string())?;
        *self.shared.borrow_mut() = Some(shared);
        *self.thread.borrow_mut() = Some(thread);
        Ok(())
    }

    pub fn load(&self, key: i64, url: &str, start_ms: i64, play: bool) -> Result<(), String> {
        self.start()?;
        self.send(Command::Load { key, url: url.to_string(), start_ms, play });
        self.current_key.set(key);
        self.next_key.set(NONE);
        Ok(())
    }

    pub fn line_up(&self, key: i64, url: &str) {
        if !self.is_running() || self.current_key.get() == NONE || key == self.next_key.get() {
            return;
        }
        self.send(Command::LineUp { key, url: url.to_string() });
        self.next_key.set(key);
    }

    pub fn clear_line_up(&self) {
        if self.next_key.get() == NONE {
            return;
        }
        self.send(Command::ClearLineUp);
        self.next_key.set(NONE);
    }

    pub fn play_lined_up(&self) -> bool {
        if !self.is_running() || self.next_key.get() == NONE {
            return false;
        }
        self.send(Command::PlayLinedUp);
        true
    }

    pub fn set_paused(&self, paused: bool) {
        self.send(Command::Pause(paused));
    }

    pub fn seek_to(&self, position_ms: i64) {
        self.send(Command::Seek(position_ms.max(0)));
    }

    /// Where the current song is, in ms (None if nothing is loaded).
    pub fn position_ms(&self) -> Option<i64> {
        if self.current_key.get() == NONE {
            return None;
        }
        let shared = self.shared.borrow();
        let clock = *shared.as_ref()?.clock.lock().ok()?;
        (clock.key == self.current_key.get()).then(|| clock.position_ms(Instant::now()))
    }

    pub fn stop(&self) {
        self.send(Command::Stop);
        self.current_key.set(NONE);
        self.next_key.set(NONE);
    }

    /// Ends the audio thread: the sound server connection closes and libmpg123 is let go.
    /// The next [Self::load] starts it again (a few milliseconds). Doesn't wait.
    pub fn rest(&self) {
        if !self.is_running() {
            return;
        }
        self.stop();
        self.send(Command::Quit);
        self.shared.borrow_mut().take();
    }

    /// The audio thread has ended (after [Self::rest]), libmpg123 with it.
    pub fn settled(&self) -> bool {
        let done = self.thread.borrow().as_ref().is_none_or(|t| t.is_finished());
        if done && let Some(thread) = self.thread.borrow_mut().take() {
            let _ = thread.join();
        }
        done
    }

    /// Zotify is quitting: ends the audio thread, waiting a little for it.
    pub fn release(&self) {
        self.stop();
        self.send(Command::Quit);
        self.shared.borrow_mut().take();
        if let Some(thread) = self.thread.borrow_mut().take() {
            let deadline = Instant::now() + Duration::from_secs(1);
            while !thread.is_finished() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
            if thread.is_finished() {
                let _ = thread.join();
            }
        }
    }

    fn handle(&self, report: Report) {
        let Some(listener) = self.listener() else { return };
        match report {
            Report::Started { key, followed_on } => {
                if key != self.current_key.get() && !followed_on {
                    // A load that has been replaced by another meanwhile.
                    return;
                }
                if followed_on {
                    self.current_key.set(key);
                    self.next_key.set(NONE);
                }
                listener.on_started(key, followed_on);
            }
            Report::Loaded(duration) => listener.on_loaded(duration),
            Report::Failed { key, reason, fetching } => {
                if !fetching && let Some(fallback) = self.fallback.borrow().as_ref() {
                    // This player couldn't play it: another one tries (it reports from then on),
                    // from the position this one had reached.
                    fallback(key, reason);
                    self.current_key.set(NONE);
                    self.next_key.set(NONE);
                    return;
                }
                listener.on_failed(key, reason)
            }
            Report::Idle => {
                if self.current_key.get() == NONE {
                    return;
                }
                self.current_key.set(NONE);
                self.next_key.set(NONE);
                listener.on_idle();
            }
            Report::Paused(on) => listener.on_paused_changed(on),
            Report::Buffering(on) => listener.on_buffering_changed(on),
            Report::Jumped => listener.on_position_jumped(),
        }
    }
}
