package com.madhava.zotify.data

import kotlin.coroutines.cancellation.CancellationException
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit

/** What an artist page shows. */
class ArtistDetails(val artist: Artist, val albums: List<Album>, val songs: List<Song>)

/** What an album page shows. */
class AlbumDetails(val album: Album, val songs: List<Song>)

/** What a playlist page shows. */
class PlaylistDetails(val playlist: Playlist, val songs: List<Song>)

/** All server calls. Every failure comes out as an [AppErrorException]. */
class MusicRepository(private val api: SubsonicApi) {

    /** Checks a login before it is saved. */
    suspend fun checkLogin(credentials: Credentials) {
        call { api.ping(credentials) }
    }

    /**
     * Up to [count] random songs (500 is the server's maximum per call), picked by the server
     * from the whole library, or from one [genre].
     */
    suspend fun randomSongs(count: Int = 500, genre: String? = null): List<Song> =
        call { api.getRandomSongs(count, genre) }.randomSongs?.song.orEmpty().map { it.toSong() }

    /** One page of the library, or of search results when [query] isn't blank. */
    suspend fun songs(query: String, offset: Int, count: Int): List<Song> =
        call { api.search3(query.trim(), count, offset) }.searchResult3?.song.orEmpty().map { it.toSong() }

    /**
     * How many songs the library lists right now (the same songs as Home's "All songs").
     *
     * The server's scan status gives a count, but it can be off (it's updated by scans, and
     * counts files missing from disk), so it's only the first guess: one-song pages then find
     * exactly where the list ends, a binary search of about a dozen tiny requests.
     */
    suspend fun librarySize(): Int {
        var listed = 0 // Every position below this has a song.
        var end = call { api.getScanStatus() }.scanStatus?.count?.toInt()?.coerceAtLeast(1) ?: 1_000 // The first empty position, if the guess is right.
        while (hasSongAt(end)) {
            listed = end + 1
            end *= 2
        }
        while (listed < end) {
            val middle = (listed + end) / 2
            if (hasSongAt(middle)) listed = middle + 1 else end = middle
        }
        return listed
    }

    private suspend fun hasSongAt(position: Int): Boolean =
        call { api.search3("", 1, position) }.searchResult3?.song.orEmpty().isNotEmpty()

    /** One page of a genre's songs. */
    suspend fun songsByGenre(genre: String, offset: Int, count: Int): List<Song> =
        call { api.getSongsByGenre(genre, count, offset) }.songsByGenre?.song.orEmpty().map { it.toSong() }

    /**
     * Your playlists. Their song counts and lengths are the server's list's, put right where a
     * playlist has been read in full (see [checkPlaylistCounts]).
     */
    suspend fun playlists(): List<Playlist> =
        call { api.getPlaylists() }.playlists?.playlist.orEmpty().map { it.toPlaylist().withPlayableCount() }
            .sortedBy { it.name.lowercase() }

    suspend fun playlist(id: String): PlaylistDetails {
        val dto = call { api.getPlaylist(id) }.playlist ?: throw notFound()
        val songs = dto.entry.map { it.toSong() }
        playableCounts[dto.id] = PlayableCount(
            changed = dto.changed,
            songCount = songs.size,
            durationSeconds = songs.sumOf { it.durationSeconds },
        )
        return PlaylistDetails(dto.toPlaylist().withPlayableCount(), songs)
    }

    /**
     * Navidrome's list of playlists still counts songs whose file is gone from the server
     * ("missing"), while the playlist itself leaves them out: e.g. 30 songs in Library, 29 inside.
     * This reads each playlist not read yet (one at a time, gently) so every count is the songs
     * you can actually play. Returns [list] put right, or null if nothing needed it.
     */
    suspend fun checkPlaylistCounts(list: List<Playlist>): List<Playlist>? {
        var corrected = false
        val checked = list.map { playlist ->
            val known = playableCounts[playlist.id]
            if (known == null || known.changed != playlist.changed) {
                try {
                    playlist(playlist.id)
                } catch (e: AppErrorException) {
                    // Keep the server's number; it's tried again next time.
                    return@map playlist
                }
            }
            playlist.withPlayableCount().also {
                if (it.songCount != playlist.songCount || it.durationSeconds != playlist.durationSeconds) corrected = true
            }
        }
        return checked.takeIf { corrected }
    }

    /** The songs each playlist really holds, as of when it last changed. */
    private class PlayableCount(val changed: String?, val songCount: Int, val durationSeconds: Int)

    private val playableCounts = java.util.concurrent.ConcurrentHashMap<String, PlayableCount>()

    private fun Playlist.withPlayableCount(): Playlist {
        val known = playableCounts[id]?.takeIf { it.changed == changed } ?: return this
        return copy(songCount = known.songCount, durationSeconds = known.durationSeconds)
    }

    /** Makes a playlist on the server, optionally with songs in it already. */
    suspend fun createPlaylist(name: String, songIds: List<String> = emptyList()): Playlist? =
        call { api.createPlaylist(name, songIds) }.playlist?.toPlaylist()

    suspend fun renamePlaylist(id: String, name: String) {
        call { api.updatePlaylist(id, name = name) }
    }

    suspend fun addToPlaylist(id: String, songIds: List<String>) {
        call { api.updatePlaylist(id, songIdsToAdd = songIds) }
    }

    /** Removes the song at [index] (its position in the playlist, from 0). */
    suspend fun removeFromPlaylist(id: String, index: Int) {
        call { api.updatePlaylist(id, songIndexesToRemove = listOf(index)) }
    }

    suspend fun deletePlaylist(id: String) {
        call { api.deletePlaylist(id) }
    }

    /** Reports a play to Navidrome; see [SubsonicApi.scrobble]. */
    suspend fun scrobble(songId: String, submission: Boolean, startedAtMs: Long) {
        call { api.scrobble(songId, submission, startedAtMs) }
    }

    // Shared playback between your devices (see QueueSync).

    /** The play queue saved on the server, or null if there isn't one. */
    suspend fun serverQueue(): ServerQueue? =
        call { api.getPlayQueueByIndex() }.playQueueByIndex
            ?.takeIf { it.entry.isNotEmpty() }
            ?.let { ServerQueue(it.entry.map { song -> song.toSong() }, it.currentIndex ?: 0, it.position ?: 0L) }

    suspend fun saveServerQueue(songIds: List<String>, currentIndex: Int, positionMs: Long) {
        call { api.savePlayQueueByIndex(songIds, currentIndex, positionMs) }
    }

    suspend fun bookmarks(): List<Bookmark> =
        call { api.getBookmarks() }.bookmarks?.bookmark.orEmpty().mapNotNull { mark ->
            mark.entry?.id?.let { Bookmark(it, mark.position ?: 0L, mark.comment.orEmpty()) }
        }

    suspend fun saveBookmark(songId: String, positionMs: Long, comment: String) {
        call { api.createBookmark(songId, positionMs, comment) }
    }

    suspend fun deleteBookmark(songId: String) {
        call { api.deleteBookmark(songId) }
    }

    suspend fun nowPlaying(): List<PlayerNow> =
        call { api.getNowPlaying() }.nowPlaying?.entry.orEmpty().map {
            PlayerNow(it.playerName.orEmpty(), it.id, it.state, it.positionMs)
        }

    /** Tells the server this player's [state] ("playing", "paused", "stopped"); never counts a play. */
    suspend fun reportPlayback(songId: String, positionMs: Long, state: String) {
        call { api.reportPlayback(songId, positionMs, state) }
    }

    /** Your liked songs, most recently liked first. */
    suspend fun likedSongs(): List<Song> =
        call { api.getStarred2() }.starred2?.song.orEmpty()
            // ISO 8601 times sort correctly as text.
            .sortedByDescending { it.starred.orEmpty() }
            .map { it.toSong() }

    suspend fun like(songId: String) {
        call { api.star(songId) }
    }

    suspend fun unlike(songId: String) {
        call { api.unstar(songId) }
    }

    /**
     * A short list of albums for a Home row. [type] is one of Navidrome's lists:
     * "recent" (played lately), "frequent" (played most), "newest" (added lately), "random".
     */
    suspend fun albumList(type: String, count: Int): List<Album> =
        call { api.getAlbumList2(type, count, 0) }.albumList2?.album.orEmpty().map { it.toAlbum() }

    /** One page of all albums, A to Z. */
    suspend fun albums(offset: Int, count: Int): List<Album> =
        call { api.getAlbumList2("alphabeticalByName", count, offset) }.albumList2?.album.orEmpty().map { it.toAlbum() }

    suspend fun album(id: String): AlbumDetails {
        val dto = call { api.getAlbum(id) }.album ?: throw notFound()
        return AlbumDetails(dto.toAlbum(), dto.song.map { it.toSong() })
    }

    /** Every album artist, A to Z (the server sends them all at once). */
    suspend fun artists(): List<Artist> =
        call { api.getArtists() }.artists?.index.orEmpty().flatMap { it.artist }.map { it.toArtist() }
            .sortedBy { it.name.lowercase() }

    /** An artist with all their albums and every song on them (newest album first). */
    suspend fun artist(id: String): ArtistDetails {
        val dto = call { api.getArtist(id) }.artist ?: throw notFound()
        val albums = dto.album.map { it.toAlbum() }
            .sortedWith(compareByDescending<Album> { it.year ?: 0 }.thenBy { it.name.lowercase() })
        // One call per album, a few at a time so the old server isn't swamped.
        val gate = Semaphore(4)
        val songs = coroutineScope {
            albums.map { each -> async { gate.withPermit { album(each.id).songs } } }.awaitAll().flatten()
        }
        return ArtistDetails(dto.toArtist(), albums, songs.distinctBy { it.id })
    }

    suspend fun genres(): List<Genre> =
        call { api.getGenres() }.genres?.genre.orEmpty()
            .mapNotNull { dto ->
                val name = dto.value?.takeIf { it.isNotBlank() } ?: return@mapNotNull null
                Genre(name, dto.songCount ?: 0, dto.albumCount ?: 0)
            }
            .filter { it.songCount > 0 }
            .sortedBy { it.name.lowercase() }

    private fun notFound() = AppErrorException(AppError.Server("Not found on the server."))

    private suspend fun call(block: suspend () -> SubsonicEnvelope): SubsonicResponse {
        val response = try {
            block().response
        } catch (e: CancellationException) {
            throw e
        } catch (e: Throwable) {
            throw AppErrorException(e.toAppError())
        }
        if (response.status != "ok") {
            val error = response.error
            throw AppErrorException(subsonicError(error?.code ?: 0, error?.message))
        }
        return response
    }
}
