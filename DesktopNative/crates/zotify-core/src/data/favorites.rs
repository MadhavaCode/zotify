//! Your liked songs ("starred" in Navidrome), shared by every screen: the heart in the player,
//! the song menu and the Liked Songs page. A tap shows at once; if the server says no, it
//! flips back and the error is reported.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

use crate::data::error::AppError;
use crate::data::repository::MusicRepository;
use crate::flow::{Events, StateFlow};
use crate::rt::{self, Job, JobExt};

pub struct Favorites {
    repository: Rc<MusicRepository>,
    /// Ids of the liked songs.
    pub ids: StateFlow<Rc<HashSet<String>>>,
    /// A like or unlike was saved (so the Liked Songs page can reload).
    pub changes: Rc<Events<()>>,
    /// A like (true) or unlike made here was saved: the song and whether it's liked (for your
    /// other devices).
    pub saved: Rc<Events<(String, bool)>>,
    pub errors: Rc<Events<AppError>>,
    load_job: RefCell<Option<Job>>,
    /// The liked songs have come from the server at least once (the app may have opened offline).
    loaded: Cell<bool>,
}

impl Favorites {
    pub fn new(repository: Rc<MusicRepository>) -> Rc<Self> {
        Rc::new(Favorites {
            repository,
            ids: StateFlow::new(Rc::new(HashSet::new())),
            changes: Events::new(),
            saved: Events::new(),
            errors: Events::new(),
            load_job: RefCell::new(None),
            loaded: Cell::new(false),
        })
    }

    /// Fetches the liked songs from the server (when the app opens). Quietly keeps the old set
    /// on failure.
    pub fn refresh(self: &Rc<Self>) {
        self.load_job.cancel();
        let me = self.clone();
        let job = rt::spawn(async move {
            if let Ok(songs) = me.repository.liked_songs().await {
                me.ids.set(Rc::new(songs.into_iter().map(|s| s.id).collect()));
                me.loaded.set(true);
            }
            // On failure the hearts show as they were; the next refresh tries again.
        });
        *self.load_job.borrow_mut() = Some(job);
    }

    /// Fetches them if they never arrived (the app opened with no connection).
    pub fn refresh_if_needed(self: &Rc<Self>) {
        if !self.loaded.get() && !self.load_job.is_active() {
            self.refresh();
        }
    }

    /// The Liked Songs page just fetched the full list: the hearts follow it.
    pub fn loaded_from_server(&self, song_ids: impl IntoIterator<Item = String>) {
        if self.load_job.is_active() {
            return;
        }
        self.ids.set(Rc::new(song_ids.into_iter().collect()));
        self.loaded.set(true);
    }

    pub fn is_liked(&self, song_id: &str) -> bool {
        self.ids.with(|ids| ids.contains(song_id))
    }

    fn with_changed(&self, song_id: &str, liked: bool) {
        self.ids.update(|ids| {
            let mut next = (**ids).clone();
            if liked {
                next.insert(song_id.to_string());
            } else {
                next.remove(song_id);
            }
            Rc::new(next)
        });
    }

    /// Like or unlike [song_id]. Returns whether it's now liked.
    pub fn toggle(self: &Rc<Self>, song_id: &str) -> bool {
        let like = !self.is_liked(song_id);
        // Any refresh still running would bring back the old answer.
        self.load_job.cancel();
        self.with_changed(song_id, like);
        let me = self.clone();
        let id = song_id.to_string();
        rt::spawn(async move {
            let result = if like { me.repository.like(&id).await } else { me.repository.unlike(&id).await };
            match result {
                Ok(()) => {
                    me.changes.emit(());
                    me.saved.emit((id, like));
                }
                Err(error) => {
                    me.with_changed(&id, !like);
                    me.errors.emit(error);
                }
            }
        });
        like
    }

    /// Likes changed on another device (already saved on the server). [song_id]: a single like
    /// or unlike, shown at once; otherwise all of them are fetched again.
    pub fn changed_elsewhere(self: &Rc<Self>, song_id: Option<&str>, liked: bool) {
        if let Some(id) = song_id {
            self.with_changed(id, liked);
            self.changes.emit(());
            return;
        }
        self.load_job.cancel();
        let me = self.clone();
        let job = rt::spawn(async move {
            if let Ok(songs) = me.repository.liked_songs().await {
                me.ids.set(Rc::new(songs.into_iter().map(|s| s.id).collect()));
                me.loaded.set(true);
                me.changes.emit(());
            }
        });
        *self.load_job.borrow_mut() = Some(job);
    }

    /// Forgets everything (signing out).
    pub fn clear(&self) {
        self.load_job.cancel();
        self.loaded.set(false);
        self.ids.set(Rc::new(HashSet::new()));
    }
}
