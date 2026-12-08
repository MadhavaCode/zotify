//! What Home showed last, kept on disk (~/.local/state/zotify-desktop/home.json) so the next
//! window opens with Home already in place: its album rows, the first page of songs and the
//! library's size. The server's fresh answers replace it a moment later (rows that changed
//! glide). Only for the account that saved it.

use std::path::PathBuf;
use std::rc::Rc;

use serde::{Deserialize, Serialize};
use zotify_core::data::models::{Album, Song};
use zotify_core::dirs;
use zrt::rt::{self, Priority};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SavedShelf {
    pub kind: String,
    pub albums: Vec<Album>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HomeSnapshot {
    /// Whose Home this is ("username@server").
    pub account: String,
    pub shelves: Vec<SavedShelf>,
    /// The first page of the library's songs.
    pub songs: Vec<Song>,
    pub end_reached: bool,
    pub library_size: Option<i32>,
}

/// The newest snapshot is saved this long after the last change (a start brings a few at once).
pub const SAVE_DELAY_MS: i64 = 800;

fn file() -> PathBuf {
    dirs::state().join("home.json")
}

/// The snapshot [account] saved, if there is one and it reads.
pub fn load(account: &str) -> Option<HomeSnapshot> {
    let bytes = std::fs::read(file()).ok()?;
    let snapshot: HomeSnapshot = serde_json::from_slice(&bytes).ok()?;
    (snapshot.account == account && !snapshot.songs.is_empty()).then_some(snapshot)
}

/// Saves [snapshot] off the window's thread.
pub fn save(snapshot: Rc<HomeSnapshot>) {
    let Ok(bytes) = serde_json::to_vec(&*snapshot) else { return };
    rt::run_in_background(Priority::Background, move || {
        let _ = dirs::write_atomic(&file(), &bytes);
    });
}

/// Signing out takes your Home off the disk with you.
pub fn forget() {
    let _ = std::fs::remove_file(file());
}

pub fn account_of(username: &str, server_url: &str) -> String {
    format!("{username}@{server_url}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips() {
        let snapshot = HomeSnapshot {
            account: account_of("me", "http://server"),
            shelves: vec![SavedShelf {
                kind: "recent".into(),
                albums: vec![Album {
                    id: "a1".into(),
                    name: "Album".into(),
                    artist: "Artist".into(),
                    artist_id: None,
                    cover_art_id: Some("al-a1".into()),
                    song_count: 3,
                    duration_seconds: 600,
                    year: Some(2020),
                }],
            }],
            songs: vec![],
            end_reached: false,
            library_size: Some(4126),
        };
        let json = serde_json::to_vec(&snapshot).unwrap();
        let back: HomeSnapshot = serde_json::from_slice(&json).unwrap();
        assert_eq!(back, snapshot);
        // Missing fields (an older or partial file) read as empty.
        let partial: HomeSnapshot = serde_json::from_slice(br#"{"account":"x"}"#).unwrap();
        assert!(partial.shelves.is_empty() && partial.library_size.is_none());
    }
}
