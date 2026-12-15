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
/// queue, sharing, the media controls) goes back too, so playing holds only the audio's. The
/// same after another device changes the queue while it's paused here.
const TRIM_AFTER_SONG_MS: i64 = 10_000;
/// Playing with the window closed: how often to look whether work since the last release
/// (sharing, a cover file, a library call finishing late) left memory behind, and how much
/// more than right after that release (kB) means it did.
const WATCH_MS: i64 = 10_000;
const WATCH_GROWTH_KB: u64 = 1024;

pub struct AudioRest {
    queue: Rc<PlaybackQueue>,
    engine: Rc<AudioEngine>,
    shown: Cell<bool>,
    paused: Cell<bool>,
    song: RefCell<Option<String>>,
    job: RefCell<Option<Job>>,
    trim_job: RefCell<Option<Job>>,
    watch_job: RefCell<Option<Job>>,
    /// Anonymous memory (kB) right after the last release here.
    released_at_kb: Rc<Cell<Option<u64>>>,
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
            watch_job: RefCell::new(None),
            released_at_kb: Rc::new(Cell::new(None)),
            me: me.clone(),
        });
        let me = rest.me.clone();
        // Only play and pause count for resting (a follower's position ticks don't put the wait
        // off).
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
                rest.watch();
            }
            // With the window closed, the code that ran goes back a moment after: after a song
            // starts (or play), and, while nothing plays here, after any change (another
            // device's skip, takeover or edit; each change puts it off).
            if !rest.shown.get() && (song_changed || play_changed || !state.play_when_ready) {
                rest.schedule_trim_after(TRIM_AFTER_SONG_MS);
            }
        });
        rest.schedule();
        // Started with no window (a test, or the window not shown yet): as after closing it.
        rest.schedule_trim();
        rest.watch();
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
            self.watch();
        }
    }

    /// While music plays here with the window closed: every [WATCH_MS], if memory grew by
    /// [WATCH_GROWTH_KB] since the last release, release again (what the release before
    /// missed: work that finished after it). Nothing runs paused or with the window open.
    fn watch(&self) {
        let wanted = !self.shown.get() && !self.paused.get();
        if !wanted {
            if let Some(job) = self.watch_job.borrow_mut().take() {
                job.cancel();
            }
            return;
        }
        if self.watch_job.borrow().as_ref().is_some_and(Job::is_active) {
            return;
        }
        let released_at = self.released_at_kb.clone();
        let job = rt::spawn(async move {
            loop {
                rt::sleep_ms(WATCH_MS).await;
                let Some(now) = crate::system::memory::anon_kb() else { return };
                if released_at.get().is_none_or(|at| now >= at + WATCH_GROWTH_KB) {
                    release_lasting(&released_at);
                }
            }
        });
        *self.watch_job.borrow_mut() = Some(job);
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
        let released_at = self.released_at_kb.clone();
        let job = rt::spawn(async move {
            rt::sleep_ms(wait).await;
            release_lasting(&released_at);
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
            // Once the player has finished shutting down (and no library is being unloaded:
            // the full release reads the memory map first). With the window open only what
            // the allocator holds free goes back (the window's code is in use).
            for _ in 0..SETTLE_TRIES {
                rt::sleep_ms(SETTLE_CHECK_MS).await;
                if engine.settled() {
                    if closed {
                        crate::system::memory::release(crate::system::memory::Scope::All);
                    } else {
                        crate::system::libc::trim_memory();
                    }
                    return;
                }
            }
        });
        *self.job.borrow_mut() = Some(job);
    }
}

/// Gives back what's free and the program's code pages, and notes how much is left.
fn release_lasting(released_at_kb: &Cell<Option<u64>>) {
    crate::system::memory::release(crate::system::memory::Scope::Lasting);
    released_at_kb.set(crate::system::memory::anon_kb());
}
