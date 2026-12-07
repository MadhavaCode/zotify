package com.madhava.zotify.ui.playlists

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import com.madhava.zotify.data.AppError
import com.madhava.zotify.data.AppErrorException
import com.madhava.zotify.data.MusicRepository
import com.madhava.zotify.data.Playlist
import com.madhava.zotify.data.PlaylistEditor
import com.madhava.zotify.data.Song
import com.madhava.zotify.data.isReservedPlaylistName
import androidx.compose.ui.geometry.Offset
import com.madhava.zotify.ui.components.ToastMessage
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch

/** Where a song sits in a playlist, so it can be removed from there. */
data class PlaylistSpot(val playlistId: String, val playlistName: String, val index: Int)

/** The sheet or dialog that's open, if any. */
sealed interface PlaylistDialog {
    /**
     * A song's menu: add it to a playlist (or remove it from the one it's in). [at]: where it
     * was asked for in the window (a right-click, or the ⋯ button), so the menu opens there.
     */
    data class SongMenu(val song: Song, val spot: PlaylistSpot?, val at: Offset?) : PlaylistDialog

    /** A playlist's menu: rename or delete. */
    data class PlaylistMenu(val id: String, val name: String, val at: Offset?) : PlaylistDialog

    /** Name a new playlist; [withSong] goes straight into it. */
    data class NewPlaylist(val withSong: Song?) : PlaylistDialog

    data class Rename(val id: String, val name: String) : PlaylistDialog

    data class ConfirmDelete(val id: String, val name: String) : PlaylistDialog
}

/**
 * Everything you can do to playlists from any screen: create, add a song, remove a song,
 * rename, delete. Each change goes to Navidrome; a short message says how it went.
 */
class PlaylistActions(
    private val scope: CoroutineScope,
    private val editor: PlaylistEditor,
    private val repository: MusicRepository,
    private val toast: (ToastMessage) -> Unit,
    /** A playlist was deleted (so a page showing it can close). */
    private val onDeleted: (String) -> Unit,
) {
    var dialog by mutableStateOf<PlaylistDialog?>(null)
        private set

    /** Your playlists, for the "add to playlist" list. Null while loading. */
    var playlists by mutableStateOf<List<Playlist>?>(null)
        private set
    var playlistsError by mutableStateOf<AppError?>(null)
        private set

    /** Why the last change in the open dialog failed. */
    var dialogError by mutableStateOf<AppError?>(null)
        private set

    /** A change is being saved (dialogs show a spinner and can't be closed meanwhile). */
    var saving by mutableStateOf(false)
        private set

    private var loadJob: Job? = null

    fun openSongMenu(song: Song, spot: PlaylistSpot? = null, at: Offset? = null) {
        show(PlaylistDialog.SongMenu(song, spot, at))
        loadPlaylists()
    }

    fun openPlaylistMenu(id: String, name: String, at: Offset? = null) {
        show(PlaylistDialog.PlaylistMenu(id, name, at))
    }

    fun startNewPlaylist(withSong: Song? = null) {
        show(PlaylistDialog.NewPlaylist(withSong))
    }

    fun startRename(id: String, name: String) {
        show(PlaylistDialog.Rename(id, name))
    }

    fun startDelete(id: String, name: String) {
        show(PlaylistDialog.ConfirmDelete(id, name))
    }

    fun dismiss() {
        if (!saving) dialog = null
    }

    /** Closes a song's or playlist's menu. Menus never save, so this works while a save runs. */
    fun closeMenu() {
        if (dialog is PlaylistDialog.SongMenu || dialog is PlaylistDialog.PlaylistMenu) dialog = null
    }

    private fun show(next: PlaylistDialog) {
        dialogError = null
        dialog = next
    }

    fun loadPlaylists() {
        loadJob?.cancel()
        playlistsError = null
        loadJob = scope.launch {
            try {
                playlists = repository.playlists()
            } catch (e: AppErrorException) {
                playlistsError = e.error
            }
        }
    }

    fun add(song: Song, playlist: Playlist) {
        dialog = null
        save {
            val added = editor.add(playlist.id, song.id)
            toast(ToastMessage(if (added) "Added to ${playlist.name}" else "Already in ${playlist.name}", isError = false))
        }
    }

    fun create(name: String, withSong: Song?) {
        val clean = name.trim()
        if (clean.isEmpty()) return
        if (isReservedPlaylistName(clean)) {
            dialogError = AppError.ReservedName
            return
        }
        save {
            editor.create(clean, listOfNotNull(withSong?.id))
            dialog = null
            toast(ToastMessage(if (withSong != null) "Added to $clean" else "Created $clean", isError = false))
        }
    }

    fun remove(spot: PlaylistSpot) {
        dialog = null
        save {
            editor.remove(spot.playlistId, spot.index)
            toast(ToastMessage("Removed from ${spot.playlistName}", isError = false))
        }
    }

    fun rename(id: String, name: String) {
        val clean = name.trim()
        if (clean.isEmpty()) return
        if (isReservedPlaylistName(clean)) {
            dialogError = AppError.ReservedName
            return
        }
        save {
            editor.rename(id, clean)
            dialog = null
            toast(ToastMessage("Renamed to $clean", isError = false))
        }
    }

    fun delete(id: String, name: String) {
        save {
            editor.delete(id)
            dialog = null
            onDeleted(id)
            toast(ToastMessage("Deleted $name", isError = false))
        }
    }

    /** Runs one change at a time; a failure keeps the dialog open and says why. */
    private fun save(block: suspend () -> Unit) {
        if (saving) return
        saving = true
        dialogError = null
        scope.launch {
            try {
                block()
            } catch (e: AppErrorException) {
                // With a dialog open the toast would hide behind it, so the dialog says it.
                if (dialog != null) dialogError = e.error else toast(ToastMessage(e.error))
            } finally {
                saving = false
            }
        }
    }
}
