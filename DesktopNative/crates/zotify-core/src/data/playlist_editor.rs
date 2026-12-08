//! Creates and changes playlists. Every change is saved straight to Navidrome, then
//! [PlaylistEditor::changes] tells open screens to reload what they show.

use std::rc::Rc;

use crate::data::error::AppError;
use crate::data::repository::MusicRepository;
use crate::flow::Events;

/// The name of the songs kept on the phone (Library's Downloads). No playlist can have it.
pub const DOWNLOADS_NAME: &str = "Downloads";

/// Whether [name] is "Downloads" (any capitals, spaces around it ignored).
pub fn is_reserved_playlist_name(name: &str) -> bool {
    name.trim().to_lowercase() == DOWNLOADS_NAME.to_lowercase()
}

pub struct PlaylistEditor {
    repository: Rc<MusicRepository>,
    /// Fires after any playlist was created, changed or deleted (here or on another device).
    pub changes: Rc<Events<()>>,
    /// Fires after a playlist change made here was saved (for your other devices).
    pub saved: Rc<Events<()>>,
}

type R<T> = Result<T, AppError>;

impl PlaylistEditor {
    pub fn new(repository: Rc<MusicRepository>) -> Rc<Self> {
        Rc::new(PlaylistEditor { repository, changes: Events::new(), saved: Events::new() })
    }

    /// Playlists were changed on another device (already saved on the server): screens reload.
    pub fn changed_elsewhere(&self) {
        self.changes.emit(());
    }

    fn done(&self) {
        self.changes.emit(());
        self.saved.emit(());
    }

    /// A new playlist named [name], with [song_ids] in it (if any).
    pub async fn create(&self, name: &str, song_ids: &[String]) -> R<()> {
        if is_reserved_playlist_name(name) {
            return Err(AppError::ReservedName);
        }
        self.repository.create_playlist(name, song_ids).await?;
        self.done();
        Ok(())
    }

    /// Adds [song_id] to the end of the playlist, unless it's in there already (then false).
    pub async fn add(&self, playlist_id: &str, song_id: &str) -> R<bool> {
        let current = self.repository.playlist(playlist_id).await?;
        if current.songs.iter().any(|s| s.id == song_id) {
            return Ok(false);
        }
        self.repository.add_to_playlist(playlist_id, &[song_id.to_string()]).await?;
        self.done();
        Ok(true)
    }

    /// Removes the song at [index] (its position in the playlist).
    pub async fn remove(&self, playlist_id: &str, index: i32) -> R<()> {
        self.repository.remove_from_playlist(playlist_id, index).await?;
        self.done();
        Ok(())
    }

    pub async fn rename(&self, playlist_id: &str, name: &str) -> R<()> {
        if is_reserved_playlist_name(name) {
            return Err(AppError::ReservedName);
        }
        self.repository.rename_playlist(playlist_id, name).await?;
        self.done();
        Ok(())
    }

    pub async fn delete(&self, playlist_id: &str) -> R<()> {
        self.repository.delete_playlist(playlist_id).await?;
        self.done();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn reserved_names() {
        assert!(super::is_reserved_playlist_name(" downloads "));
        assert!(super::is_reserved_playlist_name("DOWNLOADS"));
        assert!(!super::is_reserved_playlist_name("Downloads 2"));
    }
}
