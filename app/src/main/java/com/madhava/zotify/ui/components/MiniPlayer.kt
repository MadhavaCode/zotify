package com.madhava.zotify.ui.components

import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.draw.drawBehind
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.Animatable
import com.madhava.zotify.ui.theme.Motion
import androidx.annotation.DrawableRes
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.AnimatedContentTransitionScope
import androidx.compose.animation.ContentTransform
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.animation.slideOutVertically
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.MarqueeSpacing
import androidx.compose.foundation.background
import androidx.compose.foundation.basicMarquee
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.awaitTouchSlopOrCancellation
import androidx.compose.foundation.gestures.drag
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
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
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.graphics.BlendMode
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.CompositingStrategy
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChange
import androidx.compose.ui.input.pointer.util.VelocityTracker
import androidx.compose.ui.input.pointer.util.addPointerInputChange
import androidx.compose.ui.layout.boundsInRoot
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.madhava.zotify.R
import com.madhava.zotify.playback.NowPlaying
import com.madhava.zotify.playback.PlayerState
import com.madhava.zotify.ui.theme.LocalAccent
import com.madhava.zotify.ui.theme.LocalCovered
import com.madhava.zotify.ui.theme.ZColors
import kotlin.math.abs
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/**
 * The floating player bar: cover, title, artist, previous, play/pause, next, and a thin
 * progress line. Tap it to open the player card; pull it up and the card grows out of it
 * at Up next, following your finger. Swipe left for the next song, right for the previous
 * one: the bar stays put (you feel a tick once the swipe is far enough), and the new song
 * drifts in from that side.
 */
@Composable
fun MiniPlayer(
    state: PlayerState,
    progress: () -> Float,
    onPlayPause: () -> Unit,
    onNext: () -> Unit,
    onPrevious: () -> Unit,
    card: PlayerCardController,
    modifier: Modifier = Modifier,
) {
    val nowPlaying = state.nowPlaying ?: return
    val accent = LocalAccent.current
    val shape = RoundedCornerShape(22.dp)
    // Under the player card: hold still (no scrolling title, no ticking progress line).
    val covered = LocalCovered.current
    val moving = state.isPlaying && !covered

    val gestures = rememberBarGestures(
        canGoNext = state.hasNext,
        onNext = onNext,
        onPrevious = onPrevious,
        card = card,
    )

    Column(
        modifier = modifier
            // Where the bar is, so the card can grow out of exactly this spot.
            .onGloballyPositioned { card.miniRect = it.boundsInRoot() }
            // While the card is out, the card is the bar: this one steps aside.
            .graphicsLayer { alpha = if (card.shown) 0f else 1f }
            .fillMaxWidth()
            .pressable(onClick = { card.open(atQueue = false) }, pressedScale = 0.98f)
            .then(gestures.modifier)
            .semantics {
                customActions = listOf(
                    CustomAccessibilityAction("Previous") { onPrevious(); true },
                    CustomAccessibilityAction("Next") { onNext(); true },
                    CustomAccessibilityAction("Up next") { card.open(atQueue = true); true },
                )
            }
            .clip(shape)
            .background(lerp(ZColors.Surface2, accent, 0.14f))
            .border(1.dp, ZColors.Hairline, shape),
    ) {
        MiniPlayerContent(
            state = state,
            nowPlaying = nowPlaying,
            progress = progress,
            ticking = moving,
            scrollTitle = moving,
            direction = gestures.direction,
            interactive = true,
            onPlayPause = onPlayPause,
            onNext = onNext,
            onPrevious = onPrevious,
        )
    }
}

/**
 * The bar's look, still and untouchable, for the player card to lay over itself while it's
 * still bar-sized: the first frame of opening looks exactly like the bar. Without [showSong]
 * it's only the buttons and progress line (the card shows the same cover and title itself).
 */
@Composable
fun MiniPlayerGhost(state: PlayerState, progress: () -> Float, showSong: () -> Boolean, modifier: Modifier = Modifier) {
    val nowPlaying = state.nowPlaying ?: return
    Column(modifier) {
        MiniPlayerContent(
            state = state,
            nowPlaying = nowPlaying,
            progress = progress,
            ticking = false,
            scrollTitle = false,
            direction = 0,
            interactive = false,
            showSong = showSong,
            onPlayPause = {},
            onNext = {},
            onPrevious = {},
        )
    }
}

