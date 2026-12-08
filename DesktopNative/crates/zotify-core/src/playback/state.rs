//! What the screens see of playback.

use crate::data::error::AppError;
use crate::rt;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NowPlaying {
    pub song_id: String,
    pub title: String,
    pub artist: String,
    pub cover_art_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct PlayerState {
    pub now_playing: Option<NowPlaying>,
    /// The user wants music playing (it may still be buffering). Drives the play/pause icon.
    pub play_when_ready: bool,
    /// Audio is actually coming out.
    pub is_playing: bool,
    pub is_buffering: bool,
    pub has_next: bool,
    /// Next picks a random song from the queue (see SecureShuffleOrder).
    pub shuffle: bool,
    pub error: Option<AppError>,
    /// Covers of the songs next and previous would play, so their colors can be ready in advance.
    pub next_cover_art_id: Option<String>,
    pub previous_cover_art_id: Option<String>,
    /// Where the song was at [position_at_ms] (monotonic ms); it moves on from there while playing.
    pub position_ms: i64,
    pub position_at_ms: i64,
    pub duration_ms: i64,
}

impl PlayerState {
    /// Where the song is now, worked out without asking the player.
    pub fn position_now(&self) -> i64 {
        self.position_at(rt::elapsed_ms())
    }

    pub fn position_at(&self, now_ms: i64) -> i64 {
        let moved = if self.is_playing { (now_ms - self.position_at_ms).max(0) } else { 0 };
        let position = self.position_ms + moved;
        if self.duration_ms > 0 { position.min(self.duration_ms) } else { position }
    }
}
