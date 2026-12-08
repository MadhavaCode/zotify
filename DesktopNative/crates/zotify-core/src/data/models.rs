//! Subsonic JSON replies (every one is wrapped in "subsonic-response") and the app's own types.
//!
//! Decoding follows the Kotlin app's Json { ignoreUnknownKeys, explicitNulls = false,
//! coerceInputValues }: unknown fields are ignored, missing or null fields take their default.

use serde::{Deserialize, Deserializer, Serialize};

/// A null where a list or value with a default is expected counts as the default.
fn null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

/// Accepts a number or a numeric string (some servers send counts as strings).
fn lenient_i64<'de, D>(deserializer: D) -> Result<Option<i64>, D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Number {
        Int(i64),
        Float(f64),
        Text(String),
    }
    Ok(match Option::<Number>::deserialize(deserializer)? {
        Some(Number::Int(n)) => Some(n),
        Some(Number::Float(f)) => Some(f as i64),
        Some(Number::Text(t)) => t.trim().parse().ok(),
        None => None,
    })
}

fn lenient_i32<'de, D>(deserializer: D) -> Result<Option<i32>, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(lenient_i64(deserializer)?.map(|n| n.clamp(i32::MIN as i64, i32::MAX as i64) as i32))
}

/// Ids are strings, but accept a number too.
fn id_string<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Id {
        Text(String),
        Int(i64),
    }
    Ok(match Id::deserialize(deserializer)? {
        Id::Text(t) => t,
        Id::Int(n) => n.to_string(),
    })
}

#[derive(Deserialize, Default)]
pub struct SubsonicEnvelope {
    #[serde(rename = "subsonic-response")]
    pub response: SubsonicResponse,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SubsonicResponse {
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub error: Option<SubsonicErrorDto>,
    #[serde(default)]
    pub random_songs: Option<SongListDto>,
    #[serde(default)]
    pub songs_by_genre: Option<SongListDto>,
    #[serde(default)]
    pub search_result3: Option<SongListDto>,
    #[serde(default)]
    pub playlists: Option<PlaylistsDto>,
    #[serde(default)]
    pub playlist: Option<PlaylistDto>,
    #[serde(default)]
    pub album_list2: Option<AlbumListDto>,
    #[serde(default)]
    pub album: Option<AlbumDto>,
    #[serde(default)]
    pub artists: Option<ArtistsDto>,
    #[serde(default)]
    pub artist: Option<ArtistDto>,
    #[serde(default)]
    pub genres: Option<GenresDto>,
    #[serde(default)]
    pub starred2: Option<SongListDto>,
    #[serde(default)]
    pub scan_status: Option<ScanStatusDto>,
    #[serde(default)]
    pub play_queue_by_index: Option<PlayQueueByIndexDto>,
    #[serde(default)]
    pub bookmarks: Option<BookmarksDto>,
    #[serde(default)]
    pub now_playing: Option<NowPlayingDto>,
}

/// The queue saved on the server (see QueueSync). [position] is in ms; [changed] is ISO 8601.
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PlayQueueByIndexDto {
    #[serde(default, deserialize_with = "lenient_i32")]
    pub current_index: Option<i32>,
    #[serde(default, deserialize_with = "lenient_i64")]
    pub position: Option<i64>,
    #[serde(default)]
    pub changed: Option<String>,
    #[serde(default)]
    pub changed_by: Option<String>,
    #[serde(default, deserialize_with = "null_default")]
    pub entry: Vec<SongDto>,
}

#[derive(Deserialize, Default)]
pub struct BookmarksDto {
    #[serde(default, deserialize_with = "null_default")]
    pub bookmark: Vec<BookmarkDto>,
}

#[derive(Deserialize, Default)]
pub struct BookmarkDto {
    #[serde(default, deserialize_with = "lenient_i64")]
    pub position: Option<i64>,
    #[serde(default)]
    pub comment: Option<String>,
    #[serde(default)]
    pub changed: Option<String>,
    #[serde(default)]
    pub entry: Option<SongDto>,
}

#[derive(Deserialize, Default)]
pub struct NowPlayingDto {
    #[serde(default, deserialize_with = "null_default")]
    pub entry: Vec<NowPlayingEntryDto>,
}

/// A song some player is on now. [state]/[position_ms] come from reportPlayback.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NowPlayingEntryDto {
    #[serde(deserialize_with = "id_string")]
    pub id: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default, deserialize_with = "lenient_i32")]
    pub minutes_ago: Option<i32>,
    #[serde(default)]
    pub player_name: Option<String>,
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default, deserialize_with = "lenient_i64")]
    pub position_ms: Option<i64>,
}

/// The library scan; [count] is roughly how many songs it found.
#[derive(Deserialize, Default)]
pub struct ScanStatusDto {
    #[serde(default, deserialize_with = "lenient_i64")]
    pub count: Option<i64>,
}

#[derive(Deserialize, Default)]
pub struct SubsonicErrorDto {
    #[serde(default, deserialize_with = "lenient_i32")]
    pub code: Option<i32>,
    #[serde(default)]
    pub message: Option<String>,
}

#[derive(Deserialize, Default)]
pub struct SongListDto {
    #[serde(default, deserialize_with = "null_default")]
    pub song: Vec<SongDto>,
}

#[derive(Deserialize, Default)]
pub struct PlaylistsDto {
    #[serde(default, deserialize_with = "null_default")]
    pub playlist: Vec<PlaylistDto>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistDto {
    #[serde(deserialize_with = "id_string")]
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default, deserialize_with = "lenient_i32")]
    pub song_count: Option<i32>,
    #[serde(default, deserialize_with = "lenient_i32")]
    pub duration: Option<i32>,
    #[serde(default)]
    pub cover_art: Option<String>,
    #[serde(default)]
    pub owner: Option<String>,
    #[serde(default)]
    pub changed: Option<String>,
    #[serde(default, deserialize_with = "null_default")]
    pub entry: Vec<SongDto>,
}

#[derive(Deserialize, Default)]
pub struct AlbumListDto {
    #[serde(default, deserialize_with = "null_default")]
    pub album: Vec<AlbumDto>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlbumDto {
    #[serde(deserialize_with = "id_string")]
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub artist: Option<String>,
    #[serde(default)]
    pub display_artist: Option<String>,
    #[serde(default)]
    pub artist_id: Option<String>,
    #[serde(default)]
    pub cover_art: Option<String>,
    #[serde(default, deserialize_with = "lenient_i32")]
    pub song_count: Option<i32>,
    #[serde(default, deserialize_with = "lenient_i32")]
    pub duration: Option<i32>,
    #[serde(default, deserialize_with = "lenient_i32")]
    pub year: Option<i32>,
    #[serde(default, deserialize_with = "null_default")]
    pub song: Vec<SongDto>,
}

#[derive(Deserialize, Default)]
pub struct ArtistsDto {
    #[serde(default, deserialize_with = "null_default")]
    pub index: Vec<ArtistIndexDto>,
}

#[derive(Deserialize, Default)]
pub struct ArtistIndexDto {
    #[serde(default, deserialize_with = "null_default")]
    pub artist: Vec<ArtistDto>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtistDto {
    #[serde(deserialize_with = "id_string")]
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub cover_art: Option<String>,
    #[serde(default, deserialize_with = "lenient_i32")]
    pub album_count: Option<i32>,
    #[serde(default, deserialize_with = "null_default")]
    pub album: Vec<AlbumDto>,
}

#[derive(Deserialize, Default)]
pub struct GenresDto {
    #[serde(default, deserialize_with = "null_default")]
    pub genre: Vec<GenreDto>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct GenreDto {
    #[serde(default)]
    pub value: Option<String>,
    #[serde(default, deserialize_with = "lenient_i32")]
    pub song_count: Option<i32>,
    #[serde(default, deserialize_with = "lenient_i32")]
    pub album_count: Option<i32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SongDto {
    #[serde(deserialize_with = "id_string")]
    pub id: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub artist: Option<String>,
    #[serde(default)]
    pub display_artist: Option<String>,
    #[serde(default)]
    pub artist_id: Option<String>,
    #[serde(default)]
    pub album: Option<String>,
    #[serde(default)]
    pub album_id: Option<String>,
    #[serde(default)]
    pub cover_art: Option<String>,
    #[serde(default, deserialize_with = "lenient_i32")]
    pub duration: Option<i32>,
    #[serde(default, deserialize_with = "lenient_i32")]
    pub track: Option<i32>,
    #[serde(default, deserialize_with = "lenient_i32")]
    pub disc_number: Option<i32>,
    /// When it was starred (ISO 8601), if it is.
    #[serde(default)]
    pub starred: Option<String>,
}

/// A song as the app uses it. Saved to disk for "resume where you left off", and sent to your
/// other devices. The JSON is kotlinx's: `coverArtId` is always written (null included), the
/// fields with defaults only when they differ from them.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Song {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    #[serde(default)]
    pub cover_art_id: Option<String>,
    pub duration_seconds: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track: Option<i32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Playlist {
    pub id: String,
    pub name: String,
    pub song_count: i32,
    pub duration_seconds: i32,
    pub cover_art_id: Option<String>,
    pub owner: String,
    /// When it was last changed; its cover (a collage of its songs) changes with it.
    pub changed: Option<String>,
}

/// Kept in Home's snapshot on the desktop.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Album {
    pub id: String,
    pub name: String,
    pub artist: String,
    pub artist_id: Option<String>,
    pub cover_art_id: Option<String>,
    pub song_count: i32,
    pub duration_seconds: i32,
    pub year: Option<i32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Artist {
    pub id: String,
    pub name: String,
    pub cover_art_id: Option<String>,
    pub album_count: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Genre {
    pub name: String,
    pub song_count: i32,
    pub album_count: i32,
}

/// Kotlin's `takeIf { it.isNotBlank() }`.
fn not_blank(value: &Option<String>) -> Option<&str> {
    value.as_deref().filter(|v| !v.trim().is_empty())
}

impl SongDto {
    pub fn to_song(&self) -> Song {
        Song {
            id: self.id.clone(),
            title: not_blank(&self.title).unwrap_or("Untitled").to_string(),
            artist: not_blank(&self.display_artist.clone().or_else(|| self.artist.clone())).unwrap_or("Unknown artist").to_string(),
            album: self.album.clone().unwrap_or_default(),
            cover_art_id: self.cover_art.clone(),
            duration_seconds: self.duration.unwrap_or(0),
            album_id: self.album_id.clone(),
            artist_id: self.artist_id.clone(),
            track: self.track.filter(|t| *t > 0),
        }
    }
}

impl PlaylistDto {
    pub fn to_playlist(&self) -> Playlist {
        Playlist {
            id: self.id.clone(),
            name: not_blank(&self.name).unwrap_or("Untitled playlist").to_string(),
            song_count: self.song_count.unwrap_or(self.entry.len() as i32),
            duration_seconds: self.duration.unwrap_or(0),
            cover_art_id: self.cover_art.clone(),
            owner: self.owner.clone().unwrap_or_default(),
            changed: self.changed.clone(),
        }
    }
}

impl AlbumDto {
    pub fn to_album(&self) -> Album {
        Album {
            id: self.id.clone(),
            name: not_blank(&self.name).unwrap_or("Unknown album").to_string(),
            artist: not_blank(&self.display_artist.clone().or_else(|| self.artist.clone())).unwrap_or("Unknown artist").to_string(),
            artist_id: self.artist_id.clone(),
            cover_art_id: self.cover_art.clone(),
            song_count: self.song_count.unwrap_or(self.song.len() as i32),
            duration_seconds: self.duration.unwrap_or(0),
            year: self.year.filter(|y| *y > 0),
        }
    }
}

impl ArtistDto {
    pub fn to_artist(&self) -> Artist {
        Artist {
            id: self.id.clone(),
            name: not_blank(&self.name).unwrap_or("Unknown artist").to_string(),
            cover_art_id: self.cover_art.clone(),
            album_count: self.album_count.unwrap_or(self.album.len() as i32),
        }
    }
}

/// The play queue saved on the server: [songs], the one at [current_index], [position_ms] into it.
pub struct ServerQueue {
    pub songs: Vec<Song>,
    pub current_index: i32,
    pub position_ms: i64,
}

/// A bookmark: a place in a song, with a note.
#[derive(Clone)]
pub struct Bookmark {
    pub song_id: String,
    pub position_ms: i64,
    pub comment: String,
}

/// What one of your players (by client name) is on now, as it last reported.
pub struct PlayerNow {
    pub player: String,
    pub song_id: String,
    pub state: Option<String>,
    pub position_ms: Option<i64>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn song_json_matches_kotlinx() {
        let song = Song {
            id: "s1".into(),
            title: "T".into(),
            artist: "A".into(),
            album: "".into(),
            cover_art_id: None,
            duration_seconds: 61,
            album_id: None,
            artist_id: Some("ar".into()),
            track: None,
        };
        assert_eq!(
            serde_json::to_string(&song).unwrap(),
            r#"{"id":"s1","title":"T","artist":"A","album":"","coverArtId":null,"durationSeconds":61,"artistId":"ar"}"#
        );
        let back: Song = serde_json::from_str(r#"{"id":"s1","title":"T","artist":"A","album":"","durationSeconds":61,"artistId":"ar","extra":1}"#).unwrap();
        assert_eq!(back, song);
    }

    #[test]
    fn decodes_envelope_with_nulls_and_unknowns() {
        let text = r#"{"subsonic-response":{"status":"ok","version":"1.16.1","searchResult3":{"song":[{"id":"1","title":" ","duration":"12","track":0,"x":true}]},"albumList2":{"album":null}}}"#;
        let envelope: SubsonicEnvelope = serde_json::from_str(text).unwrap();
        let songs = envelope.response.search_result3.unwrap().song;
        let song = songs[0].to_song();
        assert_eq!(song.title, "Untitled");
        assert_eq!(song.artist, "Unknown artist");
        assert_eq!(song.duration_seconds, 12);
        assert_eq!(song.track, None);
        assert!(envelope.response.album_list2.unwrap().album.is_empty());
    }
}
