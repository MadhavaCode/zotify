package com.madhava.zotify.ui.login

import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.DrawScope
import com.madhava.zotify.ui.theme.ZColors
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.sin

/** Slow-drifting soft light behind the login form. */
@Composable
fun AuroraBackground(modifier: Modifier = Modifier) {
    val transition = rememberInfiniteTransition(label = "aurora")
    val t by transition.animateFloat(
        initialValue = 0f,
        targetValue = (2 * PI).toFloat(),
        animationSpec = infiniteRepeatable(tween(durationMillis = 22_000, easing = LinearEasing)),
        label = "drift",
    )

    Canvas(modifier) {
        drawRect(ZColors.Black)
        glow(Color(0xFF4C55E0), 0.30f, x = 0.18f + 0.07f * cos(t), y = 0.12f + 0.05f * sin(t), radius = 0.95f)
        glow(Color(0xFF8E5CF7), 0.22f, x = 0.82f + 0.06f * sin(t * 1.3f), y = 0.06f + 0.06f * cos(t), radius = 0.8f)
        glow(Color(0xFF26B3A8), 0.13f, x = 0.62f + 0.08f * cos(t * 0.7f), y = 0.34f + 0.04f * sin(t * 1.6f), radius = 0.7f)
        // Fade to black so the form sits on a calm background.
        drawRect(
            Brush.verticalGradient(
                0.25f to Color.Transparent,
                0.72f to ZColors.Black.copy(alpha = 0.85f),
                1f to ZColors.Black,
            ),
        )
    }
}

private fun DrawScope.glow(color: Color, alpha: Float, x: Float, y: Float, radius: Float) {
    val center = Offset(size.width * x, size.height * y)
    val r = size.width * radius
    drawCircle(
        brush = Brush.radialGradient(
            colors = listOf(color.copy(alpha = alpha), color.copy(alpha = alpha * 0.35f), Color.Transparent),
            center = center,
            radius = r,
        ),
        radius = r,
        center = center,
    )
}
