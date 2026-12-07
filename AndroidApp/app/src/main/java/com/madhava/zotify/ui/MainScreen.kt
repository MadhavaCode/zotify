package com.madhava.zotify.ui

import androidx.compose.foundation.layout.offset
import androidx.compose.animation.core.animateDpAsState
import android.Manifest
import android.content.pm.PackageManager
import android.os.Build
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.VisibilityThreshold
import androidx.compose.animation.core.FastOutLinearInEasing
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.LinearOutSlowInEasing
import androidx.compose.animation.core.tween
import androidx.compose.animation.expandVertically
import androidx.compose.animation.scaleIn
import androidx.compose.animation.shrinkVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.animation.slideOutVertically
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.CompositingStrategy
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import androidx.core.content.ContextCompat
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewmodel.compose.LocalViewModelStoreOwner
import androidx.lifecycle.viewmodel.compose.viewModel
import com.madhava.zotify.AppContainer
import com.madhava.zotify.data.AppError
import com.madhava.zotify.data.Credentials
import com.madhava.zotify.downloads.LocalDownloads
import com.madhava.zotify.playback.PlayerState
import com.madhava.zotify.playback.QueueSource
import com.madhava.zotify.ui.collection.CollectionScreen
import com.madhava.zotify.ui.collection.CollectionViewModel
import com.madhava.zotify.ui.components.BottomBar
import com.madhava.zotify.ui.components.BottomBarHeight
import com.madhava.zotify.ui.components.MiniPlayer
import com.madhava.zotify.ui.components.PlayerCard
import com.madhava.zotify.ui.components.PlayerCardController
import com.madhava.zotify.ui.components.UpNextActions
import com.madhava.zotify.ui.components.Toast
import com.madhava.zotify.ui.components.ToastMessage
import com.madhava.zotify.ui.home.HomeScreen
import com.madhava.zotify.ui.home.HomeViewModel
import com.madhava.zotify.ui.library.LibraryScreen
import com.madhava.zotify.ui.library.LibraryViewModel
import com.madhava.zotify.ui.navigation.BackStackEntry
import com.madhava.zotify.ui.navigation.Navigator
import com.madhava.zotify.ui.navigation.Route
import com.madhava.zotify.ui.navigation.Tab
import com.madhava.zotify.ui.playlists.PlaylistActions
import com.madhava.zotify.ui.playlists.PlaylistOverlays
import com.madhava.zotify.ui.theme.LocalCovered
import com.madhava.zotify.ui.theme.Motion
import com.madhava.zotify.ui.theme.ZColors
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.launch

/** Navigation and the one message slot shared by every screen. Outlives rotation. */
class MainViewModel(private val container: AppContainer) : ViewModel() {
    val navigator = Navigator()

    var toast by mutableStateOf<ToastMessage?>(null)
        private set

    fun showError(error: AppError) {
        toast = ToastMessage(error)
    }

    fun show(message: ToastMessage) {
        toast = message
    }

    /** Creating playlists and adding songs to them, from any screen. */
    val playlistActions = PlaylistActions(
        scope = viewModelScope,
        editor = container.playlists,
        repository = container.repository,
        downloads = container.downloads,
        toast = ::show,
        onDeleted = { id -> navigator.close(Route.Playlist(id)) },
    )

    /** Called after [message] has been on screen; clears it unless a newer one replaced it. */
    fun toastShown(message: ToastMessage) {
        if (toast === message) toast = null
    }

    fun signOut() {
        container.player.stopAndClear()
        container.favorites.clear()
        viewModelScope.launch { container.session.signOut() }
    }

    override fun onCleared() {
        navigator.clear()
    }
}

/**
 * The signed-in app: the current screen, and along the bottom the mini player and the
 * Home / Library tab bar. The tab bar keeps songs clear of the phone's own navigation buttons.
 */
@Composable
fun MainScreen(container: AppContainer, credentials: Credentials, viewModel: MainViewModel) {
    val navigator = viewModel.navigator
    val playerState by container.player.state.collectAsStateWithLifecycle()
    val queueSource by container.queue.source.collectAsStateWithLifecycle()
    val shuffleStarting by container.queue.starting.collectAsStateWithLifecycle()
    val likedIds by container.favorites.ids.collectAsStateWithLifecycle()
    val upNextActions = remember(container) {
        UpNextActions(
            onPlay = container.queue::playUpNext,
            onMove = container.queue::moveUpNext,
            onRemove = container.queue::removeUpNext,
            onUndo = container.queue::undoRemove,
        )
    }

    // Problems while feeding the queue (e.g. shuffle couldn't reach the server).
    LaunchedEffect(Unit) {
        container.queue.errors.collect(viewModel::showError)
    }
    // Songs skipped because they aren't downloaded and there's no connection.
    LaunchedEffect(Unit) {
        container.queue.notices.collect { viewModel.show(ToastMessage(it, isError = false)) }
    }
    // A downloaded album or playlist taken out of Downloads: its page (opened from there) closes.
    LaunchedEffect(Unit) {
        combine(container.downloads.ready, container.downloads.library) { ready, library -> ready to library }
            .collect { (ready, library) ->
                if (!ready) return@collect
                navigator.closeWhere { it is Route.DownloadedCollection && library.group(it.key) == null }
            }
    }
    // Your liked songs (for the hearts), fetched once you're in; a like that failed to save.
    LaunchedEffect(Unit) {
        container.favorites.refresh()
        container.favorites.errors.collect(viewModel::showError)
    }
    AskForNotificationsWhenMusicStarts(playing = playerState.playWhenReady)

    BackHandler(enabled = navigator.depth > 1 || navigator.tab != Tab.Home) {
        navigator.back()
    }

    val showMiniPlayer = playerState.nowPlaying != null
    // The player card, which grows out of the mini player (tap it, or pull it up).
    val cardScope = rememberCoroutineScope()
    val card = remember { PlayerCardController(cardScope) }
    LaunchedEffect(showMiniPlayer) { if (!showMiniPlayer) card.reset() }
    // Fully open and still: what's behind it holds still and is kept as one picture.
    val covered = card.settled
    val navBottom = WindowInsets.navigationBars.asPaddingValues().calculateBottomPadding()
    // Room at the bottom of every list for the tab bar and mini player.
    val bottomPadding = navBottom + BottomBarHeight + (if (showMiniPlayer) 80.dp else 0.dp) + 36.dp

    CompositionLocalProvider(LocalDownloads provides container.downloads) {
    Box(Modifier.fillMaxSize().background(ZColors.Black)) {
        // Everything behind the player card. While the card is open it holds still and is
        // kept as one finished picture, so the card's animations only redraw the card.
        Box(
            Modifier
                .fillMaxSize()
                .graphicsLayer {
                    compositingStrategy = if (covered) CompositingStrategy.Offscreen else CompositingStrategy.Auto
                },
        ) {
            CompositionLocalProvider(LocalCovered provides covered) {
                val saveableState = rememberSaveableStateHolder()
                val entry = navigator.current

                AnimatedContent(
                    targetState = entry,
                    contentKey = { it.id },
                    transitionSpec = {
                        // Pages are always solid: nothing is ever see-through, so there's never a
                        // double image. Going deeper, the new page slides in over the old one,
                        // which drifts back and darkens into the black behind it; going back, the
                        // top page slides away and the one below comes back up out of the dark.
                        // Springs, so a tap mid-way carries on smoothly from wherever it is.
                        val travel = Motion.page(IntOffset.VisibilityThreshold)
                        when (navigator.lastMove) {
                            // Tabs: a clean fade-through. The old one is gone before the new one rises in.
                            Navigator.Move.Tab ->
                                (fadeIn(Motion.fadeIn(220, delayMillis = 90)) + scaleIn(Motion.fadeIn(300, delayMillis = 90), initialScale = 0.97f)) togetherWith
                                    fadeOut(tween(90, easing = LinearEasing))
                            Navigator.Move.Forward ->
                                slideInHorizontally(travel) { it } togetherWith
                                    (slideOutHorizontally(travel) { -it / 4 } + fadeOut(tween(220, easing = FastOutLinearInEasing), targetAlpha = 0.25f))
                            Navigator.Move.Back ->
                                ((slideInHorizontally(travel) { -it / 4 } + fadeIn(tween(220, easing = LinearOutSlowInEasing), initialAlpha = 0.25f)) togetherWith
                                    slideOutHorizontally(travel) { it })
                                    .apply { targetContentZIndex = -1f }
                        }
                    },
                    label = "screens",
                    modifier = Modifier.fillMaxSize(),
                ) { shown ->
                    // Once a screen has left for good (popped), let its data and scroll position go.
                    DisposableEffect(shown) {
                        onDispose {
                            if (!navigator.contains(shown)) {
                                shown.viewModelStore.clear()
                                saveableState.removeState(shown.id)
                            }
                        }
                    }
                    saveableState.SaveableStateProvider(shown.id) {
                        CompositionLocalProvider(LocalViewModelStoreOwner provides shown) {
                            Screen(
                                entry = shown,
                                container = container,
                                credentials = credentials,
                                main = viewModel,
                                playerState = playerState,
                                queueSource = queueSource,
                                shuffleStarting = shuffleStarting,
                                likedCount = likedIds.size,
                                bottomPadding = bottomPadding,
                            )
                        }
                    }
                }

                // The bottom: songs fade out above the player, then the player and tab bar sit on solid
                // black, so nothing shows between them and the phone's own buttons.
                Column(Modifier.align(Alignment.BottomCenter).fillMaxWidth()) {
                    Box(
                        Modifier
                            .fillMaxWidth()
                            .height(44.dp)
                            .background(Brush.verticalGradient(listOf(Color.Transparent, ZColors.Black.copy(alpha = BOTTOM_ALPHA)))),
                    )
                    Column(
                        Modifier
                            .fillMaxWidth()
                            .background(ZColors.Black.copy(alpha = BOTTOM_ALPHA)),
                    ) {
                        // Rises into place as the room for it opens; sinks away the same way.
                        AnimatedVisibility(
                            visible = showMiniPlayer,
                            enter = expandVertically(Motion.settle(IntSize.VisibilityThreshold), expandFrom = Alignment.Top) +
                                slideInVertically(Motion.pop(IntOffset.VisibilityThreshold)) { it / 2 } +
                                fadeIn(Motion.fadeIn()),
                            exit = shrinkVertically(Motion.settle(IntSize.VisibilityThreshold), shrinkTowards = Alignment.Top) +
                                slideOutVertically(tween(220, easing = Motion.EmphasizedAccelerate)) { it / 2 } +
                                fadeOut(Motion.fadeOut()),
                        ) {
                            MiniPlayer(
                                state = playerState,
                                progress = container.player::progress,
                                onPlayPause = container.player::togglePlayPause,
                                onNext = container.player::skipToNext,
                                onPrevious = container.player::skipToPrevious,
                                card = card,
                                modifier = Modifier.padding(horizontal = 8.dp).padding(bottom = 4.dp),
                            )
                        }
                        BottomBar(
                            current = navigator.tab,
                            onSelect = navigator::select,
                            modifier = Modifier
                                .background(ZColors.Black)
                                .navigationBarsPadding(),
                        )
                    }
                }
            }
        }

        PlayerCard(
            controller = card,
            state = playerState,
            barProgress = container.player::progress,
            positionMs = container.player::positionMs,
            durationMs = container.player::durationMs,
            onSeek = container.player::seekTo,
            onPlayPause = container.player::togglePlayPause,
            onNext = container.player::skipToNext,
            onPrevious = container.player::skipToPrevious,
            liked = playerState.nowPlaying?.songId?.let { it in likedIds } == true,
            onToggleLike = { playerState.nowPlaying?.songId?.let(container.favorites::toggle) },
            onToggleDownload = { container.player.currentSong()?.let { viewModel.playlistActions.toggleDownload(it) } },
            upNext = container.queue.upNext,
            upNextActions = upNextActions,
        )

        // Above everything, the player card included.
        PlaylistOverlays(
            actions = viewModel.playlistActions,
            isLiked = { it in likedIds },
            onToggleLike = { song ->
                val liked = container.favorites.toggle(song.id)
                viewModel.show(ToastMessage(if (liked) "Added to Liked Songs" else "Removed from Liked Songs", isError = false))
            },
        )
        FloatingToast(viewModel, card, showMiniPlayer, navBottom)
    }
    }
}

/**
 * Messages float just above the mini player (or the tab bar), or, while the player card is
 * open, near the bottom of the screen over it. Reads the card's state itself, so opening the
 * card doesn't redo the screen.
 */
@Composable
private fun FloatingToast(main: MainViewModel, card: PlayerCardController, showMiniPlayer: Boolean, navBottom: Dp) {
    val lift by animateDpAsState(
        targetValue = if (card.shown) {
            navBottom + 20.dp
        } else {
            navBottom + BottomBarHeight + (if (showMiniPlayer) MINI_PLAYER_ROOM else 0.dp) + 8.dp
        },
        animationSpec = Motion.settle(Dp.VisibilityThreshold),
        label = "toastLift",
    )
    Box(Modifier.fillMaxSize(), contentAlignment = Alignment.BottomCenter) {
        Toast(
            message = main.toast,
            onShown = main::toastShown,
            modifier = Modifier
                .padding(horizontal = 10.dp)
                .offset { IntOffset(0, -lift.roundToPx()) },
        )
    }
}

/** The mini player's height with the room under it. */
private val MINI_PLAYER_ROOM = 78.dp

/** How solid the black behind the player is (the tab bar itself is fully solid). */
private const val BOTTOM_ALPHA = 0.94f

@Composable
private fun Screen(
    entry: BackStackEntry,
    container: AppContainer,
    credentials: Credentials,
    main: MainViewModel,
    playerState: PlayerState,
    queueSource: QueueSource,
    shuffleStarting: Boolean,
    likedCount: Int,
    bottomPadding: Dp,
) {
    val navigator = main.navigator
    when (val route = entry.route) {
        Route.Home -> {
            val vm = viewModel { HomeViewModel(container.repository, container.player, main::showError) }
            HomeScreen(
                viewModel = vm,
                playerState = playerState,
                queueSource = queueSource,
                shuffleStarting = shuffleStarting,
                username = credentials.username,
                server = credentials.serverUrl,
                onSongMore = { song -> main.playlistActions.openSongMenu(song) },
                onOpenAlbum = { id -> navigator.open(Route.Album(id)) },
                onOpenDownloads = { navigator.open(Route.Downloads) },
                onSignOut = main::signOut,
                bottomPadding = bottomPadding,
                scrollToTop = navigator.scrollToTop,
            )
        }
        Route.Library -> {
            val vm = viewModel { LibraryViewModel(container.repository, container.playlists, main::showError) }
            LibraryScreen(
                viewModel = vm,
                onOpen = navigator::open,
                onNewPlaylist = { main.playlistActions.startNewPlaylist() },
                likedCount = likedCount,
                onSignOut = main::signOut,
                bottomPadding = bottomPadding,
                scrollToTop = navigator.scrollToTop,
            )
        }
        is Route.Album, is Route.Artist, is Route.Playlist, is Route.Genre, Route.Liked, Route.Downloads,
        is Route.DownloadedCollection -> {
            val vm = viewModel {
                CollectionViewModel(
                    route,
                    container.repository,
                    container.player,
                    container.playlists,
                    container.favorites,
                    container.downloads,
                    main::showError,
                )
            }
            CollectionScreen(
                viewModel = vm,
                route = route,
                playerState = playerState,
                queueSource = queueSource,
                shuffleStarting = shuffleStarting,
                onOpen = navigator::open,
                onSongMore = main.playlistActions::openSongMenu,
                onPlaylistMenu = main.playlistActions::openPlaylistMenu,
                onDownload = main.playlistActions::downloadCollection,
                onRemoveDownloads = main.playlistActions::startRemoveDownloads,
                onBack = { navigator.back() },
                onSignOut = main::signOut,
                bottomPadding = bottomPadding,
            )
        }
    }
}

/** Asks for the notification permission once, the first time music starts. */
@Composable
private fun AskForNotificationsWhenMusicStarts(playing: Boolean) {
    if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) return
    val context = LocalContext.current
    var asked by rememberSaveable { mutableStateOf(false) }
    val launcher = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { }
    LaunchedEffect(playing) {
        if (!playing || asked) return@LaunchedEffect
        val granted = ContextCompat.checkSelfPermission(context, Manifest.permission.POST_NOTIFICATIONS) ==
            PackageManager.PERMISSION_GRANTED
        if (!granted) {
            asked = true
            launcher.launch(Manifest.permission.POST_NOTIFICATIONS)
        }
    }
}
