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

