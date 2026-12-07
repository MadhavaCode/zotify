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

data class CollectionUiState(
    val header: CollectionHeader? = null,
    val songs: List<Song> = emptyList(),
    /** An artist's albums. */
    val albums: List<Album> = emptyList(),
    /** Downloads: the albums and playlists downloaded whole ([songs] are the ones downloaded on their own). */
    val downloadGroups: List<DownloadGroup> = emptyList(),
    /** A downloaded album or playlist that's no longer in Downloads (the page closes). */
    val gone: Boolean = false,
    val loading: Boolean = true,
    val error: AppError? = null,
    val loadingMore: Boolean = false,
    val endReached: Boolean = true,
    val pageFailed: Boolean = false,
)

/**
 * An album, playlist, artist or genre page: its songs, with Play and Shuffle.
 * Albums, playlists and artists are queued in full; a genre can be huge, so it loads page
 * by page and plays like the library (fed in batches, shuffled across the whole genre).
 */
class CollectionViewModel(
    private val route: Route,
    private val repository: MusicRepository,
    private val player: PlayerConnection,
    playlistEditor: PlaylistEditor,
    private val favorites: Favorites,
    private val downloads: Downloads,
    private val showError: (AppError) -> Unit,
) : ViewModel() {
    var state by mutableStateOf(CollectionUiState())
        private set

    private val genre = (route as? Route.Genre)?.name

    /** Names this page's list in the play queue, so the page knows when it's the one playing. */
    private val listKey = when (route) {
        is Route.Album -> "album:${route.id}"
        is Route.Playlist -> "playlist:${route.id}"
        is Route.Artist -> "artist:${route.id}"
        Route.Liked -> "liked"
        Route.Downloads -> "downloads"
        is Route.DownloadedCollection -> "downloaded:${route.key}"
        else -> null
    }

    private var job: Job? = null

    init {
        if (route == Route.Downloads) {
            // Straight from the phone: shows with no connection, and follows every download.
            viewModelScope.launch {
                combine(downloads.ready, downloads.library, downloads.summary) { ready, library, summary ->
                    if (ready) downloadsState(library, summary) else CollectionUiState()
                }.collect { state = it }
            }
        } else if (route is Route.DownloadedCollection) {
            viewModelScope.launch {
                combine(downloads.ready, downloads.library) { ready, library ->
                    if (ready) downloadedState(library.group(route.key)) else CollectionUiState()
                }.collect { state = it }
            }
        } else {
            load()
        }
        // A playlist page shows the playlist as it is on the server after every change.
        if (route is Route.Playlist) {
            viewModelScope.launch {
                playlistEditor.changes.collect { load(quiet = true) }
            }
        }
        // Liked Songs follows every like and unlike, wherever it was made.
        if (route == Route.Liked) {
            viewModelScope.launch {
                favorites.changes.collect { load(quiet = true) }
            }
        }
    }

    fun retry() {
        if (route == Route.Downloads || route is Route.DownloadedCollection) return
        state = state.copy(error = null, loading = true)
        load()
    }

    /** A song was tapped: play the collection from there (shuffle stays as it is). */
    fun play(index: Int) {
        val songs = state.songs
        when {
            genre != null -> player.playLibrary(genre, songs, index)
            // Downloads: a song from the ones downloaded on their own plays those.
            route == Route.Downloads -> player.playList(songs, index, key = SONGS_LIST_KEY)
            else -> player.playList(songs, index, key = listKey)
        }
    }

    /** What Play and Shuffle play: the page's songs (in Downloads, everything in it). */
    private fun wholeList(): List<Song> =
        if (route == Route.Downloads) downloads.library.value.playOrder() else state.songs

    /** Play from the first song, in order. */
    fun playAll() {
        val songs = wholeList()
        if (songs.isEmpty()) return
        if (genre != null) {
            player.playLibrary(genre, songs, 0, shuffle = false)
        } else {
            player.playList(songs, 0, shuffle = false, key = listKey)
        }
    }

    /** Shuffle the whole collection (for a genre, every song in it, not just those loaded). */
    fun shuffleAll() {
        val songs = wholeList()
        if (songs.isEmpty()) return
        if (genre != null) player.shuffleLibrary(genre) else player.playList(songs, -1, shuffle = true, key = listKey)
    }

    /** Whether the play queue is this page's list (or, for a genre, this genre). */
    fun isQueued(source: QueueSource): Boolean = when (source) {
        is QueueSource.WholeList -> listKey != null && source.key == listKey
        is QueueSource.Library -> genre != null && source.genre == genre
    }

    /**
     * The shuffle button, like the one on Home. On: back to this list in order, carrying on
     * from the song that's playing. Off: shuffle this list (keeping the current song if
     * it's already playing).
     */
    fun toggleShuffle(isOn: Boolean, source: QueueSource, nowPlayingId: String?) {
        val songs = wholeList()
        when {
            isOn -> {
                val index = songs.indexOfFirst { it.id == nowPlayingId }
                player.setShuffle(false, inOrderFrom = if (index >= 0) index + 1 else 0)
            }
            nowPlayingId != null && isQueued(source) -> player.setShuffle(true)
            else -> shuffleAll()
        }
    }

    /** Genre pages load more songs as you scroll. */
    fun loadMore() {
        val s = state
        if (genre == null || s.loading || s.loadingMore || s.endReached || s.pageFailed || job?.isActive == true) return
        state = s.copy(loadingMore = true)
        job = viewModelScope.launch {
            try {
                val page = repository.songsByGenre(genre, s.songs.size, GENRE_PAGE)
                state = state.copy(
                    songs = (state.songs + page).distinctBy { it.id },
                    loadingMore = false,
                    endReached = page.size < GENRE_PAGE,
                )
            } catch (e: AppErrorException) {
                showError(e.error)
                state = state.copy(loadingMore = false, pageFailed = true)
            }
        }
    }

    /** [quiet]: refreshing what's already shown; a failure quietly keeps it. */
    private fun load(quiet: Boolean = false) {
        job?.cancel()
        job = viewModelScope.launch {
            state = try {
                when (route) {
                    is Route.Album -> {
                        val details = repository.album(route.id)
                        val album = details.album
                        CollectionUiState(
                            header = CollectionHeader(
                                kind = CollectionKind.Album,
                                title = album.name,
                                coverArtId = album.coverArtId,
                                artistName = album.artist,
                                artistId = album.artistId?.takeIf { it.isNotBlank() },
                                details = detailsLine(
                                    CollectionKind.Album.label,
                                    album.year?.toString(),
                                    details.songs.size,
                                    album.durationSeconds.takeIf { it > 0 } ?: details.songs.sumOf { it.durationSeconds },
                                ),
                            ),
                            songs = details.songs,
                            loading = false,
                        )
                    }
                    is Route.Playlist -> {
                        val details = repository.playlist(route.id)
                        val playlist = details.playlist
                        CollectionUiState(
                            header = CollectionHeader(
                                kind = CollectionKind.Playlist,
                                title = playlist.name,
                                coverArtId = playlist.coverArtId,
                                coverVersion = playlist.changed,
                                details = detailsLine(
                                    CollectionKind.Playlist.label,
                                    null,
                                    details.songs.size,
                                    playlist.durationSeconds.takeIf { it > 0 } ?: details.songs.sumOf { it.durationSeconds },
                                ),
                            ),
                            songs = details.songs,
                            loading = false,
                        )
                    }
                    is Route.Artist -> {
                        val details = repository.artist(route.id)
                        val albums = details.albums.size
                        CollectionUiState(
                            header = CollectionHeader(
                                kind = CollectionKind.Artist,
                                title = details.artist.name,
                                coverArtId = details.artist.coverArtId,
                                details = listOf(
                                    CollectionKind.Artist.label,
                                    if (albums == 1) "1 album" else "$albums albums",
                                    songCount(details.songs.size),
                                ).joinToString(" · "),
                            ),
                            songs = details.songs,
                            albums = details.albums,
                            loading = false,
                        )
                    }
                    is Route.Genre -> {
                        val page = repository.songsByGenre(route.name, 0, GENRE_PAGE)
                        CollectionUiState(
                            header = CollectionHeader(
                                kind = CollectionKind.Genre,
                                title = route.name,
                                coverArtId = null,
                                details = listOf(CollectionKind.Genre.label, songCount(route.songCount)).joinToString(" · "),
                            ),
                            songs = page,
                            loading = false,
                            endReached = page.size < GENRE_PAGE,
                        )
                    }
                    Route.Liked -> {
                        val songs = repository.likedSongs()
                        favorites.loadedFromServer(songs.map { it.id })
                        CollectionUiState(
                            header = CollectionHeader(
                                kind = CollectionKind.Liked,
                                title = "Liked Songs",
                                coverArtId = null,
                                details = detailsLine(
                                    CollectionKind.Liked.label,
                                    null,
                                    songs.size,
                                    songs.sumOf { it.durationSeconds },
                                ),
                            ),
                            songs = songs,
                            loading = false,
                        )
                    }
                    Route.Home, Route.Library, Route.Downloads, is Route.DownloadedCollection -> CollectionUiState(loading = false)
                }
            } catch (e: AppErrorException) {
                if (quiet && state.header != null) {
                    // Keep showing what's there. (E.g. the playlist was just deleted and
                    // this page is closing; the change itself reports its own errors.)
                    state
                } else {
                    state.copy(loading = false, error = e.error)
                }
            }
        }
    }

    /** Downloads: its albums and playlists, then the songs downloaded on their own. */
    private fun downloadsState(library: DownloadLibrary, summary: DownloadSummary) = CollectionUiState(
        header = CollectionHeader(
            kind = CollectionKind.Downloads,
            title = "Downloads",
            coverArtId = null,
            details = listOfNotNull(
                listOfNotNull(songCount(summary.songCount), totalDuration(summary.durationSeconds)).joinToString(", "),
                summary.bytes.takeIf { summary.songCount > 0 }?.let(::formatBytes),
            ).joinToString(" · "),
        ),
        songs = library.singles.map { it.song },
        downloadGroups = library.groups,
        loading = false,
    )

    /** A downloaded album or playlist, as it was downloaded. */
    private fun downloadedState(group: DownloadGroup?): CollectionUiState {
        if (group == null) return CollectionUiState(loading = false, gone = true)
        val kind = when (group.kind) {
            GroupKind.Album -> CollectionKind.Album
            GroupKind.Playlist -> CollectionKind.Playlist
            GroupKind.Liked -> CollectionKind.Liked
        }
        return CollectionUiState(
            header = CollectionHeader(
                kind = kind,
                title = group.title,
                coverArtId = group.coverArtId,
                coverVersion = group.coverVersion,
                artistName = group.subtitle,
                details = detailsLine(kind.label, null, group.songs.size, group.songs.sumOf { it.durationSeconds }),
            ),
            songs = group.songs,
            loading = false,
        )
    }

    private fun detailsLine(kind: String, year: String?, songs: Int, seconds: Int): String {
        val length = listOfNotNull(songCount(songs), totalDuration(seconds)).joinToString(", ")
        return listOfNotNull(kind, year, length).joinToString(" · ")
    }

    private companion object {
        const val GENRE_PAGE = 100
        /** The songs downloaded on their own, played from Downloads. */
        const val SONGS_LIST_KEY = "downloads:songs"
    }
}

/** "84 MB", "1.2 GB": how much room something takes on the phone. */
fun formatBytes(bytes: Long): String {
    val mb = bytes / (1024.0 * 1024.0)
    return when {
        mb >= 1024 -> "%.1f GB".format(mb / 1024)
        mb >= 10 -> "%.0f MB".format(mb)
        mb >= 0.1 -> "%.1f MB".format(mb)
        else -> "0 MB"
    }
}
