package com.madhava.zotify.data

import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.asSharedFlow

/** The name of the songs kept on the phone (Library's Downloads). No playlist can have it. */
const val DOWNLOADS_NAME = "Downloads"

/** Whether [name] is "Downloads" (any capitals, spaces around it ignored), which playlists can't be called. */
fun isReservedPlaylistName(name: String): Boolean = name.trim().equals(DOWNLOADS_NAME, ignoreCase = true)

/**
 * Creates and changes playlists. Every change is saved straight to Navidrome (nothing is
 * kept only on the phone), then [changes] tells open screens to reload what they show.
 */
class PlaylistEditor(private val repository: MusicRepository) {
    private val _changes = MutableSharedFlow<Unit>(extraBufferCapacity = 8)

    /** Fires after any playlist was created, changed or deleted (here or on another device). */
    val changes: SharedFlow<Unit> = _changes.asSharedFlow()

    private val _saved = MutableSharedFlow<Unit>(extraBufferCapacity = 8)

    /** Fires after a playlist change made here was saved (for your other devices). */
    val saved: SharedFlow<Unit> = _saved.asSharedFlow()

    /** Playlists were changed on another device (already saved on the server): screens reload. */
    fun changedElsewhere() {
        _changes.tryEmit(Unit)
    }

    private suspend fun done() {
        _changes.emit(Unit)
        _saved.emit(Unit)
    }

    /** A new playlist named [name], with [songIds] in it (if any). */
    suspend fun create(name: String, songIds: List<String> = emptyList()) {
        if (isReservedPlaylistName(name)) throw AppErrorException(AppError.ReservedName)
        repository.createPlaylist(name, songIds)
        done()
    }

    /** Adds [songId] to the end of the playlist, unless it's in there already (then false). */
    suspend fun add(playlistId: String, songId: String): Boolean {
        val current = repository.playlist(playlistId)
        if (current.songs.any { it.id == songId }) return false
        repository.addToPlaylist(playlistId, listOf(songId))
        done()
        return true
    }

    /** Removes the song at [index] (its position in the playlist). */
    suspend fun remove(playlistId: String, index: Int) {
        repository.removeFromPlaylist(playlistId, index)
        done()
    }

    suspend fun rename(playlistId: String, name: String) {
        if (isReservedPlaylistName(name)) throw AppErrorException(AppError.ReservedName)
        repository.renamePlaylist(playlistId, name)
        done()
    }

    suspend fun delete(playlistId: String) {
        repository.deletePlaylist(playlistId)
        done()
    }
}
