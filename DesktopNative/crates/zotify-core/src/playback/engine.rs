//! The audio player the queue talks to. Zotify's own player ([NativeEngine]) plays the songs;
//! libmpv ([MpvEngine]) takes over for a song it can't play (not an MP3, a broken file), and
//! for everything if it can't work here at all (no libmpg123, no sound server). Each is loaded
//! only when first needed, so a run that never needs mpv never loads it. ZOTIFY_AUDIO=mpv
//! makes mpv play everything.
//!
//! Call everything from the main thread. Events arrive through [Listener], on the main thread
//! too.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use crate::playback::mpv::MpvEngine;
pub use crate::playback::mpv::NONE;
use crate::playback::native::NativeEngine;

/// What the queue hears from the engine (on the main thread).
pub trait Listener {
    /// The song with [key] started (it was loaded, or the lined-up song followed on).
    fn on_started(&self, key: i64, followed_on: bool);
    /// The current song is ready; its length is known.
    fn on_loaded(&self, duration_ms: i64);
    /// The song with [key] couldn't be played ([reason] is the player's).
    fn on_failed(&self, key: i64, reason: String);
    /// The last song ended with nothing lined up after it.
    fn on_idle(&self);
    fn on_paused_changed(&self, paused: bool);
    /// Waiting for data (the server's drive waking up, a slow connection).
    fn on_buffering_changed(&self, buffering: bool);
    /// A seek finished, or playback (re)started: the position jumped.
    fn on_position_jumped(&self);
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Player {
    Native,
    Mpv,
}

/// Passes one player's events on, while that player is the one playing.
struct Relay {
    player: Player,
    engine: RefCell<Weak<AudioEngine>>,
}

impl Relay {
    fn listener(&self) -> Option<Rc<dyn Listener>> {
        let engine = self.engine.borrow().upgrade()?;
        if engine.using.get() != self.player {
            return None;
        }
        engine.listener.borrow().as_ref().and_then(Weak::upgrade)
    }
}

impl Listener for Relay {
    fn on_started(&self, key: i64, followed_on: bool) {
        if let Some(engine) = self.engine.borrow().upgrade()
            && engine.using.get() == self.player
        {
            engine.started(key);
        }
        if let Some(l) = self.listener() {
            l.on_started(key, followed_on);
        }
    }
    fn on_loaded(&self, duration_ms: i64) {
        if let Some(l) = self.listener() {
            l.on_loaded(duration_ms);
        }
    }
    fn on_failed(&self, key: i64, reason: String) {
        if let Some(l) = self.listener() {
            l.on_failed(key, reason);
        }
    }
    fn on_idle(&self) {
        if let Some(l) = self.listener() {
            l.on_idle();
        }
    }
    fn on_paused_changed(&self, paused: bool) {
        if let Some(l) = self.listener() {
            l.on_paused_changed(paused);
        }
    }
    fn on_buffering_changed(&self, buffering: bool) {
        if let Some(l) = self.listener() {
            l.on_buffering_changed(buffering);
        }
    }
    fn on_position_jumped(&self) {
        if self.player == Player::Native
            && let Some(engine) = self.engine.borrow().upgrade()
        {
            engine.sought.set(false);
        }
        if let Some(l) = self.listener() {
            l.on_position_jumped();
        }
    }
}

/// A song as it was given to the player (to hand it to the other one).
#[derive(Clone)]
struct Given {
    key: i64,
    url: String,
    /// Where it was to start, or was last sought to.
    at_ms: i64,
}

pub struct AudioEngine {
    native: Rc<NativeEngine>,
    mpv: Rc<MpvEngine>,
    using: Cell<Player>,
    /// Zotify's own player can't work here (for now: tried again after resting).
    native_off: Cell<bool>,
    /// ZOTIFY_AUDIO=mpv.
    mpv_only: bool,
    listener: RefCell<Option<Weak<dyn Listener>>>,
    relays: [Rc<Relay>; 2],
    /// The songs loaded and lined up, and whether it was to play.
    current: RefCell<Option<Given>>,
    next: RefCell<Option<Given>>,
    playing: Cell<bool>,
    /// A seek was asked for that Zotify's own player hasn't reached yet (its position is
    /// still the old one).
    sought: Cell<bool>,
}

impl AudioEngine {
    /// [test_volume]: a fixed volume (0–100) for silent tests.
    pub fn new(test_volume: Option<i32>) -> Rc<Self> {
        let engine = Rc::new(AudioEngine {
            native: NativeEngine::new(test_volume),
            mpv: MpvEngine::new(test_volume),
            using: Cell::new(Player::Native),
            native_off: Cell::new(false),
            mpv_only: std::env::var("ZOTIFY_AUDIO").is_ok_and(|v| v == "mpv"),
            listener: RefCell::new(None),
            relays: [
                Rc::new(Relay { player: Player::Native, engine: RefCell::new(Weak::new()) }),
                Rc::new(Relay { player: Player::Mpv, engine: RefCell::new(Weak::new()) }),
            ],
            current: RefCell::new(None),
            next: RefCell::new(None),
            playing: Cell::new(false),
            sought: Cell::new(false),
        });
        for relay in &engine.relays {
            *relay.engine.borrow_mut() = Rc::downgrade(&engine);
        }
        let native_relay: Rc<dyn Listener> = engine.relays[0].clone();
        let mpv_relay: Rc<dyn Listener> = engine.relays[1].clone();
        engine.native.set_listener(Rc::downgrade(&native_relay));
        engine.mpv.set_listener(Rc::downgrade(&mpv_relay));
        let weak = Rc::downgrade(&engine);
        engine.native.set_fallback(move |key, reason| {
            if let Some(engine) = weak.upgrade() {
                engine.fall_back(key, reason);
            }
        });
        engine
    }

    pub fn set_listener(&self, listener: Weak<dyn Listener>) {
        *self.listener.borrow_mut() = Some(listener);
    }

    pub fn set_volume(&self, percent: f64) {
        self.native.set_volume(percent);
        self.mpv.set_volume(percent);
    }

    pub fn current_key(&self) -> i64 {
        match self.using.get() {
            Player::Native => self.native.current_key(),
            Player::Mpv => self.mpv.current_key(),
        }
    }

    pub fn next_key(&self) -> i64 {
        match self.using.get() {
            Player::Native => self.native.next_key(),
            Player::Mpv => self.mpv.next_key(),
        }
    }

    /// Loads [url] as the current song (queue item [key]) from [start_ms], playing it if
    /// [play]. False if no player could start.
    pub fn load(&self, key: i64, url: &str, start_ms: i64, play: bool) -> bool {
        *self.current.borrow_mut() = Some(Given { key, url: url.to_string(), at_ms: start_ms });
        *self.next.borrow_mut() = None;
        self.playing.set(play);
        self.sought.set(false);
        if !self.mpv_only && !self.native_off.get() {
            match self.native.load(key, url, start_ms, play) {
                Ok(()) => {
                    if self.using.get() == Player::Mpv {
                        // Only a song this player couldn't play needed mpv: let it go again.
                        self.mpv.rest();
                    }
                    self.using.set(Player::Native);
                    return true;
                }
                Err(e) => {
                    eprintln!("Zotify's audio player can't run ({e}): mpv plays instead");
                    self.native_off.set(true);
                }
            }
        }
        if self.using.get() == Player::Native {
            self.native.stop();
        }
        self.using.set(Player::Mpv);
        self.mpv.load(key, url, start_ms, play)
    }

    /// Zotify's own player couldn't play song [key]: mpv plays it (and what's lined up after),
    /// from where it was, until the next load.
    fn fall_back(&self, key: i64, reason: String) {
        let Some(given) = [self.current.borrow().clone(), self.next.borrow().clone()].into_iter().flatten().find(|g| g.key == key) else {
            return;
        };
        eprintln!("Zotify's audio player couldn't play a song ({reason}): mpv plays it");
        let next = self.next.borrow().clone().filter(|n| n.key != key);
        let followed_on = self.current.borrow().as_ref().map(|c| c.key) != Some(key);
        // From where it was: the position it had reached (a broken file mid-song), else where
        // it was to start (it never started: not an MP3, or a seek it couldn't make).
        let reached = if followed_on || self.sought.get() { None } else { self.native.position_ms() };
        let at_ms = reached.unwrap_or(given.at_ms).max(0);
        self.native.stop();
        self.using.set(Player::Mpv);
        *self.current.borrow_mut() = Some(Given { at_ms, ..given.clone() });
        *self.next.borrow_mut() = None;
        if !self.mpv.load(given.key, &given.url, at_ms, self.playing.get()) {
            if let Some(listener) = self.listener.borrow().as_ref().and_then(Weak::upgrade) {
                listener.on_failed(key, reason);
            }
            return;
        }
        if followed_on && let Some(listener) = self.listener.borrow().as_ref().and_then(Weak::upgrade) {
            listener.on_started(key, true);
        }
        if let Some(next) = next {
            self.line_up(next.key, &next.url);
        }
    }

    /// The playing player started song [key]: if it's the one lined up, it is current now.
    fn started(&self, key: i64) {
        let next_started = self.next.borrow().as_ref().is_some_and(|n| n.key == key);
        if next_started {
            *self.current.borrow_mut() = self.next.borrow_mut().take();
        }
        if self.current.borrow().as_ref().is_some_and(|c| c.key == key) {
            self.sought.set(false);
        }
    }

    /// Lines up [url] (queue item [key]) to follow the current song. Replaces anything lined up.
    pub fn line_up(&self, key: i64, url: &str) {
        *self.next.borrow_mut() = Some(Given { key, url: url.to_string(), at_ms: 0 });
        match self.using.get() {
            Player::Native => self.native.line_up(key, url),
            Player::Mpv => self.mpv.line_up(key, url),
        }
    }

    /// Nothing follows the current song.
    pub fn clear_line_up(&self) {
        *self.next.borrow_mut() = None;
        match self.using.get() {
            Player::Native => self.native.clear_line_up(),
            Player::Mpv => self.mpv.clear_line_up(),
        }
    }

    /// Moves on to the lined-up song now (its start arrives as [Listener::on_started]).
    pub fn play_lined_up(&self) -> bool {
        let moved = match self.using.get() {
            Player::Native => self.native.play_lined_up(),
            Player::Mpv => self.mpv.play_lined_up(),
        };
        if moved {
            let next = self.next.borrow_mut().take();
            if next.is_some() {
                *self.current.borrow_mut() = next;
            }
        }
        moved
    }

    pub fn set_paused(&self, paused: bool) {
        self.playing.set(!paused);
        match self.using.get() {
            Player::Native => self.native.set_paused(paused),
            Player::Mpv => self.mpv.set_paused(paused),
        }
    }

    pub fn seek_to(&self, position_ms: i64) {
        if let Some(current) = self.current.borrow_mut().as_mut() {
            current.at_ms = position_ms.max(0);
        }
        if self.using.get() == Player::Native {
            self.sought.set(true);
        }
        match self.using.get() {
            Player::Native => self.native.seek_to(position_ms),
            Player::Mpv => self.mpv.seek_to(position_ms),
        }
    }

    /// Where the current song is, in ms (None if nothing is loaded).
    pub fn position_ms(&self) -> Option<i64> {
        match self.using.get() {
            Player::Native => self.native.position_ms(),
            Player::Mpv => self.mpv.position_ms(),
        }
    }

    /// Stops and unloads everything.
    pub fn stop(&self) {
        *self.current.borrow_mut() = None;
        *self.next.borrow_mut() = None;
        self.native.stop();
        self.mpv.stop();
    }

    /// Lets the players go while nothing needs them (paused a while): their threads, the
    /// libraries they loaded and their buffers leave memory. The next [Self::load] starts one
    /// again. Returns at once.
    pub fn rest(&self) {
        *self.current.borrow_mut() = None;
        *self.next.borrow_mut() = None;
        self.native.rest();
        self.mpv.rest();
        self.native_off.set(false);
    }

    /// Both players have finished shutting down after resting (their libraries are unloaded):
    /// nothing changes the program's memory map behind the main thread's back.
    pub fn settled(&self) -> bool {
        self.native.settled() && self.mpv.settled()
    }

    /// Whether a player is running now (tests, measuring).
    pub fn is_running(&self) -> bool {
        self.native.is_running() || self.mpv.is_running()
    }

    /// Shuts the players down (Zotify is quitting). Waits at most a couple of seconds.
    pub fn release(&self) {
        self.native.release();
        self.mpv.release();
    }
}
