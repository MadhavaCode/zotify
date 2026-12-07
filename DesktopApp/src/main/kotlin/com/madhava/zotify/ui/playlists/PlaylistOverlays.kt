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
import com.madhava.zotify.ui.BackHandler
import androidx.compose.animation.animateColorAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.hoverable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsHoveredAsState
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.rememberTextFieldState
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.graphics.Color
import com.madhava.zotify.ui.painterResource
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.madhava.zotify.R
import com.madhava.zotify.data.Playlist
import com.madhava.zotify.data.Song
import com.madhava.zotify.data.isReservedPlaylistName
import com.madhava.zotify.ui.components.CoverArt
import com.madhava.zotify.ui.components.PrimaryButton
import com.madhava.zotify.ui.components.SecondaryButton
import com.madhava.zotify.ui.components.MenuHost
import com.madhava.zotify.ui.components.ZTextField
import com.madhava.zotify.ui.components.pressable
import com.madhava.zotify.ui.components.songCount
import com.madhava.zotify.ui.theme.ZColors

/**
 * Shows whichever playlist menu or dialog is open. A song's menu also has like / unlike
 * ([isLiked], [onToggleLike]).
 */
@Composable
fun PlaylistOverlays(actions: PlaylistActions, isLiked: (String) -> Boolean, onToggleLike: (Song) -> Unit) {
    // A menu's action takes effect at once (often opening a dialog or a toast) while the menu
    // fades away, rather than waiting for it.
    MenuHost(
        target = actions.dialog?.takeIf { it is PlaylistDialog.SongMenu || it is PlaylistDialog.PlaylistMenu },
        at = { menu ->
            when (menu) {
                is PlaylistDialog.SongMenu -> menu.at
                is PlaylistDialog.PlaylistMenu -> menu.at
                else -> null
            }
        },
        onDismiss = actions::closeMenu,
    ) { menu ->
        when (menu) {
            is PlaylistDialog.SongMenu -> SongMenu(menu, actions, isLiked(menu.song.id), onToggleLike)
            is PlaylistDialog.PlaylistMenu -> PlaylistMenu(menu, actions)
            else -> Unit
        }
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
    }
}

/**
 * A song's menu: like or unlike it, remove it from this playlist, or add it to any playlist
 * (or a new one).
 */
@Composable
private fun SongMenu(
    menu: PlaylistDialog.SongMenu,
    actions: PlaylistActions,
    liked: Boolean,
    onToggleLike: (Song) -> Unit,
) {
    SongHeader(menu.song)
    HorizontalDivider(color = ZColors.Hairline, modifier = Modifier.padding(vertical = 4.dp))
    ActionRow(
        icon = if (liked) R.drawable.ic_favorite else R.drawable.ic_favorite_border,
        text = if (liked) "Remove from Liked Songs" else "Add to Liked Songs",
        onClick = {
            actions.closeMenu()
            onToggleLike(menu.song)
        },
    )
    val spot = menu.spot
    if (spot != null) {
        ActionRow(
            icon = R.drawable.ic_playlist_remove,
            text = "Remove from this playlist",
            onClick = { actions.remove(spot) },
        )
    }
    Text(
        text = "Add to playlist",
        style = MaterialTheme.typography.labelMedium,
        color = ZColors.TextSecondary,
        modifier = Modifier.padding(start = 18.dp, top = 10.dp, bottom = 4.dp),
    )
    ActionRow(
        icon = R.drawable.ic_add,
        text = "New playlist",
        tile = true,
        onClick = { actions.startNewPlaylist(menu.song) },
    )
    val playlists = actions.playlists
    val error = actions.playlistsError
    when {
        error != null -> Text(
            text = error.summary,
            style = MaterialTheme.typography.bodyMedium,
            color = ZColors.Error,
            modifier = Modifier.padding(horizontal = 18.dp, vertical = 12.dp),
        )
        playlists == null -> Box(Modifier.fillMaxWidth().padding(18.dp), contentAlignment = Alignment.Center) {
            CircularProgressIndicator(color = ZColors.TextSecondary, strokeWidth = 2.dp, modifier = Modifier.size(22.dp))
        }
        else -> LazyColumn(Modifier.heightIn(max = 264.dp)) {
            items(playlists, key = { it.id }) { playlist ->
                PlaylistChoice(
                    playlist = playlist,
                    isCurrent = playlist.id == spot?.playlistId,
                    onClick = { actions.add(menu.song, playlist) },
                )
            }
        }
    }
    Spacer(Modifier.height(4.dp))
}

/** A playlist's menu: rename or delete it. */
@Composable
private fun PlaylistMenu(menu: PlaylistDialog.PlaylistMenu, actions: PlaylistActions) {
    Text(
        text = menu.name,
        style = MaterialTheme.typography.titleMedium,
        color = ZColors.TextPrimary,
        maxLines = 2,
        overflow = TextOverflow.Ellipsis,
        modifier = Modifier.padding(start = 18.dp, end = 18.dp, top = 10.dp, bottom = 10.dp),
    )
    HorizontalDivider(color = ZColors.Hairline, modifier = Modifier.padding(bottom = 4.dp))
    ActionRow(
        icon = R.drawable.ic_edit,
        text = "Rename",
        onClick = { actions.startRename(menu.id, menu.name) },
    )
    ActionRow(
        icon = R.drawable.ic_delete,
        text = "Delete playlist",
        color = ZColors.Error,
        onClick = { actions.startDelete(menu.id, menu.name) },
    )
}

@Composable
private fun SongHeader(song: Song) {
    Row(
        modifier = Modifier.padding(horizontal = 18.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        CoverArt(coverArtId = song.coverArtId, size = 44.dp)
        Spacer(Modifier.width(12.dp))
        Column(Modifier.weight(1f)) {
            Text(song.title, style = MaterialTheme.typography.titleMedium, color = ZColors.TextPrimary, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text(song.artist, style = MaterialTheme.typography.bodySmall, color = ZColors.TextSecondary, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
    }
}

/** One action in a menu. With [tile], the icon sits in a square like a playlist cover. */
@Composable
private fun ActionRow(
    icon: String,
    text: String,
    onClick: () -> Unit,
    color: Color = ZColors.TextPrimary,
    tile: Boolean = false,
) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .menuRow(onClick)
            .padding(horizontal = 18.dp, vertical = if (tile) 6.dp else 11.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (tile) {
            Box(
                Modifier
                    .size(44.dp)
                    .clip(RoundedCornerShape(8.dp))
                    .background(ZColors.Surface3)
                    .border(1.dp, ZColors.Hairline, RoundedCornerShape(8.dp)),
                contentAlignment = Alignment.Center,
            ) {
                Icon(painterResource(icon), contentDescription = null, tint = color, modifier = Modifier.size(22.dp))
            }
            Spacer(Modifier.width(12.dp))
        } else {
            Icon(painterResource(icon), contentDescription = null, tint = color, modifier = Modifier.size(20.dp))
            Spacer(Modifier.width(16.dp))
        }
        Text(text, style = MaterialTheme.typography.bodyLarge, color = color)
    }
}

@Composable
private fun PlaylistChoice(playlist: Playlist, isCurrent: Boolean, onClick: () -> Unit) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .menuRow(onClick)
            .padding(horizontal = 18.dp, vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        CoverArt(
            coverArtId = playlist.coverArtId,
            size = 44.dp,
            placeholder = R.drawable.ic_queue_music,
            version = playlist.changed,
        )
        Spacer(Modifier.width(12.dp))
        Column(Modifier.weight(1f)) {
            Text(playlist.name, style = MaterialTheme.typography.bodyLarge, color = ZColors.TextPrimary, maxLines = 1, overflow = TextOverflow.Ellipsis)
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
    // "Downloads" is the phone's downloaded songs, so no playlist can take that name.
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
                text = "“$clean” is kept for the phone's downloaded songs. Pick another name.",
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
@Suppress("UNUSED_PARAMETER") // Dismissing is the host's (a tap outside, or back).
private fun DialogCard(onDismiss: () -> Unit, content: @Composable () -> Unit) {
    val shape = RoundedCornerShape(28.dp)
    Column(
        Modifier
            .padding(horizontal = 24.dp)
            .widthIn(max = 420.dp)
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

/** A row in a menu: lights up under the mouse, and presses in like everything else. */
@Composable
private fun Modifier.menuRow(onClick: () -> Unit): Modifier {
    val interaction = remember { MutableInteractionSource() }
    val hovered by interaction.collectIsHoveredAsState()
    val highlight by animateColorAsState(
        if (hovered) Color.White.copy(alpha = 0.06f) else Color.Transparent,
        if (hovered) Motion.fadeIn(60) else Motion.fadeIn(220),
        label = "menuRow",
    )
    return this
        .hoverable(interaction)
        .pressable(onClick = onClick, pressedScale = 0.98f, interactionSource = interaction)
        .background(highlight)
}
