package com.madhava.zotify.ui.home

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.MutableTransitionState
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
import androidx.compose.animation.animateColorAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.hoverable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsHoveredAsState
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import com.madhava.zotify.ui.painterResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Popup
import com.madhava.zotify.ui.BackHandler
import androidx.compose.ui.window.PopupProperties
import com.madhava.zotify.R
import com.madhava.zotify.ui.components.pressable
import com.madhava.zotify.ui.theme.Motion
import com.madhava.zotify.ui.theme.ZColors

/** Your initial in a circle, beside Home's title: click for who's signed in, sign out, and quit. */
@Composable
fun AccountButton(username: String, server: String, onSignOut: () -> Unit, onQuit: () -> Unit) {
    var menuOpen by remember { mutableStateOf(false) }
    // Esc (and the mouse's back button) closes it, like the other menus.
    BackHandler(enabled = menuOpen) { menuOpen = false }
    val menu = remember { MutableTransitionState(false) }
    menu.targetState = menuOpen
    Box {
        Box(
            modifier = Modifier
                .size(AVATAR)
                .pressable(onClick = { menuOpen = true }, pressedScale = 0.9f)
                .clip(CircleShape)
                .background(ZColors.Surface2)
                .border(1.dp, ZColors.Hairline, CircleShape),
            contentAlignment = Alignment.Center,
        ) {
            Text(
                text = username.take(1).uppercase().ifEmpty { "?" },
                style = MaterialTheme.typography.labelLarge,
                color = ZColors.TextPrimary,
            )
        }
        // Kept while it animates away. A tap outside or back closes it.
        if (menu.currentState || menu.targetState || !menu.isIdle) {
            val below = with(LocalDensity.current) { (AVATAR + 8.dp).roundToPx() }
            Popup(
                alignment = Alignment.TopEnd,
                offset = IntOffset(0, below),
                onDismissRequest = { menuOpen = false },
                properties = PopupProperties(focusable = true),
            ) {
                // Grows out of the avatar's corner and shrinks back into it.
                AnimatedVisibility(
                    visibleState = menu,
                    enter = fadeIn(Motion.fadeIn(160)) +
                        scaleIn(Motion.pop(), initialScale = 0.82f, transformOrigin = FromAvatar),
                    exit = fadeOut(Motion.fadeOut(130)) +
                        scaleOut(tween(160, easing = Motion.EmphasizedAccelerate), targetScale = 0.9f, transformOrigin = FromAvatar),
                ) {
                    AccountMenu(
                        username = username,
                        server = server,
                        onDismiss = { menuOpen = false },
                        onSignOut = {
                            menuOpen = false
                            onSignOut()
                        },
                        onQuit = {
                            menuOpen = false
                            onQuit()
                        },
                    )
                }
            }
        }
    }
}

@Composable
private fun AccountMenu(username: String, server: String, onDismiss: () -> Unit, onSignOut: () -> Unit, onQuit: () -> Unit) {
    val shape = RoundedCornerShape(20.dp)
    Column(
        Modifier
            // The room left for the shadow is part of the popup: a tap there counts as outside.
            .pointerInput(Unit) { detectTapGestures { onDismiss() } }
            .padding(start = SHADOW_ROOM, bottom = SHADOW_ROOM)
            .width(260.dp)
            .shadow(24.dp, shape, ambientColor = Color.Black, spotColor = Color.Black)
            .clip(shape)
            .background(ZColors.Surface2)
            .border(1.dp, ZColors.Hairline, shape)
            // Taps on the card that miss its rows stay on the card.
            .pointerInput(Unit) { detectTapGestures { } }
            .padding(vertical = 6.dp),
    ) {
        Column(Modifier.padding(horizontal = 18.dp, vertical = 12.dp)) {
            Text(
                username,
                style = MaterialTheme.typography.titleSmall,
                color = ZColors.TextPrimary,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Spacer(Modifier.height(2.dp))
            Text(
                server,
                style = MaterialTheme.typography.bodySmall,
                color = ZColors.TextSecondary,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        HorizontalDivider(color = ZColors.Hairline, modifier = Modifier.padding(vertical = 4.dp))
        MenuRow(R.drawable.ic_logout, "Sign out", onSignOut)
        // Closing the window keeps music playing; this stops Zotify altogether.
        MenuRow(R.drawable.ic_close, "Quit Zotify", onQuit, shortcut = "Ctrl+Q")
    }
}

@Composable
private fun MenuRow(icon: String, text: String, onClick: () -> Unit, shortcut: String? = null) {
    val interaction = remember { MutableInteractionSource() }
    val hovered by interaction.collectIsHoveredAsState()
    val highlight by animateColorAsState(
        if (hovered) Color.White.copy(alpha = 0.06f) else Color.Transparent,
        if (hovered) Motion.fadeIn(60) else Motion.fadeIn(220),
        label = "accountRow",
    )
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .hoverable(interaction)
            .pressable(onClick = onClick, pressedScale = 0.97f, interactionSource = interaction)
            .background(highlight)
            .padding(horizontal = 18.dp, vertical = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(
            painterResource(icon),
            contentDescription = null,
            tint = ZColors.TextPrimary,
            modifier = Modifier.size(20.dp),
        )
        Spacer(Modifier.width(14.dp))
        Text(text, style = MaterialTheme.typography.bodyLarge, color = ZColors.TextPrimary, modifier = Modifier.weight(1f))
        if (shortcut != null) {
            Text(shortcut, style = MaterialTheme.typography.bodySmall, color = ZColors.TextTertiary)
        }
    }
}

private val AVATAR = 40.dp

/** Room around the menu (left and below) so its shadow isn't cut off at the popup's edge. */
private val SHADOW_ROOM = 16.dp

/** The menu's top-right corner, under the avatar (the shadow room is on the other sides). */
private val FromAvatar = TransformOrigin(1f, 0f)
