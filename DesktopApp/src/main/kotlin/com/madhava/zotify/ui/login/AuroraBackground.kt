package com.madhava.zotify.ui.login

import androidx.compose.foundation.Canvas
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.platform.LocalWindowInfo
import com.madhava.zotify.ui.theme.ZColors
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.sin
import kotlinx.coroutines.delay

/**
 * Slow-drifting soft light behind the login form, as on the phone.
 *
 * The drift is so slow (one loop every 22 s) that 15 updates a second look the same as every
 * display frame, at a fraction of the work. It holds still while the window isn't focused.
 */
@Composable
fun AuroraBackground(modifier: Modifier = Modifier) {
    val phase = remember { mutableFloatStateOf(0f) }
    val focused = LocalWindowInfo.current.isWindowFocused
    LaunchedEffect(focused) {
        if (!focused) return@LaunchedEffect
        val start = System.nanoTime() - (phase.floatValue / (2 * PI) * PERIOD_NS).toLong()
        while (true) {
            val elapsed = (System.nanoTime() - start) % PERIOD_NS
            phase.floatValue = (elapsed.toDouble() / PERIOD_NS * 2 * PI).toFloat()
            delay(1000L / FPS)
        }
    }

    Canvas(modifier) {
        // Read here, in drawing only: each update repaints, nothing is rebuilt.
        val t = phase.floatValue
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

private const val PERIOD_NS = 22_000_000_000L
private const val FPS = 15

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
