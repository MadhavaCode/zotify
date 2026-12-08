//! An album, playlist, artist or genre page (CollectionViewModel.kt): its songs, with Play and
//! Shuffle. Albums, playlists and artists are queued in full; a genre can be huge, so it loads
//! page by page and plays like the library (fed in batches, shuffled across the whole genre).

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use zotify_core::data::error::AppError;
use zotify_core::data::favorites::Favorites;
use zotify_core::data::models::{Album, Song};
use zotify_core::data::playlist_editor::PlaylistEditor;
use zotify_core::data::repository::MusicRepository;
use zotify_core::playback::queue::PlaybackQueue;
use zotify_core::playback::source::QueueSource;
use zrt::flow::{StateFlow, Subscription};
use zrt::rt::{self, Job};

use crate::ui::components::rows::{song_count, total_duration};
use crate::ui::navigation::Route;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CollectionKind {
    Album,
    Playlist,
    Artist,
    Genre,
    Liked,
}

impl CollectionKind {
    pub fn label(self) -> &'static str {
        match self {
            CollectionKind::Album => "Album",
            CollectionKind::Playlist | CollectionKind::Liked => "Playlist",
            CollectionKind::Artist => "Artist",
            CollectionKind::Genre => "Genre",
        }
    }
}

/// The top of a collection page.
#[derive(Clone, Debug, PartialEq)]
pub struct CollectionHeader {
    pub kind: CollectionKind,
    pub title: String,
    pub cover_art_id: Option<String>,
    /// Changes when the cover does (playlists).
    pub cover_version: Option<String>,
    /// The album's artist, clickable when [artist_id] is known.
    pub artist_name: Option<String>,
    pub artist_id: Option<String>,
    /// e.g. "Album · 2014 · 12 songs, 45 min".
    pub details: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CollectionUiState {
    pub header: Option<CollectionHeader>,
    pub songs: Rc<Vec<Song>>,
    /// An artist's albums.
    pub albums: Rc<Vec<Album>>,
    pub loading: bool,
    pub error: Option<AppError>,
    pub loading_more: bool,
    pub end_reached: bool,
    pub page_failed: bool,
}

impl Default for CollectionUiState {
    fn default() -> Self {
        CollectionUiState {
            header: None,
            songs: Rc::new(Vec::new()),
            albums: Rc::new(Vec::new()),
            loading: true,
            error: None,
            loading_more: false,
            end_reached: true,
            page_failed: false,
        }
    }
}

const GENRE_PAGE: i32 = 100;

pub struct CollectionViewModel {
    route: Route,
    repository: Rc<MusicRepository>,
    queue: Rc<PlaybackQueue>,
    favorites: Rc<Favorites>,
    show_error: Rc<dyn Fn(AppError)>,
    pub state: StateFlow<CollectionUiState>,
    genre: Option<String>,
    /// Names this page's list in the play queue, so the page knows when it's the one playing.
    list_key: Option<String>,
    job: RefCell<Option<Job>>,
    subscription: RefCell<Option<Subscription>>,
}

impl CollectionViewModel {
    pub fn new(
        route: Route,
        repository: Rc<MusicRepository>,
        queue: Rc<PlaybackQueue>,
        editor: &Rc<PlaylistEditor>,
        favorites: Rc<Favorites>,
        show_error: Rc<dyn Fn(AppError)>,
    ) -> Rc<CollectionViewModel> {
        let genre = match &route {
            Route::Genre { name, .. } => Some(name.clone()),
            _ => None,
        };
        let list_key = match &route {
            Route::Album(id) => Some(format!("album:{id}")),
            Route::Playlist(id) => Some(format!("playlist:{id}")),
            Route::Artist(id) => Some(format!("artist:{id}")),
            Route::Liked => Some("liked".to_string()),
            _ => None,
        };
        let vm = Rc::new(CollectionViewModel {
            route: route.clone(),
            repository,
            queue,
            favorites: favorites.clone(),
            show_error,
            state: StateFlow::new(CollectionUiState::default()),
            genre,
            list_key,
            job: RefCell::new(None),
            subscription: RefCell::new(None),
        });
        vm.load(false);
        // A playlist page shows the playlist as it is on the server after every change.
        if matches!(route, Route::Playlist(_)) {
            let weak = Rc::downgrade(&vm);
            let sub = editor.changes.subscribe_scoped(move |_| {
                if let Some(vm) = weak.upgrade() {
                    vm.load(true);
                }
            });
            *vm.subscription.borrow_mut() = Some(sub);
        }
        // Liked Songs follows every like and unlike, wherever it was made.
        if route == Route::Liked {
            let weak = Rc::downgrade(&vm);
            let sub = favorites.changes.subscribe_scoped(move |_| {
                if let Some(vm) = weak.upgrade() {
                    vm.load(true);
                }
            });
            *vm.subscription.borrow_mut() = Some(sub);
        }
        vm
    }

    fn update(&self, f: impl FnOnce(&mut CollectionUiState)) {
        let mut s = self.state.get();
        f(&mut s);
        self.state.set(s);
    }

    pub fn retry(self: &Rc<Self>) {
        self.update(|s| {
            s.error = None;
            s.loading = true;
        });
        self.load(false);
    }

    /// A song was clicked: play the collection from there (shuffle stays as it is).
    pub fn play(&self, index: usize) {
        let songs = self.state.get().songs;
        match &self.genre {
            Some(genre) => self.queue.play_library(Some(genre.clone()), &songs, index as i32, None),
            None => self.queue.play_list(&songs, index as i32, None, self.list_key.clone()),
        }
    }

    /// Play from the first song, in order.
    pub fn play_all(&self) {
        let songs = self.state.get().songs;
        if songs.is_empty() {
            return;
        }
        match &self.genre {
            Some(genre) => self.queue.play_library(Some(genre.clone()), &songs, 0, Some(false)),
            None => self.queue.play_list(&songs, 0, Some(false), self.list_key.clone()),
        }
    }

    /// Shuffle the whole collection (for a genre, every song in it, not just those loaded).
    pub fn shuffle_all(&self) {
        let songs = self.state.get().songs;
        if songs.is_empty() {
            return;
        }
        match &self.genre {
            Some(genre) => self.queue.shuffle_library(Some(genre.clone())),
            None => self.queue.play_list(&songs, -1, Some(true), self.list_key.clone()),
        }
    }

    /// Whether the play queue is this page's list (or, for a genre, this genre).
    pub fn is_queued(&self, source: &QueueSource) -> bool {
        match source {
            QueueSource::WholeList { key } => self.list_key.is_some() && key == &self.list_key,
            QueueSource::Library { genre, .. } => self.genre.is_some() && genre == &self.genre,
        }
    }

    /// The shuffle button, like the one on Home. On: back to this list in order, carrying on
    /// from the song that's playing. Off: shuffle this list (keeping the current song if it's
    /// already playing).
    pub fn toggle_shuffle(&self, is_on: bool, source: &QueueSource, now_playing_id: Option<&str>) {
        let songs = self.state.get().songs;
        if is_on {
            let index = songs.iter().position(|s| Some(s.id.as_str()) == now_playing_id);
            self.queue.set_shuffle(false, index.map(|i| i as i32 + 1).unwrap_or(0));
        } else if now_playing_id.is_some() && self.is_queued(source) {
            self.queue.set_shuffle(true, 0);
        } else {
            self.shuffle_all();
        }
    }

    /// Genre pages load more songs as you scroll.
    pub fn load_more(self: &Rc<Self>) {
        let s = self.state.get();
        let Some(genre) = self.genre.clone() else {
            return;
        };
        if s.loading || s.loading_more || s.end_reached || s.page_failed || self.job.borrow().as_ref().is_some_and(|j| j.is_active()) {
            return;
        }
        self.update(|s| s.loading_more = true);
        let this = self.clone();
        let offset = s.songs.len() as i32;
        let job = rt::spawn(async move {
            match this.repository.songs_by_genre(&genre, offset, GENRE_PAGE).await {
                Ok(page) => {
                    let end = (page.len() as i32) < GENRE_PAGE;
                    this.update(|s| {
                        let mut seen = HashSet::new();
                        s.songs = Rc::new(s.songs.iter().chain(page.iter()).filter(|x| seen.insert(x.id.clone())).cloned().collect());
                        s.loading_more = false;
                        s.end_reached = end;
                    });
                }
                Err(e) => {
                    (this.show_error)(e);
                    this.update(|s| {
                        s.loading_more = false;
                        s.page_failed = true;
                    });
                }
            }
        });
        *self.job.borrow_mut() = Some(job);
    }

    /// [quiet]: refreshing what's already shown; a failure quietly keeps it.
    fn load(self: &Rc<Self>, quiet: bool) {
        if let Some(job) = self.job.borrow_mut().take() {
            job.cancel();
        }
        let this = self.clone();
        let job = rt::spawn(async move {
            let result = this.fetch().await;
            match result {
                Ok(state) => this.state.set(state),
                Err(e) => {
                    if quiet && this.state.with(|s| s.header.is_some()) {
                        // Keep showing what's there. (E.g. the playlist was just deleted and
                        // this page is closing; the change itself reports its own errors.)
                    } else {
                        this.update(|s| {
                            s.loading = false;
                            s.error = Some(e);
                        });
                    }
                }
            }
        });
        *self.job.borrow_mut() = Some(job);
    }

    async fn fetch(&self) -> Result<CollectionUiState, AppError> {
        let loaded = |header: CollectionHeader, songs: Vec<Song>| CollectionUiState {
            header: Some(header),
            songs: Rc::new(songs),
            loading: false,
            ..CollectionUiState::default()
        };
        Ok(match &self.route {
            Route::Album(id) => {
                let details = self.repository.album(id).await?;
                let album = details.album;
                let seconds = if album.duration_seconds > 0 { album.duration_seconds } else { details.songs.iter().map(|s| s.duration_seconds).sum() };
                let header = CollectionHeader {
                    kind: CollectionKind::Album,
                    title: album.name.clone(),
                    cover_art_id: album.cover_art_id.clone(),
                    cover_version: None,
                    artist_name: Some(album.artist.clone()),
                    artist_id: album.artist_id.clone().filter(|a| !a.trim().is_empty()),
                    details: details_line(CollectionKind::Album.label(), album.year.map(|y| y.to_string()), details.songs.len(), seconds),
                };
                loaded(header, details.songs)
            }
            Route::Playlist(id) => {
                let details = self.repository.playlist(id).await?;
                let playlist = details.playlist;
                let seconds = if playlist.duration_seconds > 0 { playlist.duration_seconds } else { details.songs.iter().map(|s| s.duration_seconds).sum() };
                let header = CollectionHeader {
                    kind: CollectionKind::Playlist,
                    title: playlist.name.clone(),
                    cover_art_id: playlist.cover_art_id.clone(),
                    cover_version: playlist.changed.clone(),
                    artist_name: None,
                    artist_id: None,
                    details: details_line(CollectionKind::Playlist.label(), None, details.songs.len(), seconds),
                };
                loaded(header, details.songs)
            }
            Route::Artist(id) => {
                let details = self.repository.artist(id).await?;
                let albums = details.albums.len();
                let header = CollectionHeader {
                    kind: CollectionKind::Artist,
                    title: details.artist.name.clone(),
                    cover_art_id: details.artist.cover_art_id.clone(),
                    cover_version: None,
                    artist_name: None,
                    artist_id: None,
                    details: [
                        CollectionKind::Artist.label().to_string(),
                        if albums == 1 { "1 album".to_string() } else { format!("{albums} albums") },
                        song_count(details.songs.len() as i32),
                    ]
                    .join(" · "),
                };
                let mut state = loaded(header, details.songs);
                state.albums = Rc::new(details.albums);
                state
            }
            Route::Genre { name, song_count: count } => {
                let page = self.repository.songs_by_genre(name, 0, GENRE_PAGE).await?;
                let end = (page.len() as i32) < GENRE_PAGE;
                let header = CollectionHeader {
                    kind: CollectionKind::Genre,
                    title: name.clone(),
                    cover_art_id: None,
                    cover_version: None,
                    artist_name: None,
                    artist_id: None,
                    details: [CollectionKind::Genre.label().to_string(), song_count(*count)].join(" · "),
                };
                let mut state = loaded(header, page);
                state.end_reached = end;
                state
            }
            Route::Liked => {
                let songs = self.repository.liked_songs().await?;
                self.favorites.loaded_from_server(songs.iter().map(|s| s.id.clone()));
                let seconds = songs.iter().map(|s| s.duration_seconds).sum();
                let header = CollectionHeader {
                    kind: CollectionKind::Liked,
                    title: "Liked Songs".to_string(),
                    cover_art_id: None,
                    cover_version: None,
                    artist_name: None,
                    artist_id: None,
                    details: details_line(CollectionKind::Liked.label(), None, songs.len(), seconds),
                };
                loaded(header, songs)
            }
            Route::Home | Route::Library => CollectionUiState { loading: false, ..CollectionUiState::default() },
        })
    }
}

fn details_line(kind: &str, year: Option<String>, songs: usize, seconds: i32) -> String {
    let length: Vec<String> = [Some(song_count(songs as i32)), total_duration(seconds)].into_iter().flatten().collect();
    let length = length.join(", ");
    [Some(kind.to_string()), year, Some(length)].into_iter().flatten().collect::<Vec<_>>().join(" · ")
}
