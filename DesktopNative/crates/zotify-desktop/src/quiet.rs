//! Gives back what a burst of frames left behind, once the window goes quiet: an animation
//! (a song change's colour fade, a panel sliding, play turning to pause) or a big repaint
//! allocates large images, and the allocator keeps the freed ones for reuse (after big frees
//! glibc serves big blocks from its heap, and keeps what's freed there). Two steps after the
//! last busy frame:
//! - quiet ([QUIET_MS]): the renderer's scratch buffer, shadows no longer on screen, covers
//!   only pictures changing in place held, and the allocator's free memory go back (see
//!   [trim]);
//! - settled ([SETTLED_MS]): what only pages you've left used goes too: their images (unless
//!   you can go back to them), their glow images and covers (the disk cache keeps those; going
//!   back decodes them again in a few ms), and list rows' images (see
//!   [zui::engine::Engine::settle]). Quick navigation keeps them all, so it stays as smooth.
//!
//! Small frames (the progress line moving) don't count as busy, so this happens while a song
//! plays too. One timer per burst; nothing at all while nothing moves.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use zrt::rt::{self, Job};

/// Quiet this long after the last busy frame.
const QUIET_MS: u64 = 1_500;
/// Settled: quiet this long.
const SETTLED_MS: u64 = 10_000;
/// A frame that repainted at least 1/16 of the window counts as busy.
const BIG_REPAINT_SHARE: i64 = 16;

/// What has become due ([QuietTrim::take_due]).
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Due {
    pub quiet: bool,
    pub settled: bool,
}

#[derive(Default)]
pub struct QuietTrim {
    busy_at: Rc<Cell<Option<Instant>>>,
    /// Steps of this burst already due (0, 1 = quiet, 2 = settled).
    step: Rc<Cell<u8>>,
    due: Rc<Cell<Due>>,
    job: Option<Job>,
}

impl QuietTrim {
    /// A frame was drawn ([repainted] px of a [window_px] window).
    pub fn frame_done(&mut self, repainted: i64, window_px: i64) {
        let busy = zui::anim::any_running() || (repainted > 0 && repainted * BIG_REPAINT_SHARE >= window_px);
        if !busy {
            return;
        }
        // A timer waiting for the quiet step sees the new time when it wakes; one already
        // past it sleeps toward the settled step, so it starts over.
        let waiting_for_quiet = self.step.get() == 0;
        self.busy_at.set(Some(Instant::now()));
        self.step.set(0);
        if waiting_for_quiet && self.job.as_ref().is_some_and(Job::is_active) {
            return;
        }
        if let Some(job) = self.job.take() {
            job.cancel();
        }
        let (busy_at, step, due) = (self.busy_at.clone(), self.step.clone(), self.due.clone());
        self.job = Some(rt::spawn(async move {
            loop {
                let since = busy_at.get().map_or(Duration::MAX, |at| at.elapsed());
                let wait = Duration::from_millis(match step.get() {
                    0 => QUIET_MS,
                    1 => SETTLED_MS,
                    _ => return,
                });
                if since >= wait {
                    let mut d = due.get();
                    if step.get() == 0 {
                        d.quiet = true;
                    } else {
                        d.settled = true;
                    }
                    due.set(d);
                    step.set(step.get() + 1);
                    continue;
                }
                rt::sleep_ms((wait - since).as_millis() as i64 + 1).await;
            }
        }));
    }

    /// What has just become due (then: the shell's quiet/settled and [trim]).
    pub fn take_due(&mut self) -> Due {
        self.due.take()
    }

    /// The window closed (it lets everything go then anyway).
    pub fn cancel(&mut self) {
        if let Some(job) = self.job.take() {
            job.cancel();
        }
        self.due.set(Due::default());
        self.busy_at.set(None);
        self.step.set(0);
    }
}

/// What a quiet window gives back: the renderer's scratch buffer and shadows not on screen
/// (see [zui::engine::Engine::trim]), and once [settled] what only pages left behind used
/// ([zui::engine::Engine::settle]); then the allocator's free memory.
pub fn trim(engine: &mut zui::engine::Engine, settled: bool) {
    if settled {
        engine.settle();
    } else {
        engine.trim();
    }
    crate::system::libc::trim_memory();
}
