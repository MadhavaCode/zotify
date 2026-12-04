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
import com.madhava.zotify.downloads.DownloadCollection
import com.madhava.zotify.downloads.DownloadResult
import com.madhava.zotify.downloads.DownloadStatus
import com.madhava.zotify.downloads.Downloads
import com.madhava.zotify.ui.components.ToastMessage
import com.madhava.zotify.ui.components.songCount
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch

/** Where a song sits in a playlist, so it can be removed from there. */
data class PlaylistSpot(val playlistId: String, val playlistName: String, val index: Int)

/** The sheet or dialog that's open, if any. */
sealed interface PlaylistDialog {
    /**
     * A song's menu: add it to a playlist (or remove it from the one it's in). [downloadKey]: the
     * item of Downloads it was opened in (a downloaded album or playlist, or its songs), where
     * removing its download takes it out of only that.
     */
    data class SongMenu(val song: Song, val spot: PlaylistSpot?, val downloadKey: String? = null) : PlaylistDialog

    /** A playlist's menu: rename or delete. */
    data class PlaylistMenu(val id: String, val name: String) : PlaylistDialog

    /** Name a new playlist; [withSong] goes straight into it. */
    data class NewPlaylist(val withSong: Song?) : PlaylistDialog

    data class Rename(val id: String, val name: String) : PlaylistDialog

    data class ConfirmDelete(val id: String, val name: String) : PlaylistDialog

    /** Remove a downloaded album or playlist ([key] in Downloads), called [name]. */
    data class ConfirmRemoveDownloads(val key: String, val name: String) : PlaylistDialog
}

