package com.madhava.zotify.ui.library

import androidx.compose.ui.unit.IntOffset
import androidx.compose.animation.core.VisibilityThreshold
import com.madhava.zotify.ui.theme.Motion
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.lerp
import androidx.compose.foundation.layout.Column
import androidx.compose.ui.res.painterResource
import com.madhava.zotify.ui.components.ScreenGutter
import com.madhava.zotify.ui.components.SearchField
import com.madhava.zotify.ui.components.pressable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyGridScope
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.itemsIndexed
import androidx.compose.foundation.lazy.grid.rememberLazyGridState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.material3.pulltorefresh.PullToRefreshDefaults
import androidx.compose.material3.pulltorefresh.rememberPullToRefreshState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.madhava.zotify.R
import com.madhava.zotify.data.Artist
import com.madhava.zotify.downloads.DownloadWait
import com.madhava.zotify.downloads.LocalDownloads
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.madhava.zotify.ui.components.AlbumTile
import com.madhava.zotify.ui.components.AmbientGlow
import com.madhava.zotify.ui.components.CompactTopBar
import com.madhava.zotify.ui.components.ErrorView
import com.madhava.zotify.ui.components.FilterPill
import com.madhava.zotify.ui.components.GenreCard
import com.madhava.zotify.ui.components.GridSkeletons
import com.madhava.zotify.ui.components.LargeTitle
import com.madhava.zotify.ui.components.LoadingMore
import com.madhava.zotify.ui.components.MediaRow
import com.madhava.zotify.ui.components.MessageView
import com.madhava.zotify.ui.components.SongRowSkeletons
import com.madhava.zotify.ui.components.StatusBarScrim
import com.madhava.zotify.ui.components.songCount
import com.madhava.zotify.ui.navigation.Route
import com.madhava.zotify.ui.theme.LocalAccent
import com.madhava.zotify.ui.theme.ZColors

/** The Library tab: Playlists, Albums, Artists and Genres, picked with pills at the top. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun LibraryScreen(
    viewModel: LibraryViewModel,
    onOpen: (Route) -> Unit,
    onNewPlaylist: () -> Unit,
    likedCount: Int,
    onSignOut: () -> Unit,
    bottomPadding: Dp,
    scrollToTop: Int,
) {
    val section = viewModel.section
    val loader = viewModel.loader(section)
    val sectionState = loader.state
    val gridState = rememberLazyGridState()

    LaunchedEffect(scrollToTop) {
        if (scrollToTop > 0) gridState.animateScrollToItem(0)
    }
    // Albums load page by page as you scroll.
    LaunchedEffect(gridState, section) {
        if (section != LibrarySection.Albums) return@LaunchedEffect
        snapshotFlow {
            val info = gridState.layoutInfo
            (info.visibleItemsInfo.lastOrNull()?.index ?: 0) to info.totalItemsCount
        }.collect { (last, total) ->
            if (total > 0 && last >= total - 16) viewModel.albums.loadMore()
        }
    }
    val collapsed by remember { derivedStateOf { gridState.firstVisibleItemIndex >= 2 } }
    val artistQuery = viewModel.artistSearch.text.toString().trim()
    // Scrolling the list puts the keyboard away.
    val focus = LocalFocusManager.current
    LaunchedEffect(gridState) {
        snapshotFlow { gridState.isScrollInProgress }.collect { if (it) focus.clearFocus() }
    }

    Box(
        Modifier
            .fillMaxSize()
            .background(ZColors.Black)
            .windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Horizontal)),
    ) {
        AmbientGlow(
            color = LocalAccent.current,
            strength = 0.16f,
            modifier = Modifier.fillMaxWidth().height(360.dp),
        )

        val refreshState = rememberPullToRefreshState()
        PullToRefreshBox(
            isRefreshing = sectionState.refreshing,
            onRefresh = loader::refresh,
            state = refreshState,
            modifier = Modifier.fillMaxSize(),
            indicator = {
                PullToRefreshDefaults.Indicator(
                    state = refreshState,
                    isRefreshing = sectionState.refreshing,
                    containerColor = ZColors.Surface3,
                    color = ZColors.TextPrimary,
                    modifier = Modifier
                        .align(Alignment.TopCenter)
                        .statusBarsPadding(),
                )
            },
        ) {
            LazyVerticalGrid(
                columns = GridCells.Fixed(2),
                state = gridState,
                contentPadding = PaddingValues(
                    top = WindowInsets.statusBars.asPaddingValues().calculateTopPadding(),
                    // While typing, everything can still scroll up above the keyboard.
                    bottom = maxOf(WindowInsets.ime.asPaddingValues().calculateBottomPadding() + 16.dp, bottomPadding),
                ),
                verticalArrangement = Arrangement.spacedBy(0.dp),
                modifier = Modifier.fillMaxSize(),
            ) {
                fullWidth("title") {
                    LargeTitle(title = "Library", subtitle = subtitleFor(viewModel, section, artistQuery).orEmpty())
                }
                fullWidth("pills") {
                    Row(
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        modifier = Modifier
                            .fillMaxWidth()
                            .horizontalScroll(rememberScrollState())
                            .padding(start = ScreenGutter, end = ScreenGutter, top = 28.dp, bottom = 20.dp),
                    ) {
                        LibrarySection.entries.filter { it.shown }.forEach { entry ->
                            FilterPill(
                                text = entry.label,
                                selected = entry == section,
                                onClick = { viewModel.select(entry) },
                            )
                        }
                    }
                }
                if (section == LibrarySection.Artists) {
                    fullWidth("artistSearch") {
                        SearchField(
                            state = viewModel.artistSearch,
                            placeholder = "Search artists",
                            modifier = Modifier.padding(bottom = 12.dp),
                        )
                    }
                }
                sectionContent(viewModel, section, artistQuery, onOpen, onNewPlaylist, likedCount, onSignOut)
            }
        }

        StatusBarScrim()
        CompactTopBar(title = "Library", visible = collapsed)
    }
}

/**
 * One full-width row. Rows fade in as they arrive and out as they go, and glide when the
 * list shifts: switching pills cross-fades one list into the next, and filtering artists
 * closes the gaps smoothly.
 */
private fun LazyGridScope.fullWidth(key: String, content: @Composable () -> Unit) {
    item(key = key, span = { GridItemSpan(maxLineSpan) }) {
        Box(
            Modifier.animateItem(
                fadeInSpec = Motion.fadeIn(300),
                placementSpec = Motion.settle(IntOffset.VisibilityThreshold),
                fadeOutSpec = Motion.fadeOut(120),
            ),
        ) {
            content()
        }
    }
}

/** Two tiles per row with even gutters: [index] says which side this one is on. */
private fun Modifier.gridTilePadding(index: Int) =
    if (index % 2 == 0) {
        padding(start = ScreenGutter, end = 8.dp, bottom = 26.dp)
    } else {
        padding(start = 8.dp, end = ScreenGutter, bottom = 26.dp)
    }

private fun LazyGridScope.sectionContent(
    viewModel: LibraryViewModel,
    section: LibrarySection,
    artistQuery: String,
    onOpen: (Route) -> Unit,
    onNewPlaylist: () -> Unit,
    likedCount: Int,
    onSignOut: () -> Unit,
) {
    val loader = viewModel.loader(section)
    val state = loader.state
    val error = state.error
    when {
        // Pinned at the top, and always there (Downloads works with no connection).
        section == LibrarySection.Playlists -> {
            fullWidth("newPlaylist") { NewPlaylistRow(onClick = onNewPlaylist) }
            fullWidth("liked") { LikedSongsRow(count = likedCount, onClick = { onOpen(Route.Liked) }) }
            fullWidth("downloads") { DownloadsRow(onClick = { onOpen(Route.Downloads) }) }
            when {
                error != null -> fullWidth("error-$section") {
                    ErrorView(error, onRetry = loader::retry, onSignOut = onSignOut)
                }
                !state.loaded -> fullWidth("loading-$section") { SongRowSkeletons(count = 6) }
                state.items.isEmpty() -> fullWidth("empty-$section") { EmptySection(section, onRetry = loader::refresh) }
                else -> viewModel.playlists.state.items.forEach { playlist ->
                    fullWidth("pl-${playlist.id}") {
                        MediaRow(
                            coverArtId = playlist.coverArtId,
                            title = playlist.name,
                            subtitle = "Playlist · ${songCount(playlist.songCount)}",
                            placeholder = R.drawable.ic_queue_music,
                            coverVersion = playlist.changed,
                            onClick = { onOpen(Route.Playlist(playlist.id)) },
                        )
                    }
                }
            }
        }
        error != null -> fullWidth("error-$section") {
            ErrorView(error, onRetry = loader::retry, onSignOut = onSignOut)
        }
        !state.loaded -> fullWidth("loading-$section") {
            when (section) {
                LibrarySection.Albums, LibrarySection.Genres -> GridSkeletons()
                else -> SongRowSkeletons()
            }
        }
        state.items.isEmpty() -> fullWidth("empty-$section") { EmptySection(section, onRetry = loader::refresh) }
        else -> when (section) {
            LibrarySection.Playlists -> Unit // handled above
            LibrarySection.Albums -> {
                itemsIndexed(viewModel.albums.state.items, key = { _, album -> "al-${album.id}" }) { index, album ->
                    AlbumTile(
                        album = album,
                        onClick = { onOpen(Route.Album(album.id)) },
                        modifier = Modifier.gridTilePadding(index),
                    )
                }
                if (state.loadingMore) fullWidth("albums-more") { LoadingMore() }
            }
            LibrarySection.Artists -> {
                val artists = matchingArtists(viewModel, artistQuery)
                if (artists.isEmpty()) {
                    fullWidth("noArtists") {
                        MessageView(
                            icon = R.drawable.ic_search_off,
                            title = "No results",
                            message = "No artist matches “$artistQuery”.",
                        )
                    }
                }
                artists.forEach { artist ->
                    fullWidth("ar-${artist.id}") {
                        MediaRow(
                            coverArtId = artist.coverArtId,
                            title = artist.name,
                            subtitle = if (artist.albumCount == 1) "Artist · 1 album" else "Artist · ${artist.albumCount} albums",
                            round = true,
                            placeholder = R.drawable.ic_person,
                            onClick = { onOpen(Route.Artist(artist.id)) },
                        )
                    }
                }
            }
            LibrarySection.Genres -> itemsIndexed(viewModel.genres.state.items, key = { _, genre -> "g-${genre.name}" }) { index, genre ->
                GenreCard(
                    name = genre.name,
                    songs = genre.songCount,
                    onClick = { onOpen(Route.Genre(genre.name, genre.songCount)) },
                    modifier = Modifier.gridTilePadding(index).fillMaxWidth(),
                )
            }
        }
    }
}

@Composable
private fun EmptySection(section: LibrarySection, onRetry: () -> Unit) {
    when (section) {
        LibrarySection.Playlists -> MessageView(
            icon = R.drawable.ic_queue_music,
            title = "No playlists yet",
            message = "Make one above, or tap ⋯ on any song to add it to a new playlist. They're saved to Navidrome.",
        )
        LibrarySection.Albums -> MessageView(
            icon = R.drawable.ic_album,
            title = "No albums yet",
            message = "Add music to Navidrome and its albums will show up here.",
            actionText = "Refresh",
            onAction = onRetry,
        )
        LibrarySection.Artists -> MessageView(
            icon = R.drawable.ic_person,
            title = "No artists yet",
            message = "Add music to Navidrome and its artists will show up here.",
            actionText = "Refresh",
            onAction = onRetry,
        )
        LibrarySection.Genres -> MessageView(
            icon = R.drawable.ic_genre,
            title = "No genres yet",
            message = "Genres come from the genre tag in your music files. Once songs are tagged (like Rap or Anime), they show up here.",
            actionText = "Refresh",
            onAction = onRetry,
        )
    }
}

/** The artists whose name contains [query] (all of them while it's empty). */
private fun matchingArtists(viewModel: LibraryViewModel, query: String): List<Artist> {
    val all = viewModel.artists.state.items
    return if (query.isEmpty()) all else all.filter { it.name.contains(query, ignoreCase = true) }
}

private fun subtitleFor(viewModel: LibraryViewModel, section: LibrarySection, artistQuery: String): String? {
    val state = viewModel.loader(section).state
    if (!state.loaded || state.items.isEmpty()) return null
    if (section == LibrarySection.Artists && artistQuery.isNotEmpty()) {
        val found = matchingArtists(viewModel, artistQuery).size
        return when (found) {
            0 -> null // The "No results" message says it already.
            1 -> "1 result"
            else -> "$found results"
        }
    }
    val count = state.items.size
    val plus = if (state.endReached) "" else "+"
    return when (section) {
        LibrarySection.Playlists -> if (count == 1) "1 playlist" else "$count playlists"
        LibrarySection.Albums -> if (count == 1) "1 album" else "$count$plus albums"
        LibrarySection.Artists -> if (count == 1) "1 artist" else "$count artists"
        LibrarySection.Genres -> if (count == 1) "1 genre" else "$count genres"
    }
}

/** "New playlist", at the top of your playlists. */
@Composable
private fun NewPlaylistRow(onClick: () -> Unit) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 8.dp)
            .pressable(onClick = onClick, pressedScale = 0.985f)
            .padding(horizontal = 16.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(
            Modifier
                .size(60.dp)
                .clip(RoundedCornerShape(8.dp))
                .background(ZColors.Surface2)
                .border(1.dp, ZColors.Hairline, RoundedCornerShape(8.dp)),
            contentAlignment = Alignment.Center,
        ) {
            Icon(painterResource(R.drawable.ic_add), contentDescription = null, tint = ZColors.TextPrimary, modifier = Modifier.size(30.dp))
        }
        Spacer(Modifier.width(14.dp))
        Text("New playlist", style = MaterialTheme.typography.titleMedium, color = ZColors.TextPrimary)
    }
}

/** "Liked Songs", pinned under "New playlist": a heart on the accent color. */
@Composable
private fun LikedSongsRow(count: Int, onClick: () -> Unit) {
    val accent = LocalAccent.current
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 8.dp)
            .pressable(onClick = onClick, pressedScale = 0.985f)
            .padding(horizontal = 16.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(
            Modifier
                .size(60.dp)
                .clip(RoundedCornerShape(8.dp))
                .background(Brush.linearGradient(listOf(accent, lerp(accent, Color.Black, 0.55f)))),
            contentAlignment = Alignment.Center,
        ) {
            Icon(painterResource(R.drawable.ic_favorite), contentDescription = null, tint = Color.White.copy(alpha = 0.92f), modifier = Modifier.size(28.dp))
        }
        Spacer(Modifier.width(14.dp))
        Column {
            Text("Liked Songs", style = MaterialTheme.typography.titleMedium, color = ZColors.TextPrimary)
            Text("Playlist · ${songCount(count)}", style = MaterialTheme.typography.bodySmall, color = ZColors.TextSecondary)
        }
    }
}

/**
 * "Downloads", pinned under Liked Songs: what's downloaded, which plays with no connection.
 * Says so while songs are downloading.
 */
@Composable
private fun DownloadsRow(onClick: () -> Unit) {
    val accent = LocalAccent.current
    val downloads = LocalDownloads.current ?: return
    val summary by downloads.summary.collectAsStateWithLifecycle()
    val subtitle = when {
        summary.active > 0 && summary.waiting == DownloadWait.None -> "Downloading ${songCount(summary.active)}"
        summary.active > 0 -> "Waiting to download ${songCount(summary.active)}"
        else -> "Downloaded · ${songCount(summary.songCount)}"
    }
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 8.dp)
            .pressable(onClick = onClick, pressedScale = 0.985f)
            .padding(horizontal = 16.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(
            Modifier
                .size(60.dp)
                .clip(RoundedCornerShape(8.dp))
                .background(Brush.linearGradient(listOf(lerp(accent, Color.Black, 0.35f), lerp(accent, Color.Black, 0.8f)))),
            contentAlignment = Alignment.Center,
        ) {
            Icon(painterResource(R.drawable.ic_download), contentDescription = null, tint = Color.White.copy(alpha = 0.92f), modifier = Modifier.size(30.dp))
        }
        Spacer(Modifier.width(14.dp))
        Column {
            Text("Downloads", style = MaterialTheme.typography.titleMedium, color = ZColors.TextPrimary)
            Text(subtitle, style = MaterialTheme.typography.bodySmall, color = ZColors.TextSecondary)
        }
    }
}
