package com.madhava.zotify.ui.collection

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.madhava.zotify.data.Album
import com.madhava.zotify.data.AppError
import com.madhava.zotify.data.AppErrorException
import com.madhava.zotify.data.Favorites
import com.madhava.zotify.data.MusicRepository
import com.madhava.zotify.data.PlaylistEditor
import com.madhava.zotify.data.Song
import com.madhava.zotify.downloads.DownloadGroup
import com.madhava.zotify.downloads.DownloadLibrary
import com.madhava.zotify.downloads.DownloadSummary
import com.madhava.zotify.downloads.Downloads
import com.madhava.zotify.downloads.GroupKind
import com.madhava.zotify.playback.PlayerConnection
import com.madhava.zotify.playback.QueueSource
import com.madhava.zotify.ui.components.songCount
import com.madhava.zotify.ui.components.totalDuration
import com.madhava.zotify.ui.navigation.Route
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.launch

enum class CollectionKind(val label: String) {
    Album("Album"),
    Playlist("Playlist"),
    Artist("Artist"),
    Genre("Genre"),
    Liked("Playlist"),
    Downloads("Downloads"),
}

/** The top of a collection page. */
data class CollectionHeader(
    val kind: CollectionKind,
    val title: String,
    val coverArtId: String?,
    /** Changes when the cover does (playlists). */
    val coverVersion: String? = null,
    /** The album's artist, tappable when [artistId] is known. */
    val artistName: String? = null,
    val artistId: String? = null,
    /** e.g. "Album · 2014 · 12 songs, 45 min". */
    val details: String,
)

