package com.madhava.zotify.ui.components

import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.snap
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.MarqueeSpacing
import androidx.compose.foundation.background
import androidx.compose.foundation.basicMarquee
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.CompositingStrategy
import androidx.compose.ui.graphics.Outline
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.coerceAtLeast
import androidx.compose.ui.unit.coerceAtMost
import androidx.compose.ui.unit.dp
import coil3.imageLoader
import coil3.request.ImageRequest
import com.madhava.zotify.R
import com.madhava.zotify.data.CoverSize
import com.madhava.zotify.data.SubsonicUrls
import com.madhava.zotify.playback.NowPlaying
import com.madhava.zotify.playback.PlayerState
import com.madhava.zotify.playback.QueueEntry
import com.madhava.zotify.playback.RemovedEntry
import com.madhava.zotify.ui.theme.LocalAccent
import com.madhava.zotify.ui.theme.TabularNumbers
import com.madhava.zotify.ui.theme.ZColors
import kotlin.math.roundToInt
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.StateFlow

/** What the Up next part of the card can do with the queue. */
class UpNextActions(
    val onPlay: (key: Long) -> Unit,
    val onMove: (from: Int, to: Int) -> Unit,
    val onRemove: (key: Long) -> RemovedEntry?,
    val onUndo: (RemovedEntry) -> Unit,
)

/**
 * The player card: big cover, title and artist, a seek bar, previous / play-pause / next,
 * and a heart; or, at Up next, the song small at the top with the queue underneath. It is
 * the mini player grown: it opens out of the bar (pull the bar up and it follows your finger)
 * and folds back into it (tap outside, ✕, back, or pull its top down). It sits in the middle
 * of the screen; the seek bar and buttons never move between the player and Up next.
 */
@Composable
fun PlayerCard(
    controller: PlayerCardController,
    state: PlayerState,
    barProgress: () -> Float,
    positionMs: () -> Long,
    durationMs: () -> Long,
    onSeek: (Long) -> Unit,
    onPlayPause: () -> Unit,
    onNext: () -> Unit,
    onPrevious: () -> Unit,
    liked: Boolean,
    onToggleLike: () -> Unit,
    onToggleDownload: () -> Unit,
    upNext: StateFlow<List<QueueEntry>>,
    upNextActions: UpNextActions,
) {
    CardBackHandler(controller)

    // Keep showing the last song while the card folds away.
    var last by remember { mutableStateOf<NowPlaying?>(null) }
    val current = state.nowPlaying
    SideEffect { if (current != null) last = current }
    val nowPlaying = current ?: last ?: return

    BoxWithConstraints(Modifier.fillMaxSize()) {
        Scrim(controller)

        // Centered on the screen: the same room above and below, clear of the status bar
        // and the navigation buttons, whichever is taller.
        val top = WindowInsets.statusBars.asPaddingValues().calculateTopPadding()
        val bottom = WindowInsets.navigationBars.asPaddingValues().calculateBottomPadding()
        val edge = maxOf(top, bottom) + CARD_MARGIN
        // The cover is as big as the card is wide, unless the screen is too short for that.
        val coverSize = (minOf(maxWidth, 480.dp) - (CARD_MARGIN + CARD_PADDING) * 2)
            .coerceAtMost(maxHeight - edge * 2 - CARD_PADDING * 2 - CARD_CONTENT)
            .coerceAtLeast(120.dp)

        CenteredCard(controller) {
            CardContent(
                controller = controller,
                nowPlaying = nowPlaying,
                state = state,
                coverSize = coverSize,
                barProgress = barProgress,
                positionMs = positionMs,
                durationMs = durationMs,
                onSeek = onSeek,
                onPlayPause = onPlayPause,
                onNext = onNext,
                onPrevious = onPrevious,
                liked = liked,
                onToggleLike = onToggleLike,
                onToggleDownload = onToggleDownload,
                upNext = upNext,
                upNextActions = upNextActions,
            )
        }
    }
}

/*
 * The card's own parts read whether it's out ([PlayerCardController.shown]) and which side
 * it's on ([PlayerCardController.queueMode]) themselves, in small pieces or while drawing, so
 * opening it or switching sides only touches those pieces, never the whole card: the first
 * frame of opening has almost nothing to do.
 */

/** Back from Up next goes to the player; back from the player folds the card away. */
@Composable
private fun CardBackHandler(controller: PlayerCardController) {
    BackHandler(enabled = controller.shown) {
        if (controller.queueMode) controller.showQueue(false) else controller.close()
    }
}

/** The dim behind the card: deepens as it opens. Only touchable while the card is out. */
@Composable
private fun Scrim(controller: PlayerCardController) {
    Box(
        Modifier
            .fillMaxSize()
            .graphicsLayer { alpha = SCRIM_ALPHA * controller.progress.value.coerceIn(0f, 1f) }
            .background(Color.Black)
            .then(
                if (controller.shown) Modifier.pointerInput(Unit) { detectTapGestures { controller.close() } } else Modifier,
            ),
    )
}

/**
 * Puts the card in the middle of the screen and tells [controller] where that is. The card
 * is always built (so opening never waits for it), but while it's closed it's placed off
 * screen, where it can't be seen or touched.
 */
@Composable
private fun CenteredCard(controller: PlayerCardController, content: @Composable () -> Unit) {
    Layout(content = content, modifier = Modifier.fillMaxSize()) { measurables, constraints ->
        val margin = CARD_MARGIN.roundToPx()
        val width = minOf(constraints.maxWidth - margin * 2, 480.dp.roundToPx())
        val card = measurables.first().measure(
            Constraints(minWidth = width, maxWidth = width, maxHeight = constraints.maxHeight),
        )
        val x = (constraints.maxWidth - card.width) / 2
        val y = (constraints.maxHeight - card.height) / 2
        controller.cardRect = Rect(x.toFloat(), y.toFloat(), (x + card.width).toFloat(), (y + card.height).toFloat())
        layout(constraints.maxWidth, constraints.maxHeight) {
            if (controller.shown) card.place(x, y) else card.place(x, constraints.maxHeight + card.height)
        }
    }
}

