package com.madhava.zotify.ui.collection

import com.madhava.zotify.ui.components.CollectionSkeleton
import com.madhava.zotify.ui.theme.Motion
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.platform.LocalDensity
import com.madhava.zotify.ui.painterResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.madhava.zotify.R
import com.madhava.zotify.data.CoverSize
import com.madhava.zotify.data.Song
import com.madhava.zotify.playback.PlayerState
import com.madhava.zotify.playback.QueueSource
import com.madhava.zotify.ui.components.ScreenGutter
import com.madhava.zotify.ui.components.AlbumTile
import com.madhava.zotify.ui.components.AmbientGlow
import com.madhava.zotify.ui.components.BackButton
import com.madhava.zotify.ui.components.CompactTopBar
import com.madhava.zotify.ui.components.CoverArt
import com.madhava.zotify.ui.components.ErrorView
import com.madhava.zotify.ui.components.IconCircleButton
import com.madhava.zotify.ui.components.LoadingMore
import com.madhava.zotify.ui.components.LoadingView
import com.madhava.zotify.ui.components.MessageView
import com.madhava.zotify.ui.components.PrimaryButton
import com.madhava.zotify.ui.components.SectionTitle
import com.madhava.zotify.ui.components.ShuffleButton
import com.madhava.zotify.ui.components.SongRow
import com.madhava.zotify.ui.components.Shelf
import com.madhava.zotify.ui.components.rememberAnchor
import com.madhava.zotify.ui.components.StatusBarScrim
import com.madhava.zotify.ui.components.TopCornerButton
import com.madhava.zotify.ui.components.genreColor
import com.madhava.zotify.ui.components.pressable
import com.madhava.zotify.ui.components.rememberArtworkAccent
import com.madhava.zotify.ui.components.vividness
import com.madhava.zotify.ui.navigation.Route
import com.madhava.zotify.ui.playlists.PlaylistSpot
import com.madhava.zotify.ui.theme.LocalAccent
import com.madhava.zotify.ui.theme.ZColors

/** An album, playlist, artist or genre (or Liked Songs): big art, Play and Shuffle, then the songs. */
@Composable
fun CollectionScreen(
    viewModel: CollectionViewModel,
    route: Route,
    playerState: PlayerState,
    queueSource: QueueSource,
    shuffleStarting: Boolean,
    onOpen: (Route) -> Unit,
    onSongMore: (Song, PlaylistSpot?, at: Offset?) -> Unit,
    onPlaylistMenu: (id: String, name: String, at: Offset?) -> Unit,
    onBack: () -> Unit,
    onSignOut: () -> Unit,
    bottomPadding: Dp,
) {
    val state = viewModel.state
    val header = state.header
    val listState = rememberLazyListState()
    val density = LocalDensity.current
    val collapseAt = with(density) { 300.dp.toPx() }

    // Genre pages load more songs as you scroll.
    LaunchedEffect(listState) {
        snapshotFlow {
            val info = listState.layoutInfo
            (info.visibleItemsInfo.lastOrNull()?.index ?: 0) to info.totalItemsCount
        }.collect { (last, total) ->
            if (total > 0 && last >= total - 12) viewModel.loadMore()
        }
    }
    val collapsed by remember {
        derivedStateOf { listState.firstVisibleItemIndex > 0 || listState.firstVisibleItemScrollOffset > collapseAt }
    }
    val glowAlpha by remember {
        derivedStateOf {
            if (listState.firstVisibleItemIndex > 0) 0f else 1f - listState.firstVisibleItemScrollOffset / (collapseAt * 1.6f)
        }
    }

    // The page takes its color from the art (or, for a genre, the genre's color). A playlist
    // (and Liked Songs) glows in the playing song's color instead, like Home, so it changes
    // with every song.
    val artAccent by rememberArtworkAccent(header?.coverArtId)
    val songAccent = LocalAccent.current
    val songColored = route is Route.Playlist || route == Route.Liked
    val accent = when {
        route is Route.Genre -> genreColor(route.name)
        songColored && playerState.nowPlaying != null -> songAccent
        header?.kind == CollectionKind.Liked -> songAccent
        else -> artAccent
    }
    val topInset = WindowInsets.statusBars.asPaddingValues().calculateTopPadding()
    Box(
        Modifier
            .fillMaxSize()
            .background(ZColors.Black)
            .windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Horizontal)),
    ) {
        AmbientGlow(
            color = accent,
            strength = 0.5f * (0.45f + 0.55f * accent.vividness()),
            modifier = Modifier
                .fillMaxWidth()
                .height(560.dp)
                .graphicsLayer { alpha = glowAlpha.coerceIn(0f, 1f) },
        )

        LazyColumn(
            state = listState,
            contentPadding = PaddingValues(top = topInset + 56.dp, bottom = bottomPadding),
            modifier = Modifier.fillMaxSize(),
        ) {
            val error = state.error
            when {
                error != null -> item(key = "error") {
                    ErrorView(error, onRetry = viewModel::retry, onSignOut = onSignOut)
                }
                state.loading || header == null -> item(key = "loading") {
                    // Shapes of the page to come, which fade away as it arrives.
                    Box(Modifier.animateItem(fadeInSpec = null, placementSpec = null, fadeOutSpec = Motion.fadeOut(160))) {
                        CollectionSkeleton(round = route is Route.Artist)
                    }
                }
                else -> {
                    item(key = "header") {
                        // Lit up while this page's list is what's shuffling, like Home's button.
                        val shuffleOn = playerState.shuffle && playerState.nowPlaying != null &&
                            viewModel.isQueued(queueSource)
                        Header(
                            modifier = Modifier.animateItem(fadeInSpec = Motion.fadeIn(200), placementSpec = null, fadeOutSpec = null),
                            coverScroll = {
                                if (listState.firstVisibleItemIndex == 0) listState.firstVisibleItemScrollOffset.toFloat() else 0f
                            },
                            header = header,
                            route = route,
                            accent = accent,
                            canPlay = state.songs.isNotEmpty(),
                            shuffleOn = shuffleOn,
                            shuffleStarting = shuffleStarting && route is Route.Genre,
                            onPlay = viewModel::playAll,
                            onShuffle = {
                                viewModel.toggleShuffle(shuffleOn, queueSource, playerState.nowPlaying?.songId)
                            },
                            onOpenArtist = { id -> onOpen(Route.Artist(id)) },
                        )
                    }
                    if (state.songs.isEmpty()) {
                        item(key = "empty") {
                            if (route == Route.Liked) {
                                MessageView(
                                    icon = R.drawable.ic_favorite_border,
                                    title = "No liked songs yet",
                                    message = "Tap the heart in the player, or ⋯ on any song, and it shows up here.",
                                )
                            } else if (route is Route.Playlist) {
                                MessageView(
                                    icon = R.drawable.ic_playlist_add,
                                    title = "This playlist is empty",
                                    message = "Tap ⋯ on any song to add it here.",
                                )
                            } else {
                                MessageView(
                                    icon = R.drawable.ic_music_note,
                                    title = "No songs here",
                                    message = "Nothing to play yet.",
                                )
                            }
                        }
                    }
                    // Keyed by position too: a playlist can hold the same song twice.
                    itemsIndexed(state.songs, key = { index, song -> "$index-${song.id}" }) { index, song ->
                        val isCurrent = playerState.nowPlaying?.songId == song.id
                        SongRow(
                            // Rows fade in as they arrive.
                            modifier = Modifier.animateItem(fadeInSpec = Motion.fadeIn(200), placementSpec = null, fadeOutSpec = null),
                            song = song,
                            isCurrent = isCurrent,
                            isPlaying = isCurrent && playerState.isPlaying,
                            onClick = { viewModel.play(index) },
                            number = if (header.kind == CollectionKind.Album) song.track ?: (index + 1) else null,
                            onMore = { at ->
                                val spot = (route as? Route.Playlist)?.let { PlaylistSpot(it.id, header.title, index) }
                                onSongMore(song, spot, at)
                            },
                        )
                    }
                    if (state.loadingMore) item(key = "more") { LoadingMore() }
                    if (state.albums.isNotEmpty()) {
                        item(key = "albums") {
                            Shelf("Albums") {
                                items(state.albums, key = { it.id }) { album ->
                                    AlbumTile(
                                        album = album,
                                        showYear = true,
                                        onClick = { onOpen(Route.Album(album.id)) },
                                        modifier = Modifier.width(168.dp),
                                    )
                                }
                            }
                        }
                    }
                }
            }
        }

        StatusBarScrim()
        CompactTopBar(title = header?.title.orEmpty(), visible = collapsed && header != null)
        BackButton(onBack = onBack)
        // A playlist's menu (rename, delete), across from Back; it opens under the button.
        if (route is Route.Playlist && header != null) {
            val corner = rememberAnchor()
            TopCornerButton(
                icon = R.drawable.ic_more_horiz,
                contentDescription = "Playlist options",
                onClick = { onPlaylistMenu(route.id, header.title, corner.bottomEnd()) },
                modifier = Modifier.align(Alignment.TopEnd).padding(end = 8.dp).then(corner.modifier),
            )
        }
    }
}

@Composable
private fun Header(
    modifier: Modifier,
    /** How far the page has scrolled past the top, in pixels (read while drawing). */
    coverScroll: () -> Float,
    header: CollectionHeader,
    route: Route,
    accent: Color,
    canPlay: Boolean,
    shuffleOn: Boolean,
    shuffleStarting: Boolean,
    onPlay: () -> Unit,
    onShuffle: () -> Unit,
    onOpenArtist: (String) -> Unit,
) {
    Column(modifier.fillMaxWidth()) {
        val round = header.kind == CollectionKind.Artist
        val size = if (round) 210.dp else 236.dp
        Box(
            Modifier
                .fillMaxWidth()
                .padding(top = 4.dp)
                // As the page scrolls, the art drifts up slower than the page, sinking back
                // a little and fading, so the title slides over it.
                .graphicsLayer {
                    val scrolled = coverScroll()
                    val k = (scrolled / size.toPx()).coerceIn(0f, 1f)
                    translationY = scrolled * 0.45f
                    val scale = 1f - 0.12f * k
                    scaleX = scale
                    scaleY = scale
                    alpha = (1f - k * 1.2f).coerceIn(0f, 1f)
                },
            contentAlignment = Alignment.Center,
        ) {
            val shape = RoundedCornerShape(if (round) size / 2 else 14.dp)
            val shadow = Modifier.shadow(
                elevation = 30.dp,
                shape = shape,
                ambientColor = accent,
                spotColor = accent,
            )
            if (route is Route.Genre) {
                TileArt(color = genreColor(route.name), icon = R.drawable.ic_genre, modifier = shadow.size(size).clip(shape))
            } else if (header.kind == CollectionKind.Liked) {
                TileArt(color = accent, icon = R.drawable.ic_favorite, modifier = shadow.size(size).clip(shape))
            } else {
                CoverArt(
                    coverArtId = header.coverArtId,
                    size = size,
                    corner = if (round) size / 2 else 14.dp,
                    pixelSize = CoverSize.LARGE,
                    version = header.coverVersion,
                    placeholder = when (header.kind) {
                        CollectionKind.Artist -> R.drawable.ic_person
                        CollectionKind.Playlist -> R.drawable.ic_queue_music
                        else -> R.drawable.ic_album
                    },
                    modifier = shadow,
                )
            }
        }
        Column(Modifier.padding(start = ScreenGutter, end = ScreenGutter, top = 24.dp)) {
            Text(
                text = header.title,
                style = MaterialTheme.typography.displaySmall,
                color = ZColors.TextPrimary,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
            val artistId = header.artistId
            if (header.artistName != null) {
                Spacer(Modifier.height(8.dp))
                Text(
                    text = header.artistName,
                    style = MaterialTheme.typography.titleSmall,
                    color = ZColors.TextPrimary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = if (artistId != null) Modifier.pressable(onClick = { onOpenArtist(artistId) }) else Modifier,
                )
            }
            Spacer(Modifier.height(4.dp))
            Text(
                text = header.details,
                style = MaterialTheme.typography.bodySmall,
                color = ZColors.TextSecondary,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            if (canPlay) {
                Spacer(Modifier.height(20.dp))
                Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
                    PrimaryButton(
                        text = "Play",
                        icon = R.drawable.ic_play_arrow,
                        onClick = onPlay,
                        modifier = Modifier.weight(1f),
                    )
                    ShuffleButton(
                        on = shuffleOn,
                        loading = shuffleStarting,
                        onClick = onShuffle,
                        quiet = true,
                        modifier = Modifier.weight(1f),
                    )
                }
            }
            Spacer(Modifier.height(16.dp))
        }
    }
}

/** Art for a page without a cover (a genre, Liked Songs): [color], deepening toward the corner, with [icon]. */
@Composable
private fun TileArt(color: Color, icon: String, modifier: Modifier = Modifier, iconSize: Dp = 84.dp) {
    Box(
        modifier.drawBehind {
            drawRect(
                Brush.linearGradient(
                    listOf(color, lerp(color, Color.Black, 0.55f)),
                    start = Offset.Zero,
                    end = Offset(size.width, size.height),
                ),
            )
        },
        contentAlignment = Alignment.Center,
    ) {
        Icon(
            painter = painterResource(icon),
            contentDescription = null,
            tint = Color.White.copy(alpha = 0.9f),
            modifier = Modifier.size(iconSize),
        )
    }
}
