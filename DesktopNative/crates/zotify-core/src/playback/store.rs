//! Saves the queue and the play position in ~/.local/state/zotify-desktop, so music picks up
//! where it left off. The same files (kotlinx JSON) as the Kotlin app.

use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::data::models::Song;
use crate::dirs;
use crate::playback::source::QueueSource;
use crate::rt::{self, Priority};

/// The queue as saved on disk.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedQueue {
    pub songs: Vec<Song>,
    pub shuffle: bool,
    pub source: QueueSource,
}

fn is_empty(v: &[String]) -> bool {
    v.is_empty()
}

/// Where in the queue you were. Saved often, so it's kept apart from the (bigger) queue.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedPosition {
    pub song_id: String,
    pub index: i32,
    pub position_ms: i64,
    /// Ids of the songs played before this one, oldest first (for "previous").
    #[serde(default, skip_serializing_if = "is_empty")]
    pub history: Vec<String>,
}

#[derive(Clone)]
pub struct QueueStore {
    queue_file: PathBuf,
    position_file: PathBuf,
}

impl QueueStore {
    pub fn new(directory: PathBuf) -> Self {
        QueueStore { queue_file: directory.join("queue.json"), position_file: directory.join("position.json") }
    }

    /// Reads both files on this thread.
    pub fn load_now(&self) -> Option<(SavedQueue, Option<SavedPosition>)> {
        let queue: SavedQueue = serde_json::from_slice(&fs::read(&self.queue_file).ok()?).ok()?;
        let position = fs::read(&self.position_file).ok().and_then(|b| serde_json::from_slice(&b).ok());
        Some((queue, position))
    }

    pub async fn load(&self) -> Option<(SavedQueue, Option<SavedPosition>)> {
        let store = self.clone();
        rt::blocking(Priority::Visible, move || store.load_now()).await
    }

    pub async fn save_queue(&self, queue: SavedQueue) {
        let file = self.queue_file.clone();
        rt::blocking(Priority::Background, move || {
            if let Ok(text) = serde_json::to_vec(&queue) {
                // Not saved this time; the next save tries again.
                let _ = dirs::write_atomic(&file, &text);
            }
        })
        .await
    }

    /// Small enough to write straight away, even on the main thread.
    pub fn save_position(&self, position: &SavedPosition) {
        if let Ok(text) = serde_json::to_vec(position) {
            let _ = dirs::write_atomic(&self.position_file, &text);
        }
    }

    pub fn clear(&self) {
        let _ = fs::remove_file(&self.queue_file);
        let _ = fs::remove_file(&self.position_file);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn position_json_matches_kotlinx() {
        let p = SavedPosition { song_id: "a".into(), index: 2, position_ms: 1500, history: vec![] };
        assert_eq!(serde_json::to_string(&p).unwrap(), r#"{"songId":"a","index":2,"positionMs":1500}"#);
        let q = SavedQueue { songs: vec![], shuffle: false, source: QueueSource::default() };
        assert_eq!(serde_json::to_string(&q).unwrap(), r#"{"songs":[],"shuffle":false,"source":{"type":"list"}}"#);
    }
}
