package com.madhava.zotify.ui.home

import android.os.SystemClock
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.madhava.zotify.data.Album
import com.madhava.zotify.data.AppError
import com.madhava.zotify.data.AppErrorException
import com.madhava.zotify.data.MusicRepository
import com.madhava.zotify.data.Song
import com.madhava.zotify.playback.PlayerConnection
import com.madhava.zotify.playback.QueueSource
import kotlinx.coroutines.Job
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.launch

data class HomeUiState(
    /** What's being searched for (as typed). */
    val query: String = "",
    val songs: List<Song> = emptyList(),
    /** The query [songs] belong to. Lags [query] while a new search is on its way. */
    val songsQuery: String = "",
    /** First page is loading (shows skeletons). */
    val loading: Boolean = true,
    val refreshing: Boolean = false,
    val loadingMore: Boolean = false,
    val endReached: Boolean = false,
    /** The list couldn't load. */
    val error: AppError? = null,
    /** Loading the next page failed; stop auto-loading until a refresh. */
    val pageFailed: Boolean = false,
    /** How many songs the whole library has, once the server has said. */
    val librarySize: Int? = null,
)

/** A row of albums on Home, like "Recently played". [type] is Navidrome's name for the list. */
data class AlbumShelf(val type: String, val title: String, val albums: List<Album> = emptyList())

/**
 * Home: rows of albums (recently played, most played, recently added, random), then every
 * song, page by page (never the whole library at once), with search and shuffle-everything.
 */
class HomeViewModel(
    private val repository: MusicRepository,
    private val player: PlayerConnection,
    private val showError: (AppError) -> Unit,
) : ViewModel() {
    var state by mutableStateOf(HomeUiState())
        private set

    /** What's typed in the search field. */
    val searchText = TextFieldState()

    /** The album rows, in the order they show. Empty rows are hidden. */
    var shelves by mutableStateOf(SHELVES)
        private set

    private var loadJob: Job? = null
    private var shelvesJob: Job? = null
    private var shelvesLoadedAt = 0L

    init {
        load(reset = true)
        loadShelves(SHELVES.map { it.type })
        loadLibrarySize()
        viewModelScope.launch {
            snapshotFlow { searchText.text.toString() }.drop(1).collect(::onQueryChange)
        }
    }

    private fun onQueryChange(query: String) {
        if (query == state.query) return
        state = state.copy(query = query)
        // Wait for a pause in typing before searching.
        load(reset = true, debounceMs = 300)
    }

    fun refresh() {
        state = state.copy(refreshing = true)
        load(reset = true)
        loadShelves(SHELVES.map { it.type })
        loadLibrarySize()
    }

    /** The library's size for Home's subtitle. An extra: if it fails, the subtitle counts what's loaded. */
    private fun loadLibrarySize() {
        viewModelScope.launch {
            val size = try {
                repository.librarySize()
            } catch (_: AppErrorException) {
                null
            }
            if (size != null && size > 0) state = state.copy(librarySize = size)
        }
    }

    /**
     * Coming back to Home: what you've played lately may have changed, so those rows are
     * fetched again (at most every 30 s). The random row stays put until you pull to refresh.
     */
    fun refreshPlayedShelves() {
        if (SystemClock.elapsedRealtime() - shelvesLoadedAt < 30_000) return
        loadShelves(listOf(RECENT, FREQUENT))
    }

    /** Fetches the rows of [types]; a row that fails keeps what it had (they're extras). */
    private fun loadShelves(types: List<String>) {
        shelvesJob?.cancel()
        shelvesLoadedAt = SystemClock.elapsedRealtime()
        shelvesJob = viewModelScope.launch {
            val fetched = types.map { type ->
                async {
                    type to try {
                        repository.albumList(type, SHELF_SIZE)
                    } catch (_: AppErrorException) {
                        null
                    }
                }
            }.awaitAll().toMap()
            shelves = shelves.map { shelf -> fetched[shelf.type]?.let { shelf.copy(albums = it) } ?: shelf }
        }
    }

    fun retry() {
        state = state.copy(error = null, loading = true)
        load(reset = true)
    }

    /** Called as the list nears its end. */
    fun loadMore() {
        if (state.loading || state.loadingMore || state.endReached || state.pageFailed || state.error != null) return
        load(reset = false)
    }

    /**
     * A song was tapped. In the library it plays from there through everything (shuffled
     * across the whole library if shuffle is on); in search results, through the results.
     */
    fun play(index: Int) {
        if (state.songsQuery.isBlank()) {
            player.playLibrary(genre = null, loaded = state.songs, startIndex = index)
        } else {
            player.playList(state.songs, index)
        }
    }

    /**
     * The shuffle button, which is about the whole library. Off: shuffle everything (keeping
     * the current song if the library is already playing). On: back to the library in order,
     * carrying on after the current song.
     */
    fun toggleShuffle(isOn: Boolean, source: QueueSource, nowPlayingId: String?) {
        val playingLibrary = source is QueueSource.Library && source.genre == null && nowPlayingId != null
        when {
            isOn -> {
                val index = if (state.songsQuery.isBlank()) state.songs.indexOfFirst { it.id == nowPlayingId } else -1
                player.setShuffle(false, inOrderFrom = if (index >= 0) index + 1 else 0)
            }
            playingLibrary -> player.setShuffle(true)
            else -> player.shuffleLibrary(genre = null)
        }
    }

    private fun load(reset: Boolean, debounceMs: Long = 0) {
        if (reset) loadJob?.cancel() else if (loadJob?.isActive == true) return
        val query = state.query
        val offset = if (reset) 0 else state.songs.size
        if (reset && !state.refreshing && state.songs.isEmpty()) {
            // Nothing on screen yet: show placeholders. Otherwise keep the current list
            // until the new one arrives, so typing in search doesn't make the list flicker.
            state = state.copy(loading = true, error = null)
        } else if (!reset) {
            state = state.copy(loadingMore = true)
        }
        loadJob = viewModelScope.launch {
            if (debounceMs > 0) delay(debounceMs)
            try {
                val page = repository.songs(query, offset, PAGE_SIZE)
                // Navidrome can repeat a song across page edges; keep each song once.
                val merged = if (reset) page else (state.songs + page).distinctBy { it.id }
                state = state.copy(
                    songs = merged,
                    songsQuery = query,
                    loading = false,
                    refreshing = false,
                    loadingMore = false,
                    endReached = page.size < PAGE_SIZE,
                    pageFailed = false,
                    error = null,
                )
            } catch (e: AppErrorException) {
                state = if (reset && (state.songs.isEmpty() || !state.refreshing)) {
                    state.copy(
                        songs = emptyList(),
                        songsQuery = query,
                        loading = false,
                        refreshing = false,
                        loadingMore = false,
                        error = e.error,
                    )
                } else {
                    // Keep what's on screen; just say what went wrong.
                    showError(e.error)
                    state.copy(loading = false, refreshing = false, loadingMore = false, pageFailed = !reset)
                }
            }
        }
    }

    private companion object {
        const val PAGE_SIZE = 100
        const val SHELF_SIZE = 15
        const val RECENT = "recent"
        const val FREQUENT = "frequent"
        val SHELVES = listOf(
            AlbumShelf(RECENT, "Recently played"),
            AlbumShelf(FREQUENT, "Most played"),
            AlbumShelf("newest", "Recently added"),
            AlbumShelf("random", "Random albums"),
        )
    }
}
