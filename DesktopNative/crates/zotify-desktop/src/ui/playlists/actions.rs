//! Everything you can do to playlists from any page (PlaylistActions.kt): create, add a song,
//! remove a song, rename, delete. Each change goes to Navidrome; a short message says how it
//! went.

use std::cell::RefCell;
use std::future::Future;
use std::rc::Rc;

use zotify_core::data::error::AppError;
use zotify_core::data::models::{Playlist, Song};
use zotify_core::data::playlist_editor::{PlaylistEditor, is_reserved_playlist_name};
use zotify_core::data::repository::MusicRepository;
use zrt::flow::StateFlow;
use zrt::rt::{self, Job};
use zui::geom::Point;

use crate::ui::components::toast::ToastMessage;

/// Where a song sits in a playlist, so it can be removed from there.
#[derive(Clone, Debug, PartialEq)]
pub struct PlaylistSpot {
    pub playlist_id: String,
    pub playlist_name: String,
    pub index: i32,
}

/// The menu or dialog that's open, if any.
#[derive(Clone, Debug, PartialEq)]
pub enum PlaylistDialog {
    /// A song's menu: add it to a playlist (or remove it from the one it's in). [at]: where it
    /// was asked for in the window (a right-click, or the ⋯ button), so the menu opens there.
    SongMenu {
        song: Song,
        spot: Option<PlaylistSpot>,
        at: Option<Point>,
    },
    /// A playlist's menu: rename or delete.
    PlaylistMenu {
        id: String,
        name: String,
        at: Option<Point>,
    },
    /// Name a new playlist; [with_song] goes straight into it.
    NewPlaylist {
        with_song: Option<Song>,
    },
    Rename {
        id: String,
        name: String,
    },
    ConfirmDelete {
        id: String,
        name: String,
    },
}

impl PlaylistDialog {
    pub fn is_menu(&self) -> bool {
        matches!(self, PlaylistDialog::SongMenu { .. } | PlaylistDialog::PlaylistMenu { .. })
    }
}

pub struct PlaylistActions {
    editor: Rc<PlaylistEditor>,
    repository: Rc<MusicRepository>,
    toast: Rc<dyn Fn(ToastMessage)>,
    /// A playlist was deleted (so a page showing it can close).
    on_deleted: Rc<dyn Fn(String)>,
    pub dialog: StateFlow<Option<PlaylistDialog>>,
    /// Your playlists, for the "add to playlist" list. None while loading.
    pub playlists: StateFlow<Option<Rc<Vec<Playlist>>>>,
    pub playlists_error: StateFlow<Option<AppError>>,
    /// Why the last change in the open dialog failed.
    pub dialog_error: StateFlow<Option<AppError>>,
    /// A change is being saved (dialogs show a spinner and can't be closed meanwhile).
    pub saving: StateFlow<bool>,
    load_job: RefCell<Option<Job>>,
}

impl PlaylistActions {
    pub fn new(
        editor: Rc<PlaylistEditor>,
        repository: Rc<MusicRepository>,
        toast: Rc<dyn Fn(ToastMessage)>,
        on_deleted: Rc<dyn Fn(String)>,
    ) -> Rc<PlaylistActions> {
        Rc::new(PlaylistActions {
            editor,
            repository,
            toast,
            on_deleted,
            dialog: StateFlow::new(None),
            playlists: StateFlow::new(None),
            playlists_error: StateFlow::new(None),
            dialog_error: StateFlow::new(None),
            saving: StateFlow::new(false),
            load_job: RefCell::new(None),
        })
    }

    pub fn open_song_menu(self: &Rc<Self>, song: Song, spot: Option<PlaylistSpot>, at: Option<Point>) {
        self.show(PlaylistDialog::SongMenu { song, spot, at });
        self.load_playlists();
    }

    pub fn open_playlist_menu(&self, id: String, name: String, at: Option<Point>) {
        self.show(PlaylistDialog::PlaylistMenu { id, name, at });
    }

    pub fn start_new_playlist(&self, with_song: Option<Song>) {
        self.show(PlaylistDialog::NewPlaylist { with_song });
    }

    pub fn start_rename(&self, id: String, name: String) {
        self.show(PlaylistDialog::Rename { id, name });
    }

    pub fn start_delete(&self, id: String, name: String) {
        self.show(PlaylistDialog::ConfirmDelete { id, name });
    }

    pub fn dismiss(&self) {
        if !self.saving.get() {
            self.dialog.set(None);
        }
    }

    /// Closes a song's or playlist's menu. Menus never save, so this works while a save runs.
    pub fn close_menu(&self) {
        if self.dialog.with(|d| d.as_ref().is_some_and(|d| d.is_menu())) {
            self.dialog.set(None);
        }
    }

    fn show(&self, next: PlaylistDialog) {
        self.dialog_error.set(None);
        self.dialog.set(Some(next));
    }

    pub fn load_playlists(self: &Rc<Self>) {
        if let Some(job) = self.load_job.borrow_mut().take() {
            job.cancel();
        }
        self.playlists_error.set(None);
        let this = self.clone();
        let job = rt::spawn(async move {
            match this.repository.playlists().await {
                Ok(list) => this.playlists.set(Some(Rc::new(list))),
                Err(e) => this.playlists_error.set(Some(e)),
            }
        });
        *self.load_job.borrow_mut() = Some(job);
    }

    pub fn add(self: &Rc<Self>, song: Song, playlist: Playlist) {
        self.dialog.set(None);
        let this = self.clone();
        self.save(async move {
            let added = this.editor.add(&playlist.id, &song.id).await?;
            let text = if added { format!("Added to {}", playlist.name) } else { format!("Already in {}", playlist.name) };
            (this.toast)(ToastMessage::new(text, false));
            Ok(())
        });
    }

    pub fn create(self: &Rc<Self>, name: &str, with_song: Option<Song>) {
        let clean = name.trim().to_string();
        if clean.is_empty() {
            return;
        }
        if is_reserved_playlist_name(&clean) {
            self.dialog_error.set(Some(AppError::ReservedName));
            return;
        }
        let this = self.clone();
        self.save(async move {
            let ids: Vec<String> = with_song.iter().map(|s| s.id.clone()).collect();
            this.editor.create(&clean, &ids).await?;
            this.dialog.set(None);
            let text = if with_song.is_some() { format!("Added to {clean}") } else { format!("Created {clean}") };
            (this.toast)(ToastMessage::new(text, false));
            Ok(())
        });
    }

    pub fn remove(self: &Rc<Self>, spot: PlaylistSpot) {
        self.dialog.set(None);
        let this = self.clone();
        self.save(async move {
            this.editor.remove(&spot.playlist_id, spot.index).await?;
            (this.toast)(ToastMessage::new(format!("Removed from {}", spot.playlist_name), false));
            Ok(())
        });
    }

    pub fn rename(self: &Rc<Self>, id: String, name: &str) {
        let clean = name.trim().to_string();
        if clean.is_empty() {
            return;
        }
        if is_reserved_playlist_name(&clean) {
            self.dialog_error.set(Some(AppError::ReservedName));
            return;
        }
        let this = self.clone();
        self.save(async move {
            this.editor.rename(&id, &clean).await?;
            this.dialog.set(None);
            (this.toast)(ToastMessage::new(format!("Renamed to {clean}"), false));
            Ok(())
        });
    }

    pub fn delete(self: &Rc<Self>, id: String, name: String) {
        let this = self.clone();
        self.save(async move {
            this.editor.delete(&id).await?;
            this.dialog.set(None);
            (this.on_deleted)(id);
            (this.toast)(ToastMessage::new(format!("Deleted {name}"), false));
            Ok(())
        });
    }

    /// Runs one change at a time; a failure keeps the dialog open and says why.
    fn save(self: &Rc<Self>, block: impl Future<Output = Result<(), AppError>> + 'static) {
        if self.saving.get() {
            return;
        }
        self.saving.set(true);
        self.dialog_error.set(None);
        let this = self.clone();
        rt::spawn(async move {
            if let Err(e) = block.await {
                // With a dialog open the toast would hide behind it, so the dialog says it.
                if this.dialog.with(|d| d.is_some()) {
                    this.dialog_error.set(Some(e));
                } else {
                    (this.toast)(ToastMessage::error(&e));
                }
            }
            this.saving.set(false);
        });
    }
}
