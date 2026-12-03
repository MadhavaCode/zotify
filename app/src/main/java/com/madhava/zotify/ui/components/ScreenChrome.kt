package com.madhava.zotify.ui.components

import androidx.compose.animation.togetherWith
import androidx.compose.animation.SizeTransform
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.slideOutVertically
import androidx.compose.animation.slideInVertically
import androidx.compose.ui.unit.IntOffset
import androidx.compose.animation.core.VisibilityThreshold
import com.madhava.zotify.ui.theme.Motion
import androidx.annotation.DrawableRes
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.madhava.zotify.R
import com.madhava.zotify.ui.theme.ZColors

/** A soft wash of [color] across the top of a screen, fading into black. */
@Composable
fun AmbientGlow(color: Color, strength: Float, modifier: Modifier = Modifier) {
    Box(
        modifier.drawBehind {
            drawRect(
                Brush.radialGradient(
                    colors = listOf(color.copy(alpha = strength), color.copy(alpha = strength * 0.3f), Color.Transparent),
                    center = Offset(size.width * 0.12f, size.height * 0.02f),
                    radius = size.width * 1.15f,
                ),
            )
            drawRect(
                Brush.radialGradient(
                    colors = listOf(color.copy(alpha = strength * 0.5f), Color.Transparent),
                    center = Offset(size.width * 0.95f, size.height * 0.1f),
                    radius = size.width * 0.7f,
                ),
            )
            drawRect(Brush.verticalGradient(listOf(Color.Transparent, ZColors.Black), startY = size.height * 0.55f))
        },
    )
}

