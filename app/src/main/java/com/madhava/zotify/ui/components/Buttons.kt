package com.madhava.zotify.ui.components

import androidx.compose.ui.unit.IntSize
import androidx.compose.animation.core.VisibilityThreshold
import androidx.compose.animation.SizeTransform
import androidx.compose.animation.animateColorAsState
import com.madhava.zotify.ui.theme.Motion
import androidx.annotation.DrawableRes
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.TextAutoSize
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.madhava.zotify.R
import com.madhava.zotify.ui.theme.LocalAccent
import com.madhava.zotify.ui.theme.ZColors

/** The main call to action: a white pill with black text. Shows a spinner while [loading]. */
@Composable
fun PrimaryButton(
    text: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    @DrawableRes icon: Int? = null,
    loading: Boolean = false,
    enabled: Boolean = true,
) {
    PillButton(
        text = text,
        onClick = onClick,
        modifier = modifier,
        icon = icon,
        loading = loading,
        enabled = enabled,
        container = ZColors.TextPrimary,
        content = ZColors.Black,
        border = Color.Transparent,
    )
}

/** A quieter pill: dark glass with a hairline edge. */
@Composable
fun SecondaryButton(
    text: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    @DrawableRes icon: Int? = null,
    height: Dp = 44.dp,
) {
    PillButton(
        text = text,
        onClick = onClick,
        modifier = modifier,
        icon = icon,
        loading = false,
        enabled = true,
        container = ZColors.Surface2,
        content = ZColors.TextPrimary,
        border = ZColors.Hairline,
        height = height,
    )
}

/**
 * Shuffle on/off. Off it's the white call-to-action pill (or, with [quiet], the dark glass
 * pill used next to a Play button); on it glows in the artwork accent and reads
 * "Shuffle on", so it's obvious at a glance.
 */
@Composable
fun ShuffleButton(
    on: Boolean,
    loading: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    quiet: Boolean = false,
) {
    val accent = LocalAccent.current
    // How "on" it looks, 0 to 1. The colors are mixed from it and the live accent, so the
    // glow follows the accent in step with the rest of the app when the song changes.
    val onness by animateFloatAsState(if (on) 1f else 0f, Motion.fadeIn(300), label = "shuffleOn")
    val offContainer = if (quiet) ZColors.Surface2 else ZColors.TextPrimary
    val offContent = if (quiet) ZColors.TextPrimary else ZColors.Black
    val offBorder = if (quiet) ZColors.Hairline else Color.Transparent
    PillButton(
        text = if (on) "Shuffle on" else "Shuffle",
        onClick = onClick,
        modifier = modifier.semantics { stateDescription = if (on) "On" else "Off" },
        icon = R.drawable.ic_shuffle,
        loading = loading,
        enabled = true,
        container = lerp(offContainer, accent.copy(alpha = 0.16f), onness),
        content = lerp(offContent, accent, onness),
        border = lerp(offBorder, accent.copy(alpha = 0.55f), onness),
        haptic = if (on) HapticFeedbackType.ToggleOff else HapticFeedbackType.ToggleOn,
    )
}

