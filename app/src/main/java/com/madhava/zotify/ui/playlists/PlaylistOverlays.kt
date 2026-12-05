package com.madhava.zotify.ui.playlists

import com.madhava.zotify.ui.theme.Motion
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.draw.shadow
import androidx.compose.runtime.setValue
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.scaleOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.fadeIn
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.tween
import androidx.compose.animation.core.VisibilityThreshold
import androidx.compose.animation.core.MutableTransitionState
import androidx.compose.animation.AnimatedVisibility
import androidx.activity.compose.BackHandler
import androidx.annotation.DrawableRes
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.rememberTextFieldState
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.SheetState
import androidx.compose.material3.Text
import androidx.compose.material3.SheetValue
import androidx.compose.material3.rememberBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.DialogWindowProvider
import com.madhava.zotify.R
import com.madhava.zotify.data.Playlist
import com.madhava.zotify.data.Song
import com.madhava.zotify.data.isReservedPlaylistName
import com.madhava.zotify.downloads.DownloadStatus
import com.madhava.zotify.ui.components.CoverArt
import com.madhava.zotify.ui.components.PrimaryButton
import com.madhava.zotify.ui.components.SecondaryButton
import com.madhava.zotify.ui.components.ZTextField
import com.madhava.zotify.ui.components.pressable
import com.madhava.zotify.ui.components.songCount
import com.madhava.zotify.ui.theme.ZColors
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch

/**
 * Shows whichever playlist sheet or dialog is open. A song's menu also has like / unlike
 * ([isLiked], [onToggleLike]).
 */
@Composable
fun PlaylistOverlays(actions: PlaylistActions, isLiked: (String) -> Boolean, onToggleLike: (Song) -> Unit) {
    when (val dialog = actions.dialog) {
        is PlaylistDialog.SongMenu -> SongMenuSheet(dialog, actions, isLiked(dialog.song.id), onToggleLike)
        is PlaylistDialog.PlaylistMenu -> PlaylistMenuSheet(dialog, actions)
        else -> Unit
    }
    DialogHost(actions)
}

/**
 * The dialogs (name a playlist, confirm a delete…), drawn in the app itself rather than in a
 * window of their own, so they move like the rest of it: the screen dims as the card springs
 * up out of the middle; on the way out it sinks back and fades, the dimming lifting with it.
 * It moves up out of the keyboard's way.
 */
@Composable
private fun DialogHost(actions: PlaylistActions) {
    val target = actions.dialog?.takeIf { it !is PlaylistDialog.SongMenu && it !is PlaylistDialog.PlaylistMenu }
    // The last one stays on screen while it animates away.
    var last by remember { mutableStateOf<PlaylistDialog?>(null) }
    SideEffect { if (target != null) last = target }
    val dialog = target ?: last ?: return
    val visible = remember { MutableTransitionState(false) }
    visible.targetState = target != null
    if (!visible.targetState && visible.isIdle && !visible.currentState) return

    val keyboard = LocalSoftwareKeyboardController.current
    LaunchedEffect(target == null) { if (target == null) keyboard?.hide() }
    val dismiss = { if (!actions.saving) actions.dismiss() }
    BackHandler(enabled = target != null, onBack = dismiss)

    Box(Modifier.fillMaxSize()) {
        AnimatedVisibility(
            visibleState = visible,
            enter = fadeIn(Motion.fadeIn(240)),
            exit = fadeOut(Motion.fadeOut(220)),
        ) {
            Box(
                Modifier
                    .fillMaxSize()
                    .background(Color.Black.copy(alpha = 0.62f))
                    .pointerInput(Unit) { detectTapGestures { dismiss() } },
            )
        }
        AnimatedVisibility(
            visibleState = visible,
            enter = fadeIn(Motion.fadeIn(200)) + scaleIn(Motion.pop(), initialScale = 0.86f) +
                slideInVertically(Motion.pop(IntOffset.VisibilityThreshold)) { it / 10 },
            exit = fadeOut(tween(110, easing = LinearEasing)) + scaleOut(tween(160, easing = Motion.EmphasizedAccelerate), targetScale = 0.94f),
            modifier = Modifier
                .align(Alignment.Center)
                .imePadding()
                .navigationBarsPadding(),
        ) {
            DialogContent(dialog, actions)
        }
    }
}

@Composable
private fun DialogContent(dialog: PlaylistDialog, actions: PlaylistActions) {
    when (dialog) {
        is PlaylistDialog.SongMenu, is PlaylistDialog.PlaylistMenu -> Unit
        is PlaylistDialog.NewPlaylist -> NameDialog(
            title = "New playlist",
            confirmText = "Create",
            initialName = "",
            actions = actions,
            onConfirm = { actions.create(it, dialog.withSong) },
        )
        is PlaylistDialog.Rename -> NameDialog(
            title = "Rename playlist",
            confirmText = "Save",
            initialName = dialog.name,
            actions = actions,
            onConfirm = { actions.rename(dialog.id, it) },
        )
        is PlaylistDialog.ConfirmDelete -> DeleteDialog(dialog, actions)
        is PlaylistDialog.ConfirmRemoveDownloads -> RemoveDownloadsDialog(dialog, actions)
    }
}

