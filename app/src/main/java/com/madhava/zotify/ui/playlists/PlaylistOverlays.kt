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

/**
 * A song's sheet: like or unlike it, download it (or remove its download), remove it from
 * this playlist, or add it to any playlist (or a new one).
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun SongMenuSheet(
    menu: PlaylistDialog.SongMenu,
    actions: PlaylistActions,
    liked: Boolean,
    onToggleLike: (Song) -> Unit,
) {
    val sheet = rememberFullSheetState()
    val scope = rememberCoroutineScope()
    Sheet(sheet = sheet, onDismiss = actions::dismiss) {
        SongHeader(menu.song)
        HorizontalDivider(color = ZColors.Hairline, modifier = Modifier.padding(vertical = 8.dp))
        ActionRow(
            icon = if (liked) R.drawable.ic_favorite else R.drawable.ic_favorite_border,
            text = if (liked) "Remove from Liked Songs" else "Add to Liked Songs",
            onClick = { sheet.closeThen(scope) { actions.dismiss(); onToggleLike(menu.song) } },
        )
        val download = actions.downloads.mark(menu.song.id).status
        ActionRow(
            icon = when (download) {
                DownloadStatus.None, DownloadStatus.Failed -> R.drawable.ic_download
                DownloadStatus.Queued, DownloadStatus.Downloading -> R.drawable.ic_close
                DownloadStatus.Done -> R.drawable.ic_delete
            },
            text = when (download) {
                DownloadStatus.None -> "Download"
                DownloadStatus.Failed -> "Try downloading again"
                DownloadStatus.Queued, DownloadStatus.Downloading -> "Cancel download"
                DownloadStatus.Done -> "Remove download"
            },
            onClick = { sheet.closeThen(scope) { actions.toggleDownload(menu.song, menu.downloadKey) } },
        )
        val spot = menu.spot
        if (spot != null) {
            ActionRow(
                icon = R.drawable.ic_playlist_remove,
                text = "Remove from this playlist",
                onClick = { sheet.closeThen(scope) { actions.remove(spot) } },
            )
        }
        Text(
            text = "Add to playlist",
            style = MaterialTheme.typography.labelMedium,
            color = ZColors.TextSecondary,
            modifier = Modifier.padding(start = 24.dp, top = 12.dp, bottom = 6.dp),
        )
        ActionRow(
            icon = R.drawable.ic_add,
            text = "New playlist",
            tile = true,
            onClick = { sheet.closeThen(scope) { actions.startNewPlaylist(menu.song) } },
        )
        val playlists = actions.playlists
        val error = actions.playlistsError
        when {
            error != null -> Text(
                text = error.summary,
                style = MaterialTheme.typography.bodyMedium,
                color = ZColors.Error,
                modifier = Modifier.padding(horizontal = 24.dp, vertical = 16.dp),
            )
            playlists == null -> Box(Modifier.fillMaxWidth().padding(24.dp), contentAlignment = Alignment.Center) {
                CircularProgressIndicator(color = ZColors.TextSecondary, strokeWidth = 2.dp, modifier = Modifier.size(22.dp))
            }
            else -> LazyColumn(Modifier.heightIn(max = 380.dp)) {
                items(playlists, key = { it.id }) { playlist ->
                    PlaylistChoice(
                        playlist = playlist,
                        isCurrent = playlist.id == spot?.playlistId,
                        onClick = { sheet.closeThen(scope) { actions.add(menu.song, playlist) } },
                    )
                }
            }
        }
        Spacer(Modifier.height(12.dp))
    }
}

/** A playlist's sheet: rename or delete it. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun PlaylistMenuSheet(menu: PlaylistDialog.PlaylistMenu, actions: PlaylistActions) {
    val sheet = rememberFullSheetState()
    val scope = rememberCoroutineScope()
    Sheet(sheet = sheet, onDismiss = actions::dismiss) {
        Text(
            text = menu.name,
            style = MaterialTheme.typography.titleLarge,
            color = ZColors.TextPrimary,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.padding(start = 24.dp, end = 24.dp, bottom = 8.dp),
        )
        HorizontalDivider(color = ZColors.Hairline, modifier = Modifier.padding(bottom = 8.dp))
        ActionRow(
            icon = R.drawable.ic_edit,
            text = "Rename",
            onClick = { sheet.closeThen(scope) { actions.startRename(menu.id, menu.name) } },
        )
        ActionRow(
            icon = R.drawable.ic_delete,
            text = "Delete playlist",
            color = ZColors.Error,
            onClick = { sheet.closeThen(scope) { actions.startDelete(menu.id, menu.name) } },
        )
        Spacer(Modifier.height(16.dp))
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun Sheet(sheet: SheetState, onDismiss: () -> Unit, content: @Composable () -> Unit) {
    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = sheet,
        containerColor = ZColors.Surface2,
        contentColor = ZColors.TextPrimary,
        scrimColor = Color.Black.copy(alpha = 0.6f),
        shape = RoundedCornerShape(topStart = 28.dp, topEnd = 28.dp),
    ) {
        // The sheet has its own window; like the app's, it shouldn't dim the strip behind
        // the phone's navigation buttons (the sheet's color runs down behind them instead).
        val view = LocalView.current
        SideEffect {
            generateSequence(view.parent) { it.parent }
                .filterIsInstance<DialogWindowProvider>()
                .firstOrNull()
                ?.window
                ?.isNavigationBarContrastEnforced = false
        }
        Column(Modifier.fillMaxWidth()) { content() }
    }
}

/** A sheet that opens straight to its full height (no half-open stop). */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun rememberFullSheetState(): SheetState =
    rememberBottomSheetState(SheetValue.Hidden, setOf(SheetValue.Hidden, SheetValue.Expanded))

/** Slides the sheet away, then does [then] (opening the next step, or saving). */
@OptIn(ExperimentalMaterial3Api::class)
private fun SheetState.closeThen(scope: CoroutineScope, then: () -> Unit) {
    scope.launch { hide() }.invokeOnCompletion { then() }
}

@Composable
private fun SongHeader(song: Song) {
    Row(
        modifier = Modifier.padding(horizontal = 24.dp, vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        CoverArt(coverArtId = song.coverArtId, size = 52.dp)
        Spacer(Modifier.width(14.dp))
        Column(Modifier.weight(1f)) {
            Text(song.title, style = MaterialTheme.typography.titleMedium, color = ZColors.TextPrimary, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text(song.artist, style = MaterialTheme.typography.bodySmall, color = ZColors.TextSecondary, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
    }
}

/** One action in a sheet. With [tile], the icon sits in a square like a playlist cover. */
@Composable
private fun ActionRow(
    @DrawableRes icon: Int,
    text: String,
    onClick: () -> Unit,
    color: Color = ZColors.TextPrimary,
    tile: Boolean = false,
) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .pressable(onClick = onClick, pressedScale = 0.98f)
            .padding(horizontal = 24.dp, vertical = if (tile) 8.dp else 14.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (tile) {
            Box(
                Modifier
                    .size(52.dp)
                    .clip(RoundedCornerShape(8.dp))
                    .background(ZColors.Surface3)
                    .border(1.dp, ZColors.Hairline, RoundedCornerShape(8.dp)),
                contentAlignment = Alignment.Center,
            ) {
                Icon(painterResource(icon), contentDescription = null, tint = color, modifier = Modifier.size(26.dp))
            }
            Spacer(Modifier.width(14.dp))
        } else {
            Icon(painterResource(icon), contentDescription = null, tint = color, modifier = Modifier.size(24.dp))
            Spacer(Modifier.width(18.dp))
        }
        Text(text, style = MaterialTheme.typography.titleMedium, color = color)
    }
}

@Composable
private fun PlaylistChoice(playlist: Playlist, isCurrent: Boolean, onClick: () -> Unit) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .pressable(onClick = onClick, pressedScale = 0.98f)
            .padding(horizontal = 24.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        CoverArt(
            coverArtId = playlist.coverArtId,
            size = 52.dp,
            placeholder = R.drawable.ic_queue_music,
            version = playlist.changed,
        )
        Spacer(Modifier.width(14.dp))
        Column(Modifier.weight(1f)) {
            Text(playlist.name, style = MaterialTheme.typography.titleMedium, color = ZColors.TextPrimary, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text(
                text = if (isCurrent) "This playlist · ${songCount(playlist.songCount)}" else songCount(playlist.songCount),
                style = MaterialTheme.typography.bodySmall,
                color = ZColors.TextSecondary,
            )
        }
    }
}

/** Asks for a playlist name (new or renamed). */
@Composable
private fun NameDialog(
    title: String,
    confirmText: String,
    initialName: String,
    actions: PlaylistActions,
    onConfirm: (String) -> Unit,
) {
    val name = rememberTextFieldState(initialName)
    val focus = remember { FocusRequester() }
    val clean = name.text.toString().trim()
    // "Downloads" is the songs on the phone, so no playlist can take that name.
    val reserved = isReservedPlaylistName(clean) && clean != initialName.trim()
    val canSave = clean.isNotEmpty() && clean != initialName.trim() && !reserved && !actions.saving
    DialogCard(onDismiss = actions::dismiss) {
        // Inside the dialog, so the field exists by the time it's focused.
        LaunchedEffect(Unit) {
            try {
                focus.requestFocus()
            } catch (_: IllegalStateException) {
                // Not attached yet; tapping the field works the same.
            }
        }
        Text(title, style = MaterialTheme.typography.headlineSmall, color = ZColors.TextPrimary)
        Spacer(Modifier.height(20.dp))
        ZTextField(
            state = name,
            label = "Playlist name",
            icon = R.drawable.ic_queue_music,
            enabled = !actions.saving,
            keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.Sentences, imeAction = ImeAction.Done),
            onKeyboardAction = { if (canSave) onConfirm(clean) },
            focusRequester = focus,
        )
        if (reserved) {
            Text(
                text = "“$clean” is kept for your downloaded songs. Pick another name.",
                style = MaterialTheme.typography.bodyMedium,
                color = ZColors.TextSecondary,
                modifier = Modifier.padding(top = 12.dp),
            )
        } else {
            DialogError(actions)
        }
        Spacer(Modifier.height(24.dp))
        DialogButtons(
            confirmText = confirmText,
            confirmEnabled = canSave,
            saving = actions.saving,
            onCancel = actions::dismiss,
            onConfirm = { onConfirm(clean) },
        )
    }
}

@Composable
private fun DeleteDialog(dialog: PlaylistDialog.ConfirmDelete, actions: PlaylistActions) {
    DialogCard(onDismiss = actions::dismiss) {
        Text("Delete playlist?", style = MaterialTheme.typography.headlineSmall, color = ZColors.TextPrimary)
        Spacer(Modifier.height(10.dp))
        Text(
            text = "“${dialog.name}” will be deleted from Navidrome. The songs stay in your library.",
            style = MaterialTheme.typography.bodyMedium,
            color = ZColors.TextSecondary,
        )
        DialogError(actions)
        Spacer(Modifier.height(24.dp))
        DialogButtons(
            confirmText = "Delete",
            confirmEnabled = !actions.saving,
            saving = actions.saving,
            onCancel = actions::dismiss,
            onConfirm = { actions.delete(dialog.id, dialog.name) },
        )
    }
}

@Composable
private fun RemoveDownloadsDialog(dialog: PlaylistDialog.ConfirmRemoveDownloads, actions: PlaylistActions) {
    DialogCard(onDismiss = actions::dismiss) {
        Text("Remove from Downloads?", style = MaterialTheme.typography.headlineSmall, color = ZColors.TextPrimary)
        Spacer(Modifier.height(10.dp))
        Text(
            text = "“${dialog.name}” will be taken off your phone. Songs you've also downloaded elsewhere stay.",
            style = MaterialTheme.typography.bodyMedium,
            color = ZColors.TextSecondary,
        )
        Spacer(Modifier.height(24.dp))
        DialogButtons(
            confirmText = "Remove",
            confirmEnabled = true,
            saving = false,
            onCancel = actions::dismiss,
            onConfirm = { actions.removeDownloads(dialog.key) },
        )
    }
}

@Composable
@Suppress("UNUSED_PARAMETER") // Dismissing is the host's (a tap outside, or back).
private fun DialogCard(onDismiss: () -> Unit, content: @Composable () -> Unit) {
    val shape = RoundedCornerShape(28.dp)
    Column(
        Modifier
            .padding(horizontal = 24.dp)
            .fillMaxWidth()
            .shadow(32.dp, shape, ambientColor = Color.Black, spotColor = Color.Black)
            .clip(shape)
            .background(ZColors.Surface2)
            .border(1.dp, ZColors.Hairline, shape)
            // Taps on the card stay on the card (they don't reach the dimming behind it).
            .pointerInput(Unit) { detectTapGestures { } }
            .padding(24.dp),
    ) {
        content()
    }
}

@Composable
private fun DialogError(actions: PlaylistActions) {
    val error = actions.dialogError ?: return
    Text(
        text = error.summary,
        style = MaterialTheme.typography.bodyMedium,
        color = ZColors.Error,
        modifier = Modifier.padding(top = 12.dp),
    )
}

@Composable
private fun DialogButtons(
    confirmText: String,
    confirmEnabled: Boolean,
    saving: Boolean,
    onCancel: () -> Unit,
    onConfirm: () -> Unit,
) {
    Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        SecondaryButton(text = "Cancel", onClick = onCancel, height = 50.dp, modifier = Modifier.weight(1f))
        PrimaryButton(
            text = confirmText,
            onClick = onConfirm,
            enabled = confirmEnabled,
            loading = saving,
            modifier = Modifier.weight(1f).height(50.dp),
        )
    }
}
