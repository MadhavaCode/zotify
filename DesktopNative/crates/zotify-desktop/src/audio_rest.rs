//! Lets the audio player go while it isn't needed: paused for a while, it shuts down and its
//! memory (its thread, buffers, the libraries it loads) goes back to the system. Play starts it
//! again from the same place, a fraction of a second later. With the window closed that
//! happens soon after pausing, and then the rest of what Zotify holds goes back too
//! ([crate::system::memory]): it sits in the background with almost nothing. With the window
//! open, the player rests only after a long pause (you may press play again any moment).

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use zotify_core::playback::engine::AudioEngine;
use zotify_core::playback::queue::PlaybackQueue;
use zrt::rt::{self, Job};

/// Paused this long with the window closed: let the audio player go. A quick pause and play
/// from the media keys stays instant.
const CLOSED_AFTER_MS: i64 = 10_000;
/// Paused this long with the window open.
const OPEN_AFTER_MS: i64 = 180_000;
/// After the player has rested with the window closed: it finishes shutting down on its own
/// thread (checked this often, for at most [SETTLE_TRIES]), then the rest goes back.
const SETTLE_CHECK_MS: i64 = 250;
const SETTLE_TRIES: u32 = 40;
/// After the window closes: what its last work (covers decoding then) freed goes back.
const TRIM_AFTER_CLOSE_MS: i64 = 3_000;
/// After a song starts (or play is pressed) with the window closed: the code that took (the
/// queue, sharing, the media controls) goes back too, so playing holds only the audio's.
const TRIM_AFTER_SONG_MS: i64 = 10_000;

pub struct AudioRest {
    queue: Rc<PlaybackQueue>,
    engine: Rc<AudioEngine>,
    shown: Cell<bool>,
    paused: Cell<bool>,
    song: RefCell<Option<String>>,
    job: RefCell<Option<Job>>,
    trim_job: RefCell<Option<Job>>,
    me: Weak<AudioRest>,
}

impl AudioRest {
    pub fn new(queue: Rc<PlaybackQueue>, engine: Rc<AudioEngine>) -> Rc<AudioRest> {
        let paused = !queue.state.get().play_when_ready;
        let rest = Rc::new_cyclic(|me| AudioRest {
            queue,
            engine,
            shown: Cell::new(false),
            paused: Cell::new(paused),
            song: RefCell::new(None),
            job: RefCell::new(None),
            trim_job: RefCell::new(None),
            me: me.clone(),
        });
        let me = rest.me.clone();
        // Only play and pause count (a follower's position ticks don't put the wait off).
        rest.queue.state.subscribe(move |state| {
            let Some(rest) = me.upgrade() else { return };
            let song = state.now_playing.as_ref().map(|n| n.song_id.clone());
            let song_changed = *rest.song.borrow() != song;
            if song_changed {
                *rest.song.borrow_mut() = song;
            }
            let play_changed = rest.paused.get() == state.play_when_ready;
            if play_changed {
                rest.paused.set(!state.play_when_ready);
                rest.schedule();
            }
            if (song_changed || play_changed) && state.play_when_ready && !rest.shown.get() {
                rest.schedule_trim_after(TRIM_AFTER_SONG_MS);
            }
        });
        rest.schedule();
        // Started with no window (a test, or the window not shown yet): as after closing it.
        rest.schedule_trim();
        rest
    }

    /// The window opened or closed.
    pub fn window_shown(&self, shown: bool) {
        if self.shown.get() != shown {
            self.shown.set(shown);
            self.schedule();
            if let Some(job) = self.trim_job.borrow_mut().take() {
                job.cancel();
            }
            if !shown {
                self.schedule_trim();
            }
        }
    }

    /// Soon after the window closes: what its last work freed goes back, and the program's
    /// code pages (they come back from the file cache when needed: the audio's few).
    fn schedule_trim(&self) {
        self.schedule_trim_after(TRIM_AFTER_CLOSE_MS);
    }

    fn schedule_trim_after(&self, wait: i64) {
        if let Some(job) = self.trim_job.borrow_mut().take() {
            job.cancel();
        }
        let job = rt::spawn(async move {
            rt::sleep_ms(wait).await;
            crate::system::memory::release(crate::system::memory::Scope::Lasting);
        });
        *self.trim_job.borrow_mut() = Some(job);
    }

    fn schedule(&self) {
        if let Some(job) = self.job.borrow_mut().take() {
            job.cancel();
        }
        if !self.paused.get() {
            return;
        }
        // ZOTIFY_TEST_REST_MS: a shorter wait, for testing.
        let test = std::env::var("ZOTIFY_TEST_REST_MS").ok().and_then(|v| v.parse::<i64>().ok());
        let wait = test.unwrap_or(if self.shown.get() { OPEN_AFTER_MS } else { CLOSED_AFTER_MS });
        let queue = self.queue.clone();
        let engine = self.engine.clone();
        let closed = !self.shown.get();
        let job = rt::spawn(async move {
            rt::sleep_ms(wait).await;
            queue.rest_audio();
            if !closed {
                return;
            }
            // Only once no library is being unloaded: the release reads the memory map first.
            for _ in 0..SETTLE_TRIES {
                rt::sleep_ms(SETTLE_CHECK_MS).await;
                if engine.settled() {
                    crate::system::memory::release(crate::system::memory::Scope::All);
                    return;
                }
            }
        });
        *self.job.borrow_mut() = Some(job);
    }
}
