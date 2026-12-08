//! Tells Navidrome what you listen to ("scrobbling"): once you've listened to 30 seconds of a
//! song, it counts as a play (play counts, "Most played", "Recently played"). Only time
//! actually spent listening counts, so skipping ahead or skipping the song early doesn't.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::data::repository::MusicRepository;
use crate::rt::{self, Job, JobExt};

const PLAY_THRESHOLD_MS: i64 = 30_000;

pub struct Scrobbler {
    repository: Rc<MusicRepository>,
    /// The play being tracked (a song played twice in a row is two plays).
    song_id: RefCell<Option<String>>,
    length_ms: Cell<i64>,
    started_at_ms: Cell<i64>,
    listened_ms: Cell<i64>,
    /// When listening last (re)started (ms, monotonic); 0 while not playing.
    listening_since: Cell<i64>,
    sent_now_playing: Cell<bool>,
    counted: Cell<bool>,
    playing: Cell<bool>,
    timer: RefCell<Option<Job>>,
}

impl Scrobbler {
    pub fn new(repository: Rc<MusicRepository>) -> Rc<Self> {
        Rc::new(Scrobbler {
            repository,
            song_id: RefCell::new(None),
            length_ms: Cell::new(0),
            started_at_ms: Cell::new(0),
            listened_ms: Cell::new(0),
            listening_since: Cell::new(0),
            sent_now_playing: Cell::new(false),
            counted: Cell::new(false),
            playing: Cell::new(false),
            timer: RefCell::new(None),
        })
    }

    /// A new play of [song_id] (None: nothing) begins; [length_ms] is the song's length.
    pub fn song_changed(self: &Rc<Self>, song_id: Option<&str>, length_ms: i64) {
        self.pause();
        self.timer.cancel();
        *self.song_id.borrow_mut() = song_id.map(str::to_string);
        self.length_ms.set(length_ms);
        self.started_at_ms.set(0);
        self.listened_ms.set(0);
        self.listening_since.set(0);
        self.sent_now_playing.set(false);
        self.counted.set(false);
        if self.playing.get() {
            self.resume();
        }
    }

    /// Audio started or stopped coming out.
    pub fn playing_changed(self: &Rc<Self>, is_playing: bool) {
        self.playing.set(is_playing);
        if is_playing { self.resume() } else { self.pause() }
    }

    fn resume(self: &Rc<Self>) {
        let Some(id) = self.song_id.borrow().clone() else {
            return;
        };
        if self.counted.get() || self.listening_since.get() != 0 {
            return;
        }
        self.listening_since.set(now());
        if !self.sent_now_playing.get() {
            // "Playing now" itself (with play/pause and position) is reported by QueueSync.
            self.sent_now_playing.set(true);
            self.started_at_ms.set(rt::now_ms());
        }
        let left = (self.play_threshold_ms() - self.listened_ms.get()).max(0);
        self.timer.cancel();
        let me = self.clone();
        let job = rt::spawn(async move {
            rt::sleep_ms(left).await;
            if me.song_id.borrow().as_deref() == Some(id.as_str()) && !me.counted.get() {
                me.counted.set(true);
                me.count_play(&id);
            }
        });
        *self.timer.borrow_mut() = Some(job);
    }

    fn pause(&self) {
        self.timer.cancel();
        if self.listening_since.get() != 0 {
            self.listened_ms.set(self.listened_ms.get() + now() - self.listening_since.get());
            self.listening_since.set(0);
        }
    }

    /// 30 seconds (or, for a song shorter than that, most of it).
    fn play_threshold_ms(&self) -> i64 {
        let length = self.length_ms.get();
        if (1..PLAY_THRESHOLD_MS).contains(&length) { length * 3 / 4 } else { PLAY_THRESHOLD_MS }
    }

    fn count_play(&self, id: &str) {
        let started_at = self.started_at_ms.get();
        let repository = self.repository.clone();
        let id = id.to_string();
        rt::spawn(async move {
            if let Err(error) = repository.scrobble(&id, true, started_at).await {
                // Not worth bothering you about (e.g. Tailscale was off); the song still plays.
                eprintln!("Couldn't report a play: {}", error.title());
            }
        });
    }
}

fn now() -> i64 {
    rt::elapsed_ms() + 1
}
