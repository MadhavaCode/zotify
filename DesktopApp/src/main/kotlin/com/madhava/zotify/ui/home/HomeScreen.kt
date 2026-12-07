package com.madhava.zotify.ui.home

import java.text.NumberFormat
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.IntOffset
import androidx.compose.animation.core.VisibilityThreshold
import com.madhava.zotify.ui.theme.Motion
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Spacer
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
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.runtime.getValue
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.madhava.zotify.R
import com.madhava.zotify.data.Song
import com.madhava.zotify.playback.PlayerState
import com.madhava.zotify.playback.QueueSource
import com.madhava.zotify.ui.components.ScreenGutter
import com.madhava.zotify.ui.components.SearchField
import com.madhava.zotify.ui.components.AlbumTile
import com.madhava.zotify.ui.components.AmbientGlow
import com.madhava.zotify.ui.components.CompactTopBar
import com.madhava.zotify.ui.components.ErrorView
import com.madhava.zotify.data.isNoConnection
import com.madhava.zotify.ui.components.LargeTitle
import com.madhava.zotify.ui.components.LoadingMore
import com.madhava.zotify.ui.components.MessageView
import com.madhava.zotify.ui.components.SectionTitle
import com.madhava.zotify.ui.components.ShuffleButton
import com.madhava.zotify.ui.components.SongRow
import com.madhava.zotify.ui.components.Shelf
import com.madhava.zotify.ui.components.LocalWideLists
import androidx.compose.animation.expandHorizontally
import androidx.compose.animation.shrinkHorizontally
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.geometry.Offset
import com.madhava.zotify.ui.components.SongRowSkeletons
import com.madhava.zotify.ui.components.StatusBarScrim
import com.madhava.zotify.ui.components.vividness
import com.madhava.zotify.ui.BackHandler
import androidx.compose.foundation.text.input.clearText
import com.madhava.zotify.ui.theme.LocalAccent
import com.madhava.zotify.ui.theme.ZColors

/** Home: search, shuffle everything, and every song in the library. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun HomeScreen(
    viewModel: HomeViewModel,
    playerState: PlayerState,
    queueSource: QueueSource,
    shuffleStarting: Boolean,
    username: String,
    server: String,
    onSongMore: (Song, at: Offset?) -> Unit,
    onOpenAlbum: (String) -> Unit,
    onSignOut: () -> Unit,
    onQuit: () -> Unit,
    bottomPadding: Dp,
    scrollToTop: Int,
    /** Goes up each time Ctrl+F asks for the search field. */
    focusSearch: Int,
    /** Goes up each time F5 asks for a fresh look at the library (the phone's pull to refresh). */
    refreshRequests: Int,
) {
    val state = viewModel.state
    val listState = rememberLazyListState()
    val wide = LocalWideLists.current
    val focus = LocalFocusManager.current

    // Esc: the first leaves the search field (it keeps the search), the next clears the search.
    BackHandler(enabled = state.query.isNotBlank()) { viewModel.searchText.clearText() }

    // Back on Home: "Recently played" and "Most played" may have changed.
    LaunchedEffect(Unit) { viewModel.refreshPlayedShelves() }

    // Scrolling the list puts the keyboard away.
    LaunchedEffect(listState) {
        snapshotFlow { listState.isScrollInProgress }.collect { if (it) focus.clearFocus() }
    }
    // Tapping Home while on Home goes back to the top.
    LaunchedEffect(scrollToTop) {
        if (scrollToTop > 0) listState.animateScrollToItem(0)
    }
    LaunchedEffect(refreshRequests) {
        if (refreshRequests > 0) viewModel.refresh()
    }
    // Ctrl+F: up to the search field, ready to type.
    val search = remember { FocusRequester() }
    LaunchedEffect(focusSearch) {
        if (focusSearch == 0) return@LaunchedEffect
        listState.animateScrollToItem(0)
        runCatching { search.requestFocus() }
    }
    // Load the next page when the list gets close to the end.
    LaunchedEffect(listState) {
        snapshotFlow {
            val info = listState.layoutInfo
            (info.visibleItemsInfo.lastOrNull()?.index ?: 0) to info.totalItemsCount
        }.collect { (last, total) ->
            if (total > 0 && last >= total - 12) viewModel.loadMore()
        }
    }

    // While typing, the list can still scroll everything above the keyboard.
    val imeBottom = WindowInsets.ime.asPaddingValues().calculateBottomPadding()
    val listBottom = maxOf(imeBottom + 16.dp, bottomPadding)

    // Collapse to a compact top bar once the big title scrolls away.
    val collapsed by remember { derivedStateOf { listState.firstVisibleItemIndex >= 1 } }
    // The glow fades as you scroll down.
    val glowAlpha by remember {
        derivedStateOf {
            if (listState.firstVisibleItemIndex > 1) 0f
            else 1f - (listState.firstVisibleItemIndex * 300 + listState.firstVisibleItemScrollOffset) / 700f
        }
    }
    // The shuffle button is about the whole library: it's "on" while that's what's shuffling.
    val shuffleOn = playerState.shuffle && queueSource is QueueSource.Library && queueSource.genre == null &&
        playerState.nowPlaying != null

    Box(
        Modifier
            .fillMaxSize()
            .background(ZColors.Black)
            // Keep clear of side navigation bars and cutouts in landscape.
            .windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Horizontal)),
    ) {
        val accent = LocalAccent.current
        AmbientGlow(
            color = accent,
            // Vivid covers get a stronger wash; muted ones stay subtle so it never looks muddy.
            strength = (if (playerState.nowPlaying != null) 0.40f else 0.18f) * (0.45f + 0.55f * accent.vividness()),
            modifier = Modifier
                .fillMaxWidth()
                .height(460.dp)
                .graphicsLayer { alpha = glowAlpha.coerceIn(0f, 1f) },
        )

        Box(Modifier.fillMaxSize()) {
            LazyColumn(
                state = listState,
                contentPadding = PaddingValues(
                    top = WindowInsets.statusBars.asPaddingValues().calculateTopPadding(),
                    bottom = listBottom,
                ),
                modifier = Modifier.fillMaxSize(),
            ) {
                item(key = "title") {
                    LargeTitle(
                        title = "Home",
                        subtitle = subtitleFor(state).orEmpty(),
                        trailing = { AccountButton(username = username, server = server, onSignOut = onSignOut, onQuit = onQuit) },
                    )
                }
                // A wide page has the search and Shuffle side by side; a narrow one stacks them (like the phone).
                val sideBySide = wide
                val showShuffle = state.query.isBlank() && state.error == null
                val shuffle: @Composable (Modifier) -> Unit = { modifier ->
                    ShuffleButton(
                        on = shuffleOn,
                        loading = shuffleStarting,
                        onClick = {
                            focus.clearFocus()
                            viewModel.toggleShuffle(shuffleOn, queueSource, playerState.nowPlaying?.songId)
                        },
                        modifier = modifier,
                    )
                }
                item(key = "search") {
                    // The same gap as under Library's title, so both pages line up.
                    Spacer(Modifier.height(28.dp))
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        SearchField(
                            state = viewModel.searchText,
                            placeholder = "Search songs, artists, albums",
                            focusRequester = search,
                            modifier = Modifier.weight(1f),
                        )
                        if (sideBySide) {
                            AnimatedVisibility(
                                visible = showShuffle,
                                enter = fadeIn(Motion.fadeIn(260)) + expandHorizontally(Motion.settle(IntSize.VisibilityThreshold)),
                                exit = fadeOut(Motion.fadeOut(150)) + shrinkHorizontally(Motion.settle(IntSize.VisibilityThreshold)),
                            ) {
                                // The search field keeps its own gutter on its right; this moves
                                // into it, leaving a 12 dp gap, and keeps the page's gutter after it.
                                shuffle(Modifier.offset(x = 12.dp - ScreenGutter).padding(end = ScreenGutter - 12.dp).width(SHUFFLE_WIDTH).height(52.dp))
                            }
                        }
                    }
                }
                item(key = "shuffle") {
                    if (!sideBySide) {
                        AnimatedVisibility(
                            visible = showShuffle,
                            enter = fadeIn(Motion.fadeIn(260)) + expandVertically(Motion.settle(IntSize.VisibilityThreshold)),
                            exit = fadeOut(Motion.fadeOut(150)) + shrinkVertically(Motion.settle(IntSize.VisibilityThreshold)),
                        ) {
                            shuffle(Modifier.fillMaxWidth().padding(start = ScreenGutter, end = ScreenGutter, top = 14.dp))
                        }
                    }
                    // Album rows bring their own space above (their titles).
                    val rowsFollow = state.query.isBlank() && viewModel.shelves.any { it.albums.isNotEmpty() }
                    Spacer(Modifier.height(if (rowsFollow) 0.dp else 24.dp))
                }

                // Rows of albums, then all songs (not while searching).
                val browsing = state.query.isBlank() && state.songsQuery.isBlank() && state.error == null
                if (browsing) {
                    viewModel.shelves.filter { it.albums.isNotEmpty() }.forEach { shelf ->
                        item(key = "shelf-${shelf.type}") {
                            // Shelves arrive on their own; they fade in, and the songs below glide down to make room.
                            AlbumShelfRow(shelf = shelf, onOpenAlbum = onOpenAlbum, modifier = Modifier.animateItem(
                                fadeInSpec = Motion.fadeIn(360),
                                placementSpec = Motion.settle(IntOffset.VisibilityThreshold),
                                fadeOutSpec = Motion.fadeOut(150),
                            ))
                        }
                    }
                    if (viewModel.shelves.any { it.albums.isNotEmpty() }) {
                        item(key = "songsTitle") {
                            SectionTitle("All songs", Modifier.animateItem(
                                fadeInSpec = Motion.fadeIn(360),
                                placementSpec = Motion.settle(IntOffset.VisibilityThreshold),
                                fadeOutSpec = Motion.fadeOut(150),
                            ))
                        }
                    }
                }

                val error = state.error
                when {
                    state.loading -> item(key = "skeleton") {
                        Box(Modifier.animateItem(fadeInSpec = null, placementSpec = null, fadeOutSpec = Motion.fadeOut(160))) {
                            SongRowSkeletons()
                        }
                    }
                    error != null -> item(key = "error") {
                        ErrorView(error, onRetry = viewModel::retry, onSignOut = onSignOut)
                    }
                    state.songs.isEmpty() && state.songsQuery.isNotBlank() -> item(key = "noResults") {
                        MessageView(
                            icon = R.drawable.ic_search_off,
                            title = "No results",
                            message = "Nothing matches “${state.songsQuery.trim()}”.",
                        )
                    }
                    state.songs.isEmpty() -> item(key = "empty") {
                        MessageView(
                            icon = R.drawable.ic_library_music,
                            title = "Your library is empty",
                            message = "Add music to Navidrome and it will show up here.",
                            actionText = "Refresh",
                            onAction = viewModel::retry,
                        )
                    }
                    else -> {
                        itemsIndexed(state.songs, key = { _, song -> song.id }) { index, song ->
                            val isCurrent = playerState.nowPlaying?.songId == song.id
                            SongRow(
                                song = song,
                                isCurrent = isCurrent,
                                isPlaying = isCurrent && playerState.isPlaying,
                                onClick = {
                                    focus.clearFocus()
                                    viewModel.play(index)
                                },
                                onMore = { at ->
                                    focus.clearFocus()
                                    onSongMore(song, at)
                                },
                                // Fade in as they arrive (a page, search results) and glide when the list shifts.
                                modifier = Modifier.animateItem(
                                    fadeInSpec = Motion.fadeIn(300),
                                    placementSpec = Motion.settle(IntOffset.VisibilityThreshold),
                                    fadeOutSpec = Motion.fadeOut(140),
                                ),
                            )
                        }
                        if (state.loadingMore) {
                            item(key = "more") { LoadingMore() }
                        }
                    }
                }
            }
        }

        StatusBarScrim()
        CompactTopBar(title = "Home", visible = collapsed)
    }
}

private fun subtitleFor(state: HomeUiState): String? {
    if (state.loading || state.error != null) return null
    val count = state.songs.size
    if (count == 0) return null // The empty / no-results message says it already.
    val plus = if (state.endReached) "" else "+"
    val total = state.librarySize
    return when {
        state.songsQuery.isNotBlank() -> if (count == 1) "1 result" else "$count$plus results"
        // The whole library, once the server has said how big it is ("4,126 songs").
        total != null -> if (total == 1) "1 song" else "${NumberFormat.getIntegerInstance().format(total)} songs"
        count == 1 -> "1 song"
        else -> "$count$plus songs"
    }
}

/** Shuffle's width beside the search field. */
private val SHUFFLE_WIDTH = 168.dp

/** One row of albums on Home, scrolling sideways. */
@Composable
private fun AlbumShelfRow(shelf: AlbumShelf, onOpenAlbum: (String) -> Unit, modifier: Modifier = Modifier) {
    Shelf(shelf.title, modifier) {
        items(shelf.albums, key = { it.id }) { album ->
            AlbumTile(
                album = album,
                onClick = { onOpenAlbum(album.id) },
                modifier = Modifier.width(168.dp),
            )
        }
    }
}
