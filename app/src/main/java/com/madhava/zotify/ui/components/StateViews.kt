package com.madhava.zotify.ui.components

import kotlinx.coroutines.delay
import com.madhava.zotify.ui.theme.Motion
import androidx.compose.runtime.remember
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.animation.core.Animatable
import androidx.annotation.DrawableRes
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.BlendMode
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.CompositingStrategy
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import com.madhava.zotify.R
import com.madhava.zotify.data.AppError
import com.madhava.zotify.ui.theme.ZColors

/** A centered message with an icon, used for errors and empty states. */
@Composable
fun MessageView(
    @DrawableRes icon: Int,
    title: String,
    message: String,
    modifier: Modifier = Modifier,
    iconTint: Color = ZColors.TextSecondary,
    actionText: String? = null,
    onAction: (() -> Unit)? = null,
) {
    Column(
        modifier = modifier
            .fillMaxWidth()
            .padding(horizontal = 40.dp, vertical = 48.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Box(
            modifier = Modifier
                .size(72.dp)
                .clip(CircleShape)
                .background(ZColors.Surface2)
                .border(1.dp, ZColors.Hairline, CircleShape),
            contentAlignment = Alignment.Center,
        ) {
            Icon(painterResource(icon), contentDescription = null, tint = iconTint, modifier = Modifier.size(30.dp))
        }
        Spacer(Modifier.height(22.dp))
        Text(
            text = title,
            style = MaterialTheme.typography.titleLarge,
            color = ZColors.TextPrimary,
            textAlign = TextAlign.Center,
        )
        Spacer(Modifier.height(6.dp))
        Text(
            text = message,
            style = MaterialTheme.typography.bodyMedium,
            color = ZColors.TextSecondary,
            textAlign = TextAlign.Center,
        )
        if (actionText != null && onAction != null) {
            Spacer(Modifier.height(24.dp))
            SecondaryButton(text = actionText, onClick = onAction, icon = R.drawable.ic_refresh)
        }
    }
}

/**
 * A soft band of light that sweeps across placeholders, over and over, while something
 * loads. Drawn only (it never re-lays out anything), and only over the placeholders' shapes.
 */
@Composable
fun Modifier.shimmer(): Modifier {
    val transition = rememberInfiniteTransition(label = "shimmer")
    val sweep = transition.animateFloat(
        initialValue = 0f,
        targetValue = 1f,
        animationSpec = infiniteRepeatable(tween(SHIMMER_MS, easing = LinearEasing)),
        label = "sweep",
    )
    return this
        .graphicsLayer { compositingStrategy = CompositingStrategy.Offscreen }
        .drawWithContent {
            drawContent()
            val band = size.width * 0.55f
            // Slants slightly, crossing the width (and a band either side) once per sweep.
            val x = -band + (size.width + band * 2f) * sweep.value
            drawRect(
                brush = Brush.linearGradient(
                    colors = listOf(Color.Transparent, Color.White.copy(alpha = 0.07f), Color.Transparent),
                    start = Offset(x - band / 2f, 0f),
                    end = Offset(x + band / 2f, band * 0.35f),
                ),
                blendMode = BlendMode.SrcAtop,
            )
        }
}

private const val SHIMMER_MS = 1_400

/** Placeholder rows, shaped like songs, shimmering while the first page loads. */
@Composable
fun SongRowSkeletons(count: Int = 9) {
    SongRowShapes(count, Modifier.appearAfterAMoment().shimmer())
}

/**
 * Placeholders fade in only if loading takes a moment: most pages load faster than that, and
 * a placeholder flashing for a frame or two looks like a flicker.
 */
@Composable
fun Modifier.appearAfterAMoment(): Modifier {
    val alpha = remember { Animatable(0f) }
    LaunchedEffect(Unit) {
        delay(PLACEHOLDER_DELAY_MS)
        alpha.animateTo(1f, Motion.fadeIn(300))
    }
    return graphicsLayer { this.alpha = alpha.value }
}

private const val PLACEHOLDER_DELAY_MS = 180L

/**
 * An album, playlist or artist page still loading: its art, title, buttons and first songs
 * as soft shapes, laid out where they'll be, so the page fills in rather than jumps.
 */
@Composable
fun CollectionSkeleton(round: Boolean) {
    Column(Modifier.fillMaxWidth().appearAfterAMoment().shimmer()) {
        Box(Modifier.fillMaxWidth().padding(top = 4.dp), contentAlignment = Alignment.Center) {
            val size = if (round) 210.dp else 236.dp
            Box(
                Modifier
                    .size(size)
                    .clip(if (round) CircleShape else RoundedCornerShape(14.dp))
                    .background(ZColors.Surface2),
            )
        }
        Column(Modifier.padding(start = ScreenGutter, end = ScreenGutter, top = 28.dp)) {
            Box(Modifier.fillMaxWidth(0.62f).height(30.dp).clip(CircleShape).background(ZColors.Surface2))
            Spacer(Modifier.height(14.dp))
            Box(Modifier.fillMaxWidth(0.42f).height(12.dp).clip(CircleShape).background(ZColors.Surface1))
            Spacer(Modifier.height(24.dp))
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                repeat(2) {
                    Box(Modifier.weight(1f).height(54.dp).clip(CircleShape).background(ZColors.Surface2))
                }
            }
            Spacer(Modifier.height(16.dp))
        }
        SongRowShapes(count = 6, Modifier)
    }
}

@Composable
private fun SongRowShapes(count: Int, modifier: Modifier) {
    Column(modifier) {
        repeat(count) { index ->
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = ScreenGutter, vertical = 10.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.Start,
            ) {
                Box(
                    Modifier
                        .size(50.dp)
                        .clip(RoundedCornerShape(8.dp))
                        .background(ZColors.Surface2),
                )
                Spacer(Modifier.width(14.dp))
                Column {
                    Box(
                        Modifier
                            .fillMaxWidth(0.42f + (index % 3) * 0.12f)
                            .height(13.dp)
                            .clip(CircleShape)
                            .background(ZColors.Surface2),
                    )
                    Spacer(Modifier.height(9.dp))
                    Box(
                        Modifier
                            .fillMaxWidth(0.25f + (index % 2) * 0.1f)
                            .height(11.dp)
                            .clip(CircleShape)
                            .background(ZColors.Surface1),
                    )
                }
            }
        }
    }
}

/** The small spinner at the end of a list while the next page loads. */
@Composable
fun LoadingMore() {
    Box(Modifier.fillMaxWidth().padding(20.dp), contentAlignment = Alignment.Center) {
        CircularProgressIndicator(
            color = ZColors.TextSecondary,
            strokeWidth = 2.dp,
            modifier = Modifier.size(22.dp),
        )
    }
}

/** A full-width spinner while a page's content loads. */
@Composable
fun LoadingView() {
    Box(Modifier.fillMaxWidth().padding(vertical = 64.dp), contentAlignment = Alignment.Center) {
        CircularProgressIndicator(
            color = ZColors.TextSecondary,
            strokeWidth = 2.5.dp,
            modifier = Modifier.size(28.dp),
        )
    }
}

/**
 * Why something couldn't load, with a way out: try again, or sign in again when the
 * saved login stopped working.
 */
@Composable
fun ErrorView(error: AppError, onRetry: () -> Unit, onSignOut: () -> Unit) {
    val (icon, tint) = when (error) {
        AppError.TailscaleOff, AppError.Unreachable, AppError.Offline, AppError.Timeout ->
            R.drawable.ic_cloud_off to ZColors.TextSecondary
        AppError.WrongLogin -> R.drawable.ic_lock to ZColors.Error
        else -> R.drawable.ic_error to ZColors.Error
    }
    if (error == AppError.WrongLogin) {
        MessageView(
            icon = icon,
            iconTint = tint,
            title = "Login no longer works",
            message = "Your password may have changed. Sign in again.",
            actionText = "Sign in again",
            onAction = onSignOut,
        )
    } else {
        MessageView(
            icon = icon,
            iconTint = tint,
            title = error.title,
            message = error.message,
            actionText = "Try again",
            onAction = onRetry,
        )
    }
}

/** Placeholder tiles, two per row, shimmering while a grid loads. */
@Composable
fun GridSkeletons(rows: Int = 3) {
    Column(
        Modifier
            .appearAfterAMoment()
            .shimmer()
            .padding(horizontal = ScreenGutter),
    ) {
        repeat(rows) {
            Row(horizontalArrangement = Arrangement.spacedBy(16.dp), modifier = Modifier.padding(bottom = 26.dp)) {
                repeat(2) {
                    Column(Modifier.weight(1f)) {
                        Box(
                            Modifier
                                .fillMaxWidth()
                                .aspectRatio(1f)
                                .clip(RoundedCornerShape(10.dp))
                                .background(ZColors.Surface2),
                        )
                        Spacer(Modifier.height(10.dp))
                        Box(
                            Modifier
                                .fillMaxWidth(0.7f)
                                .height(12.dp)
                                .clip(CircleShape)
                                .background(ZColors.Surface2),
                        )
                    }
                }
            }
        }
    }
}
