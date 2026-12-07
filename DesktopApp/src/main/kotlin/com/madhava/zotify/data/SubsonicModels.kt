package com.madhava.zotify.data

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

/** Every Subsonic JSON reply is wrapped in "subsonic-response". */
@Serializable
class SubsonicEnvelope(
    @SerialName("subsonic-response") val response: SubsonicResponse,
)

@Serializable
class SubsonicResponse(
    val status: String,
    val error: SubsonicErrorDto? = null,
    val randomSongs: SongListDto? = null,
    val songsByGenre: SongListDto? = null,
    val searchResult3: SearchResult3Dto? = null,
    val playlists: PlaylistsDto? = null,
    val playlist: PlaylistDto? = null,
    val albumList2: AlbumListDto? = null,
    val album: AlbumDto? = null,
    val artists: ArtistsDto? = null,
    val artist: ArtistDto? = null,
    val genres: GenresDto? = null,
    val starred2: Starred2Dto? = null,
    val scanStatus: ScanStatusDto? = null,
    val playQueueByIndex: PlayQueueByIndexDto? = null,
    val bookmarks: BookmarksDto? = null,
    val nowPlaying: NowPlayingDto? = null,
)

/** The queue saved on the server (see QueueSync). [position] is in ms; [changed] is ISO 8601. */
@Serializable
class PlayQueueByIndexDto(
    val currentIndex: Int? = null,
    val position: Long? = null,
    val changed: String? = null,
    val changedBy: String? = null,
    val entry: List<SongDto> = emptyList(),
)

@Serializable
class BookmarksDto(val bookmark: List<BookmarkDto> = emptyList())

@Serializable
class BookmarkDto(
    val position: Long? = null,
    val comment: String? = null,
    val changed: String? = null,
    val entry: SongDto? = null,
)

@Serializable
class NowPlayingDto(val entry: List<NowPlayingEntryDto> = emptyList())

/** A song some player is on now. [state]/[positionMs] come from reportPlayback. */
@Serializable
class NowPlayingEntryDto(
    val id: String,
    val title: String? = null,
    val username: String? = null,
    val minutesAgo: Int? = null,
    val playerName: String? = null,
    val state: String? = null,
    val positionMs: Long? = null,
)

/** The library scan; [count] is roughly how many songs it found. */
@Serializable
class ScanStatusDto(val count: Long? = null)

@Serializable
class SubsonicErrorDto(val code: Int, val message: String? = null)

@Serializable
class SongListDto(val song: List<SongDto> = emptyList())

@Serializable
class SearchResult3Dto(val song: List<SongDto> = emptyList())

@Serializable
class Starred2Dto(val song: List<SongDto> = emptyList())

@Serializable
class PlaylistsDto(val playlist: List<PlaylistDto> = emptyList())

@Serializable
class PlaylistDto(
    val id: String,
    val name: String? = null,
    val songCount: Int? = null,
    val duration: Int? = null,
    val coverArt: String? = null,
    val owner: String? = null,
    val changed: String? = null,
    val entry: List<SongDto> = emptyList(),
)

@Serializable
class AlbumListDto(val album: List<AlbumDto> = emptyList())

@Serializable
class AlbumDto(
    val id: String,
    val name: String? = null,
    val artist: String? = null,
    val displayArtist: String? = null,
    val artistId: String? = null,
    val coverArt: String? = null,
    val songCount: Int? = null,
    val duration: Int? = null,
    val year: Int? = null,
    val song: List<SongDto> = emptyList(),
)

@Serializable
class ArtistsDto(val index: List<ArtistIndexDto> = emptyList())

@Serializable
class ArtistIndexDto(val artist: List<ArtistDto> = emptyList())

@Serializable
class ArtistDto(
    val id: String,
    val name: String? = null,
    val coverArt: String? = null,
    val albumCount: Int? = null,
    val album: List<AlbumDto> = emptyList(),
)

@Serializable
class GenresDto(val genre: List<GenreDto> = emptyList())

@Serializable
class GenreDto(
    val value: String? = null,
    val songCount: Int? = null,
    val albumCount: Int? = null,
)

@Serializable
class SongDto(
    val id: String,
    val title: String? = null,
    val artist: String? = null,
    val displayArtist: String? = null,
    val artistId: String? = null,
    val album: String? = null,
    val albumId: String? = null,
    val coverArt: String? = null,
    val duration: Int? = null,
    val track: Int? = null,
    val discNumber: Int? = null,
    /** When it was starred (ISO 8601), if it is. */
    val starred: String? = null,
)

/** A song as the app uses it. Saved to disk for "resume where you left off". */
@Serializable
data class Song(
    val id: String,
    val title: String,
    val artist: String,
    val album: String,
    val coverArtId: String?,
    val durationSeconds: Int,
    val albumId: String? = null,
    val artistId: String? = null,
    val track: Int? = null,
)

data class Playlist(
    val id: String,
    val name: String,
    val songCount: Int,
    val durationSeconds: Int,
    val coverArtId: String?,
    val owner: String,
    /** When it was last changed; its cover (a collage of its songs) changes with it. */
    val changed: String?,
)

data class Album(
    val id: String,
    val name: String,
    val artist: String,
    val artistId: String?,
    val coverArtId: String?,
    val songCount: Int,
    val durationSeconds: Int,
    val year: Int?,
)

data class Artist(
    val id: String,
    val name: String,
    val coverArtId: String?,
    val albumCount: Int,
)

data class Genre(
    val name: String,
    val songCount: Int,
    val albumCount: Int,
)

fun SongDto.toSong() = Song(
    id = id,
    title = title?.takeIf { it.isNotBlank() } ?: "Untitled",
    artist = (displayArtist ?: artist)?.takeIf { it.isNotBlank() } ?: "Unknown artist",
    album = album.orEmpty(),
    coverArtId = coverArt,
    durationSeconds = duration ?: 0,
    albumId = albumId,
    artistId = artistId,
    track = track?.takeIf { it > 0 },
)

fun PlaylistDto.toPlaylist() = Playlist(
    id = id,
    name = name?.takeIf { it.isNotBlank() } ?: "Untitled playlist",
    songCount = songCount ?: entry.size,
    durationSeconds = duration ?: 0,
    coverArtId = coverArt,
    owner = owner.orEmpty(),
    changed = changed,
)

fun AlbumDto.toAlbum() = Album(
    id = id,
    name = name?.takeIf { it.isNotBlank() } ?: "Unknown album",
    artist = (displayArtist ?: artist)?.takeIf { it.isNotBlank() } ?: "Unknown artist",
    artistId = artistId,
    coverArtId = coverArt,
    songCount = songCount ?: song.size,
    durationSeconds = duration ?: 0,
    year = year?.takeIf { it > 0 },
)

fun ArtistDto.toArtist() = Artist(
    id = id,
    name = name?.takeIf { it.isNotBlank() } ?: "Unknown artist",
    coverArtId = coverArt,
    albumCount = albumCount ?: album.size,
)

/** The play queue saved on the server: [songs], the one at [currentIndex], [positionMs] into it. */
class ServerQueue(val songs: List<Song>, val currentIndex: Int, val positionMs: Long)

/** A bookmark: a place in a song, with a note. */
class Bookmark(val songId: String, val positionMs: Long, val comment: String)

/** What one of your players (by client name) is on now, as it last reported. */
class PlayerNow(val player: String, val songId: String, val state: String?, val positionMs: Long?)

