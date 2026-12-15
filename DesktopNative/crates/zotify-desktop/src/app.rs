//! The app's long-lived parts, made once (AppContainer.kt).

use std::rc::Rc;

use zotify_core::data::api::{self, Api};
use zotify_core::data::error::AppError;
use zotify_core::data::favorites::Favorites;
use zotify_core::data::network;
use zotify_core::data::playlist_editor::PlaylistEditor;
use zotify_core::data::repository::MusicRepository;
use zotify_core::data::session_store::{SessionState, SessionStore};
use zotify_core::data::urls;
use zotify_core::dirs;
use zotify_core::playback::engine::AudioEngine;
use zotify_core::playback::queue::PlaybackQueue;
use zotify_core::playback::store::QueueStore;
use zotify_core::playback::volume::Volume;
use zotify_core::sync::queue_sync::QueueSync;

use crate::audio_rest::AudioRest;
use crate::system::cover_files::CoverFiles;
use crate::ui::components::accent::Accents;
use crate::ui::images::Images;

/// The port the laptop listens on for your phone (Tailscale only).
pub const LINK_PORT: u16 = 47653;

pub struct App {
    pub session: Rc<SessionStore>,
    pub repository: Rc<MusicRepository>,
    pub playlists: Rc<PlaylistEditor>,
    pub favorites: Rc<Favorites>,
    pub engine: Rc<AudioEngine>,
    /// Zotify's own volume, under the system's.
    pub volume: Rc<Volume>,
    pub sync: Rc<QueueSync>,
    pub queue: Rc<PlaybackQueue>,
    /// Lets the audio player go while paused a while.
    pub audio_rest: Rc<AudioRest>,
    pub images: Rc<Images>,
    pub accents: Rc<Accents>,
    pub cover_files: Rc<CoverFiles>,
}

/// Shared playback with your other devices. A build made before the switch from the Kotlin app
/// ("next") leaves it off, so it never touches your shared queue, unless a test gives it a port.
fn sync_settings() -> (bool, u16) {
    let test_port = std::env::var("ZOTIFY_LINK_PORT").ok().and_then(|p| p.parse::<u16>().ok());
    if cfg!(feature = "next") { (test_port.is_some(), test_port.unwrap_or(LINK_PORT)) } else { (true, test_port.unwrap_or(LINK_PORT)) }
}

impl App {
    pub fn new() -> Rc<App> {
        let session = Rc::new(SessionStore::new(env!("ZOTIFY_DEFAULT_SERVER")));
        let agent = api::http_agent();
        let s = session.clone();
        let credentials = move || s.current_credentials();
        let repository = Rc::new(MusicRepository::new(Api::new(agent.clone(), credentials.clone())));
        let playlists = PlaylistEditor::new(repository.clone());
        let favorites = Favorites::new(repository.clone());
        let test_volume = std::env::var("ZOTIFY_TEST_VOLUME").ok().and_then(|v| v.parse::<i32>().ok()).map(|v| v.clamp(0, 100));
        let engine = AudioEngine::new(test_volume);
        let volume = Volume::new(engine.clone(), dirs::state());
        let (enabled, port) = sync_settings();
        let sync = QueueSync::new(repository.clone(), api::CLIENT_NAME, dirs::state(), credentials.clone(), true, port, enabled, |line| {
            println!("Shared playback: {line}")
        });
        let c = credentials.clone();
        let stream_url = move |song_id: &str| c().and_then(|cr| api::sign(&urls::stream(song_id), &cr));
        let c = credentials.clone();
        let playback_error = move |_song_id: &str| {
            c().and_then(|cr| network::network_problem(&cr.host())).unwrap_or_else(|| AppError::Server("This song couldn't be loaded.".to_string()))
        };
        let queue = PlaybackQueue::new(repository.clone(), QueueStore::new(dirs::state()), engine.clone(), stream_url, playback_error, sync.clone());
        let audio_rest = AudioRest::new(queue.clone(), engine.clone());
        let images = Images::new(agent.clone(), credentials.clone());
        let accents = Accents::new(images.clone());
        let cover_files = CoverFiles::new(agent, credentials);
        let app = Rc::new(App { session, repository, playlists, favorites, engine, volume, sync, queue, audio_rest, images, accents, cover_files });
        // The link's sockets check other devices against the login: keep their key current, so
        // after signing out nothing links (DeviceLink.kt reads the login for each connection).
        let link_sync = app.sync.clone();
        app.session.state.subscribe(move |_| {
            link_sync.link().refresh_key();
        });
        app.share_library();
        app
    }

    pub fn signed_in(&self) -> bool {
        matches!(self.session.state.get(), SessionState::LoggedIn(_))
    }

    /// Likes and playlists changed here reach your other devices at once, and theirs reach this one.
    fn share_library(&self) {
        let sync = self.sync.clone();
        self.favorites.saved.subscribe(move |(song, liked)| sync.library_changed(true, false, Some(song.clone()), *liked));
        let sync = self.sync.clone();
        self.playlists.saved.subscribe(move |_| sync.library_changed(false, true, None, false));
        let favorites = self.favorites.clone();
        let playlists = self.playlists.clone();
        self.sync.set_on_library_changed(move |change| {
            if change.likes {
                favorites.changed_elsewhere(change.song.as_deref(), change.liked);
            }
            if change.playlists {
                playlists.changed_elsewhere();
            }
        });
    }
}
