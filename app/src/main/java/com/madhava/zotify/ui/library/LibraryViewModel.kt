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

/**
 * One list in the library. Loads the first time it's shown. With a [pageSize] it loads
 * page by page as you scroll; otherwise all at once.
 */
class SectionLoader<T>(
    private val scope: CoroutineScope,
    private val pageSize: Int?,
    private val showError: (AppError) -> Unit,
    /** After a load: the items put right (e.g. playlist counts), or null if they're right. */
    private val check: (suspend (List<T>) -> List<T>?)? = null,
    private val fetch: suspend (offset: Int) -> List<T>,
) {
    var state by mutableStateOf(SectionState<T>())
        private set

    private var job: Job? = null

    fun ensureLoaded() {
        if (!state.loaded && !state.loading && state.error == null) load(reset = true)
    }

    fun refresh() {
        state = state.copy(refreshing = true)
        load(reset = true)
    }

    fun retry() {
        state = state.copy(error = null)
        load(reset = true)
    }

    /** Fetches it again in the background, keeping what's on screen meanwhile. */
    fun reload() {
        if (state.loaded) load(reset = true)
    }

    fun loadMore() {
        val s = state
        if (pageSize == null || !s.loaded || s.loadingMore || s.endReached || s.pageFailed || job?.isActive == true) return
        load(reset = false)
    }

    private fun load(reset: Boolean) {
        job?.cancel()
        val offset = if (reset) 0 else state.items.size
        state = when {
            !reset -> state.copy(loadingMore = true)
            state.refreshing -> state
            else -> state.copy(loading = true, error = null)
        }
        job = scope.launch {
            try {
                val page = fetch(offset)
                state = state.copy(
                    items = if (reset) page else state.items + page,
                    loaded = true,
                    loading = false,
                    refreshing = false,
                    loadingMore = false,
                    endReached = pageSize == null || page.size < pageSize,
                    error = null,
                    pageFailed = false,
                )
                if (reset) check?.invoke(page)?.let { state = state.copy(items = it) }
            } catch (e: AppErrorException) {
                state = if (state.items.isEmpty()) {
                    state.copy(loading = false, refreshing = false, loadingMore = false, error = e.error)
                } else {
                    // Keep what's on screen; just say what went wrong.
                    showError(e.error)
                    state.copy(loading = false, refreshing = false, loadingMore = false, pageFailed = !reset)
                }
            }
        }
    }
}

/** The Library tab: playlists, albums, artists and genres from the server. */
class LibraryViewModel(
    repository: MusicRepository,
    playlistEditor: PlaylistEditor,
    showError: (AppError) -> Unit,
) : ViewModel() {
    var section by mutableStateOf(LibrarySection.Playlists)
        private set

    val playlists = SectionLoader<Playlist>(
        viewModelScope,
        pageSize = null,
        showError,
        check = repository::checkPlaylistCounts,
    ) { repository.playlists() }
    val albums = SectionLoader<Album>(viewModelScope, pageSize = ALBUM_PAGE, showError) { offset ->
        repository.albums(offset, ALBUM_PAGE)
    }
    val artists = SectionLoader<Artist>(viewModelScope, pageSize = null, showError) { repository.artists() }
    val genres = SectionLoader<Genre>(viewModelScope, pageSize = null, showError) { repository.genres() }

    /** What's typed in the Artists search: narrows the list of artists (all already loaded). */
    val artistSearch = TextFieldState()

    init {
        playlists.ensureLoaded()
        // A playlist was made or changed (here or from a song's menu): show it as it is now.
        viewModelScope.launch {
            playlistEditor.changes.collect { playlists.reload() }
        }
    }

    fun select(section: LibrarySection) {
        this.section = section
        loader(section).ensureLoaded()
    }

    fun loader(section: LibrarySection): SectionLoader<*> = when (section) {
        LibrarySection.Playlists -> playlists
        LibrarySection.Albums -> albums
        LibrarySection.Artists -> artists
        LibrarySection.Genres -> genres
    }

    private companion object {
        const val ALBUM_PAGE = 60
    }
}
