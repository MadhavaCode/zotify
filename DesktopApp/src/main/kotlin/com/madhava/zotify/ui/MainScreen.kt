package com.madhava.zotify.ui

import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.FastOutLinearInEasing
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.LinearOutSlowInEasing
import androidx.compose.animation.core.VisibilityThreshold
import androidx.compose.animation.core.tween
import androidx.compose.animation.expandHorizontally
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.shrinkHorizontally
import androidx.compose.animation.shrinkVertically
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEvent
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.isAltPressed
import androidx.compose.ui.input.key.isCtrlPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.type
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.PointerEventType
import androidx.compose.ui.input.pointer.isBackPressed
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import androidx.lifecycle.ViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.compose.LocalViewModelStoreOwner
import androidx.lifecycle.viewmodel.compose.viewModel
import com.madhava.zotify.AppContainer
import com.madhava.zotify.data.AppError
import com.madhava.zotify.data.AppErrorException
import com.madhava.zotify.data.Credentials
import com.madhava.zotify.data.Playlist
import com.madhava.zotify.playback.PlayerState
import com.madhava.zotify.playback.QueueSource
import com.madhava.zotify.ui.collection.CollectionScreen
import com.madhava.zotify.ui.collection.CollectionViewModel
import com.madhava.zotify.ui.components.LocalWideLists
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
import com.madhava.zotify.ui.player.BAR_HEIGHT
import com.madhava.zotify.ui.player.NowPlayingPanel
import com.madhava.zotify.ui.player.PANEL_WIDTH
import com.madhava.zotify.ui.player.PlayerBar
import com.madhava.zotify.ui.player.UpNextActions
import com.madhava.zotify.ui.playlists.PlaylistActions
import com.madhava.zotify.ui.playlists.PlaylistOverlays
import com.madhava.zotify.ui.theme.Motion
import com.madhava.zotify.ui.theme.ZColors
import kotlinx.coroutines.launch

/** Navigation, the sidebar's playlists and the one message slot shared by every page. */
class MainViewModel(private val container: AppContainer) : ViewModel() {
    val navigator = Navigator()

    var toast by mutableStateOf<ToastMessage?>(null)
        private set

    /** Your playlists, for the sidebar. Kept as they were if a reload fails. */
    var playlists by mutableStateOf<List<Playlist>>(emptyList())
        private set

    fun showError(error: AppError) {
        toast = ToastMessage(error)
    }

    fun show(message: ToastMessage) {
        toast = message
    }

    /** Creating playlists and adding songs to them, from any page. */
    val playlistActions = PlaylistActions(
        scope = viewModelScope,
        editor = container.playlists,
        repository = container.repository,
        toast = ::show,
        onDeleted = { id -> navigator.close(Route.Playlist(id)) },
    )

    init {
        loadPlaylists()
        // A playlist was made, renamed or deleted (here or from a menu): the sidebar follows.
        viewModelScope.launch { container.playlists.changes.collect { loadPlaylists() } }
    }

    fun loadPlaylists() {
        viewModelScope.launch {
            try {
                playlists = container.repository.playlists()
            } catch (e: AppErrorException) {
                // The pages say what went wrong; the sidebar keeps what it had.
            }
        }
    }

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

/** Keyboard shortcuts for the open window, set while the signed-in app is on screen. */
object Shortcuts {
    /** Before the focused element sees a key: Ctrl+F, F5. */
    @Volatile var preview: ((KeyEvent) -> Boolean)? = null

    /** Keys nothing else used: Esc, Alt+←, Space. */
    @Volatile var key: ((KeyEvent) -> Boolean)? = null
}

/**
 * The signed-in app, laid out for a desktop window: the sidebar on the left, the page in the
 * middle, Now playing + Up next on the right, and the player along the bottom.
 */
@Composable
fun MainScreen(container: AppContainer, credentials: Credentials, onQuit: () -> Unit) {
    val viewModel = viewModel { MainViewModel(container) }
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
    val back = remember { BackDispatcher() }
    // Beside the page (a wide window) it starts open; over the page (a narrow one), closed.
    var dockedOpen by remember { mutableStateOf(true) }
    var overlayOpen by remember { mutableStateOf(false) }
    var focusSearch by remember { mutableIntStateOf(0) }
    var refreshRequests by remember { mutableIntStateOf(0) }

    // Problems while feeding the queue (e.g. shuffle couldn't reach the server), and notices.
    LaunchedEffect(Unit) { container.queue.errors.collect(viewModel::showError) }
    LaunchedEffect(Unit) { container.queue.notices.collect { viewModel.show(ToastMessage(it, isError = false)) } }
    // Your liked songs (for the hearts), fetched once you're in; a like that failed to save.
    LaunchedEffect(Unit) {
        container.favorites.refresh()
        container.favorites.errors.collect(viewModel::showError)
    }

    // Back: an open menu or dialog first, then the page (like the phone's back button).
    back.Register(enabled = navigator.depth > 1 || navigator.tab != Tab.Home) { navigator.back() }
    DisposableEffect(back) {
        Shortcuts.preview = { event ->
            when {
                event.type != KeyEventType.KeyDown -> false
                event.isCtrlPressed && event.key == Key.F -> {
                    if (navigator.tab != Tab.Home || navigator.depth > 1) navigator.select(Tab.Home)
                    focusSearch++
                    true
                }
                event.key == Key.F5 -> {
                    refreshRequests++
                    viewModel.loadPlaylists()
                    true
                }
                else -> false
            }
        }
        Shortcuts.key = { event ->
            when {
                event.type != KeyEventType.KeyDown -> false
                event.key == Key.Escape -> back.back()
                event.isAltPressed && event.key == Key.DirectionLeft -> back.back()
                event.key == Key.Spacebar && !Typing.active && !event.isCtrlPressed && !event.isAltPressed -> {
                    if (container.player.state.value.nowPlaying != null) container.player.togglePlayPause()
                    true
                }
                else -> false
            }
        }
        onDispose {
            Shortcuts.preview = null
            Shortcuts.key = null
        }
    }

    val playing = playerState.nowPlaying != null
    CompositionLocalProvider(LocalBackDispatcher provides back) {
        BoxWithConstraints(
            Modifier
                .fillMaxSize()
                .background(ZColors.Black)
                // The mouse's back button goes back too.
                .pointerInput(back) {
                    awaitPointerEventScope {
                        while (true) {
                            val event = awaitPointerEvent(PointerEventPass.Initial)
                            if (event.type == PointerEventType.Press && event.buttons.isBackPressed) back.back()
                        }
                    }
                },
        ) {
            val compactSidebar = maxWidth < COMPACT_BELOW
            // Wide windows keep Now playing beside the page; narrower ones slide it over the page.
            val panelDocked = maxWidth >= DOCK_PANEL_FROM
            val panelOpen = if (panelDocked) dockedOpen else overlayOpen
            fun setPanel(open: Boolean) {
                if (panelDocked) dockedOpen = open else overlayOpen = open
            }
            // Over the page, Esc (or back) closes it first.
            back.Register(enabled = !panelDocked && overlayOpen && playing) { overlayOpen = false }
            Column(Modifier.fillMaxSize()) {
                Row(Modifier.weight(1f)) {
                    Sidebar(
                        compact = compactSidebar,
                        place = sidebarPlace(navigator),
                        playlists = viewModel.playlists,
                        playingList = (queueSource as? QueueSource.WholeList)?.key?.takeIf { playing },
                        onSelectTab = navigator::select,
                        onOpen = { route -> if (navigator.current.route != route) navigator.open(route) },
                        onNewPlaylist = { viewModel.playlistActions.startNewPlaylist() },
                        onPlaylistMenu = { id, name, at -> viewModel.playlistActions.openPlaylistMenu(id, name, at) },
                    )
                    Box(Modifier.weight(1f).fillMaxHeight()) {
                        Pages(
                            container = container,
                            credentials = credentials,
                            main = viewModel,
                            playerState = playerState,
                            queueSource = queueSource,
                            shuffleStarting = shuffleStarting,
                            likedCount = likedIds.size,
                            onQuit = onQuit,
                            focusSearch = focusSearch,
                            refreshRequests = refreshRequests,
                        )
                        // Narrow window: Now playing slides in over the page from the right.
                        if (!panelDocked) {
                            // (The plain one: this sits in a Box inside the Row.)
                            androidx.compose.animation.AnimatedVisibility(
                                visible = panelOpen && playing,
                                enter = slideInHorizontally(Motion.settle(IntOffset.VisibilityThreshold)) { it } + fadeIn(Motion.fadeIn(160)),
                                exit = slideOutHorizontally(Motion.page(IntOffset.VisibilityThreshold)) { it } + fadeOut(Motion.fadeOut(200)),
                                modifier = Modifier.align(Alignment.CenterEnd),
                            ) {
                                Panel(container, playerState, likedIds, upNextActions, Modifier.width(PANEL_WIDTH).shadow(24.dp))
                            }
                        }
                    }
                    if (panelDocked) {
                        AnimatedVisibility(
                            visible = panelOpen && playing,
                            enter = expandHorizontally(Motion.settle(IntSize.VisibilityThreshold), expandFrom = Alignment.Start) + fadeIn(Motion.fadeIn(220)),
                            exit = shrinkHorizontally(Motion.settle(IntSize.VisibilityThreshold), shrinkTowards = Alignment.Start) + fadeOut(Motion.fadeOut(160)),
                        ) {
                            Panel(container, playerState, likedIds, upNextActions, Modifier.width(PANEL_WIDTH))
                        }
                    }
                }
                // The player rises into place once something is queued.
                AnimatedVisibility(
                    visible = playing,
                    enter = expandVertically(Motion.settle(IntSize.VisibilityThreshold), expandFrom = Alignment.Top) + fadeIn(Motion.fadeIn()),
                    exit = shrinkVertically(Motion.settle(IntSize.VisibilityThreshold), shrinkTowards = Alignment.Top) + fadeOut(Motion.fadeOut()),
                ) {
                    PlayerBar(
                        state = playerState,
                        liked = playerState.nowPlaying?.songId?.let { it in likedIds } == true,
                        panelOpen = panelOpen,
                        onToggleLike = { playerState.nowPlaying?.songId?.let(container.favorites::toggle) },
                        onPlayPause = container.player::togglePlayPause,
                        onNext = container.player::skipToNext,
                        onPrevious = container.player::skipToPrevious,
                        onSeek = container.player::seekTo,
                        onTogglePanel = { setPanel(!panelOpen) },
                        onOpenSong = { setPanel(true) },
                    )
                }
            }

            // Above everything.
            PlaylistOverlays(
                actions = viewModel.playlistActions,
                isLiked = { it in likedIds },
                onToggleLike = { song ->
                    val liked = container.favorites.toggle(song.id)
                    viewModel.show(ToastMessage(if (liked) "Added to Liked Songs" else "Removed from Liked Songs", isError = false))
                },
            )
            Box(Modifier.fillMaxSize(), contentAlignment = Alignment.BottomCenter) {
                Toast(
                    message = viewModel.toast,
                    onShown = viewModel::toastShown,
                    modifier = Modifier.padding(bottom = (if (playing) BAR_HEIGHT else 0.dp) + 16.dp),
                )
            }
        }
    }
}

@Composable
private fun Panel(
    container: AppContainer,
    playerState: PlayerState,
    likedIds: Set<String>,
    actions: UpNextActions,
    modifier: Modifier,
) {
    NowPlayingPanel(
        state = playerState,
        liked = playerState.nowPlaying?.songId?.let { it in likedIds } == true,
        onToggleLike = { playerState.nowPlaying?.songId?.let(container.favorites::toggle) },
        upNext = container.queue.upNext,
        actions = actions,
        modifier = modifier,
    )
}

/** What the sidebar lights: Liked Songs or a playlist while it's the page, else the tab. */
private fun sidebarPlace(navigator: Navigator): SidebarPlace {
    val route = navigator.current.route
    return if (route == Route.Liked || route is Route.Playlist) SidebarPlace.Page(route) else SidebarPlace.TabRoot(navigator.tab)
}

/** The page in the middle, sliding like the phone's: deeper over the top, back from under. */
@Composable
private fun Pages(
    container: AppContainer,
    credentials: Credentials,
    main: MainViewModel,
    playerState: PlayerState,
    queueSource: QueueSource,
    shuffleStarting: Boolean,
    likedCount: Int,
    onQuit: () -> Unit,
    focusSearch: Int,
    refreshRequests: Int,
) {
    val navigator = main.navigator
    val saveableState = rememberSaveableStateHolder()
    BoxWithConstraints(Modifier.fillMaxSize()) {
        CompositionLocalProvider(LocalWideLists provides (maxWidth >= WIDE_LISTS_FROM)) {
            AnimatedContent(
                targetState = navigator.current,
                contentKey = { it.id },
                transitionSpec = {
                    val travel = Motion.page(IntOffset.VisibilityThreshold)
                    when (navigator.lastMove) {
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
                label = "pages",
                modifier = Modifier.fillMaxSize(),
            ) { shown ->
                // Once a page has left for good (closed), let its data and scroll position go.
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
                        Page(
                            entry = shown,
                            container = container,
                            credentials = credentials,
                            main = main,
                            playerState = playerState,
                            queueSource = queueSource,
                            shuffleStarting = shuffleStarting,
                            likedCount = likedCount,
                            onQuit = onQuit,
                            focusSearch = focusSearch,
                            refreshRequests = refreshRequests,
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun Page(
    entry: BackStackEntry,
    container: AppContainer,
    credentials: Credentials,
    main: MainViewModel,
    playerState: PlayerState,
    queueSource: QueueSource,
    shuffleStarting: Boolean,
    likedCount: Int,
    onQuit: () -> Unit,
    focusSearch: Int,
    refreshRequests: Int,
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
                onSongMore = { song, at -> main.playlistActions.openSongMenu(song, at = at) },
                onOpenAlbum = { id -> navigator.open(Route.Album(id)) },
                onSignOut = main::signOut,
                onQuit = onQuit,
                bottomPadding = PAGE_BOTTOM,
                scrollToTop = navigator.scrollToTop,
                focusSearch = focusSearch,
                refreshRequests = refreshRequests,
            )
        }
        Route.Library -> {
            val vm = viewModel { LibraryViewModel(container.repository, container.playlists, main::showError) }
            LibraryScreen(
                viewModel = vm,
                onOpen = navigator::open,
                onNewPlaylist = { main.playlistActions.startNewPlaylist() },
                onPlaylistMenu = { id, name, at -> main.playlistActions.openPlaylistMenu(id, name, at) },
                likedCount = likedCount,
                onSignOut = main::signOut,
                bottomPadding = PAGE_BOTTOM,
                scrollToTop = navigator.scrollToTop,
                refreshRequests = refreshRequests,
            )
        }
        is Route.Album, is Route.Artist, is Route.Playlist, is Route.Genre, Route.Liked -> {
            val vm = viewModel {
                CollectionViewModel(
                    route,
                    container.repository,
                    container.player,
                    container.playlists,
                    container.favorites,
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
                onSongMore = { song, spot, at -> main.playlistActions.openSongMenu(song, spot, at) },
                onPlaylistMenu = { id, name, at -> main.playlistActions.openPlaylistMenu(id, name, at) },
                onBack = { navigator.back() },
                onSignOut = main::signOut,
                bottomPadding = PAGE_BOTTOM,
            )
        }
    }
}

/** Room under the last row of every page. */
private val PAGE_BOTTOM: Dp = 32.dp

/** Under this window width the sidebar becomes a rail of icons. */
private val COMPACT_BELOW = 1000.dp

/** From this window width, Now playing sits beside the page instead of over it. */
private val DOCK_PANEL_FROM = 1180.dp

/** From this page width, song lists show the album too. */
private val WIDE_LISTS_FROM = 720.dp
