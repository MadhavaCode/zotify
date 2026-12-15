//! Zotify's own volume, under the system's (the player bar's slider, MPRIS's Volume). Kept in
//! ~/.local/state/zotify-desktop/volume.json, so it's the same next time. Each device has its
//! own: it isn't shared with the phone.

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use serde::{Deserialize, Serialize};

use crate::dirs;
use crate::flow::StateFlow;
use crate::playback::engine::AudioEngine;
use crate::rt::{self, Job};

/// Changes are written this long after the last one (a drag sends many).
const SAVE_AFTER_MS: i64 = 400;

/// What's heard: [level] unless [muted].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct VolumeLevel {
    /// 0–1, never 0: turning it all the way down mutes, keeping the level from before, so
    /// unmuting brings that back.
    pub level: f32,
    pub muted: bool,
}

impl Default for VolumeLevel {
    fn default() -> Self {
        VolumeLevel { level: 1.0, muted: false }
    }
}

impl VolumeLevel {
    /// 0–1, as heard.
    pub fn heard(&self) -> f32 {
        if self.muted { 0.0 } else { self.level }
    }

    /// Read from a file: anything out of range is put back in it.
    fn checked(self) -> VolumeLevel {
        let level = if self.level.is_finite() && self.level >= MIN_LEVEL { self.level.min(1.0) } else { 1.0 };
        VolumeLevel { level, muted: self.muted }
    }
}

/// Below this, it counts as all the way down (muted).
const MIN_LEVEL: f32 = 0.005;

pub struct Volume {
    engine: Rc<AudioEngine>,
    file: PathBuf,
    pub state: StateFlow<VolumeLevel>,
    save: RefCell<Option<Job>>,
}

impl Volume {
    /// Reads the saved volume (a tiny file, read at once) and gives it to [engine].
    pub fn new(engine: Rc<AudioEngine>, directory: PathBuf) -> Rc<Volume> {
        let file = directory.join("volume.json");
        let saved = fs::read(&file).ok().and_then(|b| serde_json::from_slice::<VolumeLevel>(&b).ok()).map(VolumeLevel::checked).unwrap_or_default();
        engine.set_volume(saved.heard() as f64 * 100.0);
        Rc::new(Volume { engine, file, state: StateFlow::new(saved), save: RefCell::new(None) })
    }

    pub fn get(&self) -> VolumeLevel {
        self.state.get()
    }

    /// Makes what's heard [heard] (0–1). All the way down mutes and keeps [restore] (the level
    /// before, e.g. where a drag started) for unmuting.
    pub fn set(&self, heard: f32, restore: f32) {
        let heard = if heard.is_finite() { heard.clamp(0.0, 1.0) } else { return };
        let next = if heard < MIN_LEVEL {
            VolumeLevel { level: if restore >= MIN_LEVEL { restore.min(1.0) } else { self.get().level }, muted: true }
        } else {
            VolumeLevel { level: heard, muted: false }
        };
        self.apply(next);
    }

    /// Mutes, or brings back the level from before.
    pub fn toggle_mute(&self) {
        let now = self.get();
        self.apply(VolumeLevel { level: now.level, muted: !now.muted });
    }

    fn apply(&self, next: VolumeLevel) {
        if next == self.get() {
            return;
        }
        self.state.set(next);
        self.engine.set_volume(next.heard() as f64 * 100.0);
        if let Some(job) = self.save.borrow_mut().take() {
            job.cancel();
        }
        let (file, state) = (self.file.clone(), self.state.clone());
        let job = rt::spawn(async move {
            rt::sleep_ms(SAVE_AFTER_MS).await;
            write(&file, state.get());
        });
        *self.save.borrow_mut() = Some(job);
    }

    /// Writes a change still waiting to be saved (quitting).
    pub fn save_now(&self) {
        let pending = self.save.borrow_mut().take();
        if let Some(job) = pending
            && job.is_active()
        {
            job.cancel();
            write(&self.file, self.get());
        }
    }
}

fn write(file: &Path, level: VolumeLevel) {
    if let Ok(text) = serde_json::to_vec(&level) {
        // Not saved this time; the next change tries again.
        let _ = dirs::write_atomic(file, &text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        rt::init(|| {});
        let dir = std::env::temp_dir().join(format!("zotify-volume-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn all_the_way_down_mutes_and_unmuting_brings_the_level_back() {
        let dir = temp_dir("mute");
        let volume = Volume::new(AudioEngine::new(None), dir.clone());
        assert_eq!(volume.get(), VolumeLevel { level: 1.0, muted: false });
        volume.set(0.6, 0.6);
        // A drag from 0.6 down past 0.01 to nothing.
        volume.set(0.01, 0.6);
        volume.set(0.0, 0.6);
        assert_eq!(volume.get(), VolumeLevel { level: 0.6, muted: true });
        assert_eq!(volume.get().heard(), 0.0);
        volume.toggle_mute();
        assert_eq!(volume.get(), VolumeLevel { level: 0.6, muted: false });
        volume.toggle_mute();
        // Up from muted: heard again, at the new level.
        volume.set(0.3, 0.6);
        assert_eq!(volume.get(), VolumeLevel { level: 0.3, muted: false });
        // No save left waiting when the test's runtime goes.
        volume.save_now();
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn kept_for_next_time() {
        let dir = temp_dir("saved");
        let volume = Volume::new(AudioEngine::new(None), dir.clone());
        volume.set(0.42, 0.42);
        volume.toggle_mute();
        volume.save_now();
        assert_eq!(fs::read_to_string(dir.join("volume.json")).unwrap(), r#"{"level":0.42,"muted":true}"#);
        let again = Volume::new(AudioEngine::new(None), dir.clone());
        assert_eq!(again.get(), VolumeLevel { level: 0.42, muted: true });
        // A broken or out-of-range file means full volume, never silence for good.
        fs::write(dir.join("volume.json"), r#"{"level":0.0,"muted":false}"#).unwrap();
        assert_eq!(Volume::new(AudioEngine::new(None), dir.clone()).get(), VolumeLevel::default());
        fs::write(dir.join("volume.json"), "nonsense").unwrap();
        assert_eq!(Volume::new(AudioEngine::new(None), dir.clone()).get(), VolumeLevel::default());
        let _ = fs::remove_dir_all(dir);
    }
}
