package com.madhava.zotify.ui.library

import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.madhava.zotify.data.Album
import com.madhava.zotify.data.AppError
import com.madhava.zotify.data.AppErrorException
import com.madhava.zotify.data.Artist
import com.madhava.zotify.data.Genre
import com.madhava.zotify.data.MusicRepository
import com.madhava.zotify.data.Playlist
import com.madhava.zotify.data.PlaylistEditor
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch

/** The Library's lists. [shown] false keeps one out of the pills for now (its code stays). */
enum class LibrarySection(val label: String, val shown: Boolean = true) {
    Playlists("Playlists"),
    Albums("Albums", shown = false),
    Artists("Artists"),
    Genres("Genres", shown = false),
}

data class SectionState<T>(
    val items: List<T> = emptyList(),
    /** Loaded at least once (so an empty list really means "none"). */
    val loaded: Boolean = false,
    /** First load in progress. */
    val loading: Boolean = false,
    val refreshing: Boolean = false,
    val loadingMore: Boolean = false,
    val endReached: Boolean = false,
    val error: AppError? = null,
    /** Loading the next page failed; stop auto-loading until a refresh. */
    val pageFailed: Boolean = false,
)

