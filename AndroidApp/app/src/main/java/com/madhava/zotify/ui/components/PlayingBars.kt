package com.madhava.zotify.ui.components

import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.State
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.madhava.zotify.ui.theme.LocalCovered

/**
 * Three bouncing bars that mean "this song is playing". They settle when paused, and they
 * stop moving entirely when settled or covered (nothing runs in the background).
 */
@Composable
fun PlayingBars(
    animating: Boolean,
    color: Color,
    modifier: Modifier = Modifier,
    size: Dp = 16.dp,
) {
    val active = animating && !LocalCovered.current
    val motion by animateFloatAsState(if (active) 1f else 0f, tween(300), label = "motion")
    val resting = floatArrayOf(0.35f, 0.6f, 0.45f)
    // The bounce only runs while it can be seen moving.
    val bounces = if (active || motion > 0f) bounces() else null

    Canvas(modifier.size(size)) {
        val gap = this.size.width * 0.16f
        val barWidth = (this.size.width - gap * 2) / 3
        for (i in 0 until 3) {
            val bounce = bounces?.get(i)?.value ?: resting[i]
            val level = resting[i] + (bounce - resting[i]) * motion
            val barHeight = this.size.height * level
            drawRoundRect(
                color = color,
                topLeft = Offset(i * (barWidth + gap), this.size.height - barHeight),
                size = Size(barWidth, barHeight),
                cornerRadius = CornerRadius(barWidth / 2),
            )
        }
    }
}

@Composable
private fun bounces(): List<State<Float>> {
    val transition = rememberInfiniteTransition(label = "bars")
    val speeds = intArrayOf(520, 410, 610)
    return speeds.mapIndexed { i, speed ->
        transition.animateFloat(
            initialValue = 0.25f + i * 0.12f,
            targetValue = 1f,
            animationSpec = infiniteRepeatable(tween(speed), RepeatMode.Reverse),
            label = "bar$i",
        )
    }
}
