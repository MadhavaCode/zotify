//! All server calls. Every failure comes out as an [AppError].

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::task::Poll;

use crate::data::api::{Api, Params};
use crate::data::credentials::Credentials;
use crate::data::error::AppError;
use crate::data::models::*;
use crate::rt::Priority;

/// What an artist page shows.
#[derive(Clone)]
pub struct ArtistDetails {
    pub artist: Artist,
    pub albums: Vec<Album>,
    pub songs: Vec<Song>,
}

/// What an album page shows.
#[derive(Clone)]
pub struct AlbumDetails {
    pub album: Album,
    pub songs: Vec<Song>,
}

/// What a playlist page shows.
#[derive(Clone)]
pub struct PlaylistDetails {
    pub playlist: Playlist,
    pub songs: Vec<Song>,
}

/// The songs each playlist really holds, as of when it last changed.
#[derive(Clone)]
struct PlayableCount {
    changed: Option<String>,
    song_count: i32,
    duration_seconds: i32,
}

pub struct MusicRepository {
    api: Api,
    playable_counts: RefCell<HashMap<String, PlayableCount>>,
}

type R<T> = Result<T, AppError>;

fn not_found() -> AppError {
    AppError::Server("Not found on the server.".into())
}

fn songs(list: Option<SongListDto>) -> Vec<Song> {
    list.map(|l| l.song.iter().map(SongDto::to_song).collect()).unwrap_or_default()
}

impl MusicRepository {
    pub fn new(api: Api) -> Self {
        MusicRepository { api, playable_counts: RefCell::new(HashMap::new()) }
    }

    pub fn api(&self) -> &Api {
        &self.api
    }

    async fn get(&self, call: &'static str, params: Params) -> R<SubsonicResponse> {
        self.api.get(call, params, None, Priority::Visible).await
    }

    async fn get_background(&self, call: &'static str, params: Params) -> R<SubsonicResponse> {
        self.api.get(call, params, None, Priority::Background).await
    }

    /// Checks a login before it is saved.
    pub async fn check_login(&self, credentials: Credentials) -> R<()> {
        self.api.get("ping", Vec::new(), Some(credentials), Priority::Visible).await.map(|_| ())
    }

    /// Up to [count] random songs (500 is the server's maximum per call), picked by the server
    /// from the whole library, or from one [genre].
    pub async fn random_songs(&self, count: i32, genre: Option<&str>) -> R<Vec<Song>> {
        let mut params: Params = vec![("size", count.to_string())];
        if let Some(genre) = genre {
            params.push(("genre", genre.to_string()));
        }
        Ok(songs(self.get("getRandomSongs", params).await?.random_songs))
    }

    /// One page of the library, or of search results when [query] isn't blank.
    pub async fn songs(&self, query: &str, offset: i32, count: i32) -> R<Vec<Song>> {
        Ok(songs(self.get("search3", search_params(query.trim(), count, offset)).await?.search_result3))
    }

    /// How many songs the library lists right now (the same songs as Home's "All songs").
    ///
    /// The server's scan status gives a count, but it can be off (it's updated by scans, and
    /// counts files missing from disk), so it's only the first guess: one-song pages then find
    /// exactly where the list ends, a binary search of about a dozen tiny requests.
    pub async fn library_size(&self) -> R<i32> {
        let mut listed = 0; // Every position below this has a song.
        let guess = self.get("getScanStatus", Vec::new()).await?.scan_status.and_then(|s| s.count);
        // The first empty position, if the guess is right.
        let mut end: i32 = guess.map(|c| (c as i32).max(1)).unwrap_or(1_000);
        while self.has_song_at(end).await? {
            listed = end + 1;
            end = end.saturating_mul(2);
        }
        while listed < end {
            let middle = (listed + end) / 2;
            if self.has_song_at(middle).await? {
                listed = middle + 1;
            } else {
                end = middle;
            }
        }
        Ok(listed)
    }

    async fn has_song_at(&self, position: i32) -> R<bool> {
        let response = self.get("search3", search_params("", 1, position)).await?;
        Ok(response.search_result3.is_some_and(|r| !r.song.is_empty()))
    }

    /// One page of a genre's songs.
    pub async fn songs_by_genre(&self, genre: &str, offset: i32, count: i32) -> R<Vec<Song>> {
        let params: Params = vec![("genre", genre.to_string()), ("count", count.to_string()), ("offset", offset.to_string())];
        Ok(songs(self.get("getSongsByGenre", params).await?.songs_by_genre))
    }

    /// Your playlists. Their song counts and lengths are the server's list's, put right where a
    /// playlist has been read in full (see [check_playlist_counts]).
    pub async fn playlists(&self) -> R<Vec<Playlist>> {
        let response = self.get("getPlaylists", Vec::new()).await?;
        let mut list: Vec<Playlist> =
            response.playlists.map(|p| p.playlist.iter().map(|dto| self.with_playable_count(dto.to_playlist())).collect()).unwrap_or_default();
        list.sort_by_key(|p| p.name.to_lowercase());
        Ok(list)
    }

    pub async fn playlist(&self, id: &str) -> R<PlaylistDetails> {
        let dto = self.get("getPlaylist", vec![("id", id.to_string())]).await?.playlist.ok_or_else(not_found)?;
        let songs: Vec<Song> = dto.entry.iter().map(SongDto::to_song).collect();
        self.playable_counts.borrow_mut().insert(
            dto.id.clone(),
            PlayableCount { changed: dto.changed.clone(), song_count: songs.len() as i32, duration_seconds: songs.iter().map(|s| s.duration_seconds).sum() },
        );
        Ok(PlaylistDetails { playlist: self.with_playable_count(dto.to_playlist()), songs })
    }

    /// Navidrome's list of playlists still counts songs whose file is gone from the server
    /// ("missing"), while the playlist itself leaves them out: e.g. 30 songs in Library, 29
    /// inside. This reads each playlist not read yet (one at a time, gently) so every count is
    /// the songs you can actually play. Returns [list] put right, or None if nothing needed it.
    pub async fn check_playlist_counts(&self, list: &[Playlist]) -> Option<Vec<Playlist>> {
        let mut corrected = false;
        let mut checked = Vec::with_capacity(list.len());
        for playlist in list {
            let known = self.playable_counts.borrow().get(&playlist.id).cloned();
            if (known.is_none() || known.as_ref().is_some_and(|k| k.changed != playlist.changed)) && self.playlist(&playlist.id).await.is_err() {
                // Keep the server's number; it's tried again next time.
                checked.push(playlist.clone());
                continue;
            }
            let fixed = self.with_playable_count(playlist.clone());
            if fixed.song_count != playlist.song_count || fixed.duration_seconds != playlist.duration_seconds {
                corrected = true;
            }
            checked.push(fixed);
        }
        corrected.then_some(checked)
    }

    fn with_playable_count(&self, playlist: Playlist) -> Playlist {
        let counts = self.playable_counts.borrow();
        match counts.get(&playlist.id).filter(|k| k.changed == playlist.changed) {
            Some(known) => Playlist { song_count: known.song_count, duration_seconds: known.duration_seconds, ..playlist },
            None => playlist,
        }
    }

    /// Makes a playlist on the server, optionally with songs in it already.
    pub async fn create_playlist(&self, name: &str, song_ids: &[String]) -> R<Option<Playlist>> {
        let mut params: Params = vec![("name", name.to_string())];
        for id in song_ids {
            params.push(("songId", id.clone()));
        }
        Ok(self.get("createPlaylist", params).await?.playlist.map(|p| p.to_playlist()))
    }

    pub async fn rename_playlist(&self, id: &str, name: &str) -> R<()> {
        let params: Params = vec![("playlistId", id.to_string()), ("name", name.to_string())];
        self.get("updatePlaylist", params).await.map(|_| ())
    }

    pub async fn add_to_playlist(&self, id: &str, song_ids: &[String]) -> R<()> {
        let mut params: Params = vec![("playlistId", id.to_string())];
        for song in song_ids {
            params.push(("songIdToAdd", song.clone()));
        }
        self.get("updatePlaylist", params).await.map(|_| ())
    }

    /// Removes the song at [index] (its position in the playlist, from 0).
    pub async fn remove_from_playlist(&self, id: &str, index: i32) -> R<()> {
        let params: Params = vec![("playlistId", id.to_string()), ("songIndexToRemove", index.to_string())];
        self.get("updatePlaylist", params).await.map(|_| ())
    }

    pub async fn delete_playlist(&self, id: &str) -> R<()> {
        self.get("deletePlaylist", vec![("id", id.to_string())]).await.map(|_| ())
    }

    /// Reports a play to Navidrome: [submission] false means "playing now", true means it was
    /// listened to (counts as a play). [started_at_ms] is when it started, in ms since 1970.
    pub async fn scrobble(&self, song_id: &str, submission: bool, started_at_ms: i64) -> R<()> {
        let params: Params = vec![("id", song_id.to_string()), ("submission", submission.to_string()), ("time", started_at_ms.to_string())];
        self.get_background("scrobble", params).await.map(|_| ())
    }

    // Shared playback between your devices (see QueueSync).

    /// The play queue saved on the server, or None if there isn't one.
    pub async fn server_queue(&self) -> R<Option<ServerQueue>> {
        let queue = self.get_background("getPlayQueueByIndex", Vec::new()).await?.play_queue_by_index;
        Ok(queue.filter(|q| !q.entry.is_empty()).map(|q| ServerQueue {
            songs: q.entry.iter().map(SongDto::to_song).collect(),
            current_index: q.current_index.unwrap_or(0),
            position_ms: q.position.unwrap_or(0),
        }))
    }

    pub async fn save_server_queue(&self, song_ids: &[String], current_index: i32, position_ms: i64) -> R<()> {
        let mut fields: Params = Vec::with_capacity(song_ids.len() + 2);
        for id in song_ids {
            fields.push(("id", id.clone()));
        }
        fields.push(("currentIndex", current_index.to_string()));
        fields.push(("position", position_ms.to_string()));
        self.api.post("savePlayQueueByIndex", fields, Priority::Background).await.map(|_| ())
    }

    pub async fn bookmarks(&self) -> R<Vec<Bookmark>> {
        let response = self.get_background("getBookmarks", Vec::new()).await?;
        Ok(response
            .bookmarks
            .map(|b| {
                b.bookmark
                    .iter()
                    .filter_map(|mark| {
                        mark.entry.as_ref().map(|entry| Bookmark {
                            song_id: entry.id.clone(),
                            position_ms: mark.position.unwrap_or(0),
                            comment: mark.comment.clone().unwrap_or_default(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default())
    }

    pub async fn save_bookmark(&self, song_id: &str, position_ms: i64, comment: &str) -> R<()> {
        let fields: Params = vec![("id", song_id.to_string()), ("position", position_ms.to_string()), ("comment", comment.to_string())];
        self.api.post("createBookmark", fields, Priority::Background).await.map(|_| ())
    }

    pub async fn delete_bookmark(&self, song_id: &str) -> R<()> {
        self.get_background("deleteBookmark", vec![("id", song_id.to_string())]).await.map(|_| ())
    }

    pub async fn now_playing(&self) -> R<Vec<PlayerNow>> {
        let response = self.get_background("getNowPlaying", Vec::new()).await?;
        Ok(response
            .now_playing
            .map(|n| {
                n.entry
                    .iter()
                    .map(|e| PlayerNow {
                        player: e.player_name.clone().unwrap_or_default(),
                        song_id: e.id.clone(),
                        state: e.state.clone(),
                        position_ms: e.position_ms,
                    })
                    .collect()
            })
            .unwrap_or_default())
    }

    /// Tells the server this player's [state] ("playing", "paused", "stopped"); never counts a play.
    pub async fn report_playback(&self, song_id: &str, position_ms: i64, state: &str) -> R<()> {
        let params: Params = vec![
            ("mediaId", song_id.to_string()),
            ("positionMs", position_ms.to_string()),
            ("state", state.to_string()),
            ("mediaType", "song".to_string()),
            ("ignoreScrobble", "true".to_string()),
        ];
        self.get_background("reportPlayback", params).await.map(|_| ())
    }

    /// Your liked songs, most recently liked first.
    pub async fn liked_songs(&self) -> R<Vec<Song>> {
        let response = self.get("getStarred2", Vec::new()).await?;
        let mut list = response.starred2.map(|s| s.song).unwrap_or_default();
        // ISO 8601 times sort correctly as text. (A stable sort, like Kotlin's.)
        list.sort_by(|a, b| b.starred.as_deref().unwrap_or("").cmp(a.starred.as_deref().unwrap_or("")));
        Ok(list.iter().map(SongDto::to_song).collect())
    }

    pub async fn like(&self, song_id: &str) -> R<()> {
        self.get("star", vec![("id", song_id.to_string())]).await.map(|_| ())
    }

    pub async fn unlike(&self, song_id: &str) -> R<()> {
        self.get("unstar", vec![("id", song_id.to_string())]).await.map(|_| ())
    }

    /// A short list of albums for a Home row. [kind] is one of Navidrome's lists:
    /// "recent" (played lately), "frequent" (played most), "newest" (added lately), "random".
    pub async fn album_list(&self, kind: &str, count: i32) -> R<Vec<Album>> {
        self.album_list2(kind, count, 0).await
    }

    /// One page of all albums, A to Z.
    pub async fn albums(&self, offset: i32, count: i32) -> R<Vec<Album>> {
        self.album_list2("alphabeticalByName", count, offset).await
    }

    async fn album_list2(&self, kind: &str, size: i32, offset: i32) -> R<Vec<Album>> {
        let params: Params = vec![("type", kind.to_string()), ("size", size.to_string()), ("offset", offset.to_string())];
        let response = self.get("getAlbumList2", params).await?;
        Ok(response.album_list2.map(|l| l.album.iter().map(AlbumDto::to_album).collect()).unwrap_or_default())
    }

    pub async fn album(&self, id: &str) -> R<AlbumDetails> {
        let dto = self.get("getAlbum", vec![("id", id.to_string())]).await?.album.ok_or_else(not_found)?;
        Ok(AlbumDetails { album: dto.to_album(), songs: dto.song.iter().map(SongDto::to_song).collect() })
    }

    /// Every album artist, A to Z (the server sends them all at once).
    pub async fn artists(&self) -> R<Vec<Artist>> {
        let response = self.get("getArtists", Vec::new()).await?;
        let mut list: Vec<Artist> =
            response.artists.map(|a| a.index.iter().flat_map(|i| i.artist.iter().map(ArtistDto::to_artist)).collect()).unwrap_or_default();
        list.sort_by_key(|a| a.name.to_lowercase());
        Ok(list)
    }

    /// An artist with all their albums and every song on them (newest album first).
    pub async fn artist(&self, id: &str) -> R<ArtistDetails> {
        let dto = self.get("getArtist", vec![("id", id.to_string())]).await?.artist.ok_or_else(not_found)?;
        let mut albums: Vec<Album> = dto.album.iter().map(AlbumDto::to_album).collect();
        albums.sort_by(|a, b| b.year.unwrap_or(0).cmp(&a.year.unwrap_or(0)).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
        // One call per album, a few at a time so the old server isn't swamped.
        let calls: Vec<Pin<Box<dyn Future<Output = R<AlbumDetails>> + '_>>> =
            albums.iter().map(|each| Box::pin(self.album(&each.id)) as Pin<Box<dyn Future<Output = _>>>).collect();
        let results = join_limited(calls, 4).await;
        let mut songs = Vec::new();
        let mut seen = HashSet::new();
        for result in results {
            for song in result?.songs {
                if seen.insert(song.id.clone()) {
                    songs.push(song);
                }
            }
        }
        Ok(ArtistDetails { artist: dto.to_artist(), albums, songs })
    }

    pub async fn genres(&self) -> R<Vec<Genre>> {
        let response = self.get("getGenres", Vec::new()).await?;
        let mut list: Vec<Genre> = response
            .genres
            .map(|g| {
                g.genre
                    .iter()
                    .filter_map(|dto| {
                        let name = dto.value.as_deref().filter(|v| !v.trim().is_empty())?;
                        Some(Genre { name: name.to_string(), song_count: dto.song_count.unwrap_or(0), album_count: dto.album_count.unwrap_or(0) })
                    })
                    .filter(|g| g.song_count > 0)
                    .collect()
            })
            .unwrap_or_default();
        list.sort_by_key(|g| g.name.to_lowercase());
        Ok(list)
    }
}

fn search_params(query: &str, song_count: i32, song_offset: i32) -> Params {
    vec![
        ("query", query.to_string()),
        ("songCount", song_count.to_string()),
        ("songOffset", song_offset.to_string()),
        ("artistCount", "0".to_string()),
        ("albumCount", "0".to_string()),
    ]
}

/// Runs [futures] with at most [limit] in flight; results in the same order.
pub async fn join_limited<'a, T>(futures: Vec<Pin<Box<dyn Future<Output = T> + 'a>>>, limit: usize) -> Vec<T> {
    let total = futures.len();
    let mut waiting: std::collections::VecDeque<(usize, Pin<Box<dyn Future<Output = T> + 'a>>)> = futures.into_iter().enumerate().collect();
    let mut running: Vec<(usize, Pin<Box<dyn Future<Output = T> + 'a>>)> = Vec::new();
    let mut results: Vec<Option<T>> = (0..total).map(|_| None).collect();
    std::future::poll_fn(|cx| {
        loop {
            while running.len() < limit {
                match waiting.pop_front() {
                    Some(next) => running.push(next),
                    None => break,
                }
            }
            let mut finished = false;
            let mut i = 0;
            while i < running.len() {
                if let Poll::Ready(value) = running[i].1.as_mut().poll(cx) {
                    let (index, _) = running.swap_remove(i);
                    results[index] = Some(value);
                    finished = true;
                } else {
                    i += 1;
                }
            }
            if running.is_empty() && waiting.is_empty() {
                return Poll::Ready(());
            }
            if !finished {
                return Poll::Pending;
            }
        }
    })
    .await;
    results.into_iter().flatten().collect()
}
