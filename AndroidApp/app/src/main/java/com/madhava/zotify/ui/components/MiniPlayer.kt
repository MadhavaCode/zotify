package com.madhava.zotify.ui.components

import androidx.compose.animation.SizeTransform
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

/** What's inside the bar: cover, title and artist, the three buttons, and the progress line. */
@Composable
private fun MiniPlayerContent(
    state: PlayerState,
    nowPlaying: NowPlaying,
    progress: () -> Float,
    ticking: Boolean,
    scrollTitle: Boolean,
    direction: Int,
    interactive: Boolean,
    onPlayPause: () -> Unit,
    onNext: () -> Unit,
    onPrevious: () -> Unit,
    showSong: (() -> Boolean)? = null,
) {
    val accent = LocalAccent.current
    val nudge = with(LocalDensity.current) { SWIPE_NUDGE.roundToPx() }
    // Hidden but still taking its room, so everything else stays where it is. Checked while
    // drawing, so showing or hiding it costs nothing.
    val songModifier = if (showSong == null) Modifier else Modifier.graphicsLayer { alpha = if (showSong()) 1f else 0f }

    // Refresh the progress line a few times a second while playing.
    // Drawn only, so the bar itself never re-lays out. Playing, it steps a few times a second
    // (under a pixel each time, so it reads as smooth without redrawing every frame); a seek
    // glides it to the new spot; a new song starts it from the beginning.
    val fraction = remember { Animatable(progress()) }
    LaunchedEffect(ticking, nowPlaying.songId) {
        fraction.snapTo(progress())
        while (ticking) {
            delay(PROGRESS_TICK_MS)
            val next = progress()
            if (abs(next - fraction.value) > 0.02f) {
                launch { fraction.animateTo(next, Motion.settle()) }
            } else if (!fraction.isRunning) {
                fraction.snapTo(next)
            }
        }
    }

    Row(
        modifier = Modifier
            .fillMaxWidth()
            .height(66.dp)
            .padding(start = MINI_COVER_INSET, end = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        AnimatedContent(
            targetState = nowPlaying.coverArtId,
            transitionSpec = {
                songChange(direction = direction, nudge = nudge) {
                    (fadeIn(tween(SONG_CHANGE_MS)) + scaleIn(tween(SONG_CHANGE_MS), initialScale = 0.85f)) togetherWith
                        (fadeOut(tween(SONG_CHANGE_MS / 2)) + scaleOut(tween(SONG_CHANGE_MS / 2), targetScale = 1.05f))
                }
            },
            label = "miniCover",
            modifier = songModifier,
        ) { cover ->
            CoverArt(coverArtId = cover, size = 48.dp, corner = 12.dp)
        }
        // The text column starts inside a soft fade zone, so a scrolling title fades
        // out at both edges instead of being cut off.
        Spacer(Modifier.width(2.dp))
        // Title and artist change together, in step with the cover.
        AnimatedContent(
            targetState = nowPlaying.title to nowPlaying.artist,
            transitionSpec = {
                songChange(direction = direction, nudge = nudge) {
                    (fadeIn(tween(SONG_CHANGE_MS)) + slideInVertically(tween(SONG_CHANGE_MS)) { it / 3 }) togetherWith
                        (fadeOut(tween(SONG_CHANGE_MS / 2)) + slideOutVertically(tween(SONG_CHANGE_MS / 2)) { -it / 3 })
                }
            },
            label = "miniText",
            modifier = Modifier.weight(1f).then(songModifier),
        ) { (title, artist) ->
            Column {
                Box(Modifier.fadingEdges(FADE)) {
                    Text(
                        text = title,
                        style = MaterialTheme.typography.titleSmall,
                        color = ZColors.TextPrimary,
                        maxLines = 1,
                        overflow = if (scrollTitle) TextOverflow.Clip else TextOverflow.Ellipsis,
                        // Marquee outside, padding inside: the text starts clear of the fade
                        // and scrolls through it.
                        modifier = if (scrollTitle) {
                            Modifier
                                .basicMarquee(
                                    iterations = Int.MAX_VALUE,
                                    initialDelayMillis = 2000,
                                    spacing = MarqueeSpacing(40.dp),
                                )
                                .padding(horizontal = FADE)
                        } else {
                            Modifier.padding(horizontal = FADE)
                        },
                    )
                }
                Spacer(Modifier.height(2.dp))
                val error = state.error
                Text(
                    text = error?.title ?: artist,
                    style = MaterialTheme.typography.bodySmall,
                    color = if (error != null) ZColors.Error else ZColors.TextSecondary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.padding(horizontal = FADE),
                )
            }
        }
        Spacer(Modifier.width(2.dp))
        if (interactive) {
            IconCircleButton(
                icon = R.drawable.ic_skip_previous,
                contentDescription = "Previous",
                onClick = onPrevious,
                size = 42.dp,
                iconSize = 28.dp,
            )
        } else {
            StillIcon(R.drawable.ic_skip_previous, size = 42.dp, iconSize = 28.dp)
        }
        PlayPauseButton(state = state, onClick = onPlayPause, interactive = interactive)
        if (interactive) {
            IconCircleButton(
                icon = R.drawable.ic_skip_next,
                contentDescription = "Next",
                onClick = onNext,
                enabled = state.hasNext,
                size = 42.dp,
                iconSize = 28.dp,
            )
        } else {
            StillIcon(R.drawable.ic_skip_next, size = 42.dp, iconSize = 28.dp, dim = !state.hasNext)
        }
    }
    // Progress line.
    Box(
        Modifier
            .fillMaxWidth()
            .height(2.dp)
            .padding(horizontal = 18.dp)
            .clip(CircleShape)
            .background(ZColors.Hairline),
    ) {
        Box(
            Modifier
                .fillMaxSize()
                .drawBehind { drawRect(accent, size = Size(size.width * fraction.value.coerceIn(0f, 1f), size.height)) },
        )
    }
    Spacer(Modifier.height(6.dp))
}

private const val PROGRESS_TICK_MS = 250L

/** An icon that looks like an [IconCircleButton] but isn't one (nothing to touch). */
@Composable
private fun StillIcon(@DrawableRes icon: Int, size: Dp, iconSize: Dp, dim: Boolean = false) {
    Box(Modifier.size(size), contentAlignment = Alignment.Center) {
        Icon(
            painter = painterResource(icon),
            contentDescription = null,
            tint = if (dim) ZColors.TextPrimary.copy(alpha = 0.35f) else ZColors.TextPrimary,
            modifier = Modifier.size(iconSize),
        )
    }
}

private val FADE = 10.dp

/** How far the new song drifts in from the side after a sideways swipe. */
private val SWIPE_NUDGE = 18.dp

/**
 * The song-change animation: [default] normally; after a sideways swipe ([direction] -1 for
 * next, 1 for previous), the new song drifts in a little from the side the finger went
 * toward while the old one drifts out the other way, both fading.
 */
private fun AnimatedContentTransitionScope<*>.songChange(
    direction: Int,
    nudge: Int,
    default: () -> ContentTransform,
): ContentTransform {
    if (direction == 0) return default()
    val easing = FastOutSlowInEasing
    return (fadeIn(tween(SONG_CHANGE_MS)) + slideInHorizontally(tween(SONG_CHANGE_MS, easing = easing)) { -direction * nudge }) togetherWith
        (fadeOut(tween(SONG_CHANGE_MS / 2)) + slideOutHorizontally(tween(SONG_CHANGE_MS / 2, easing = easing)) { direction * nudge })
}

/** What a sideways swipe on the bar is about to do once you let go. */
private enum class BarSwipe { None, Next, Previous }

/** The bar's swipes, and which way the song last changed (for its animation). */
private class BarGestures(val modifier: Modifier, private val directionState: () -> Int) {
    /** -1 just after a swipe to the next song, 1 after one to the previous; 0 otherwise. */
    val direction: Int get() = directionState()
}

/**
 * Swipes on the bar. Up: the player card grows out of the bar at Up next and follows your
 * finger; let go past about a third (or flick) and it opens, otherwise it folds back. You
 * feel a tick when a pull is far enough to open. Sideways: nothing moves; once the swipe is
 * far enough you feel a tick (and another if you go back), and letting go changes the song.
 */
@Composable
private fun rememberBarGestures(
    canGoNext: Boolean,
    onNext: () -> Unit,
    onPrevious: () -> Unit,
    card: PlayerCardController,
): BarGestures {
    val scope = rememberCoroutineScope()
    val haptics = LocalHapticFeedback.current
    var direction by remember { mutableIntStateOf(0) }
    var directionReset by remember { mutableStateOf<Job?>(null) }
    val next by rememberUpdatedState(onNext)
    val previous by rememberUpdatedState(onPrevious)
    val nextAllowed by rememberUpdatedState(canGoNext)

    val modifier = Modifier.pointerInput(card) {
        val armAt = 40.dp.toPx()
        val flickAt = 16.dp.toPx()
        awaitEachGesture {
            val down = awaitFirstDown(requireUnconsumed = false)
            var vertical = false
            val start = awaitTouchSlopOrCancellation(down.id) { change, over ->
                vertical = abs(over.y) > abs(over.x)
                change.consume()
            } ?: return@awaitEachGesture
            val velocity = VelocityTracker().apply { addPointerInputChange(start) }
            var total = start.position - down.position

            if (vertical) {
                // Up: the card comes out of the bar under your finger. (Down does nothing.)
                if (total.y > 0f) return@awaitEachGesture
                card.beginDrag(atQueue = true)
                card.dragBy(-total.y, this)
                var willOpen = false
                drag(start.id) { change ->
                    velocity.addPointerInputChange(change)
                    total += change.positionChange()
                    card.dragBy(-change.positionChange().y, this)
                    change.consume()
                    val now = card.wouldOpen(-total.y, this)
                    if (now != willOpen) {
                        willOpen = now
                        haptics.performHapticFeedback(
                            if (now) HapticFeedbackType.GestureThresholdActivate else HapticFeedbackType.SegmentTick,
                        )
                    }
                }
                card.endDrag(-velocity.calculateVelocity().y, this)
                return@awaitEachGesture
            }

            var armed = BarSwipe.None
            fun update() {
                val now = when {
                    total.x <= -armAt && nextAllowed -> BarSwipe.Next
                    total.x >= armAt -> BarSwipe.Previous
                    else -> BarSwipe.None
                }
                if (now != armed) {
                    haptics.performHapticFeedback(
                        if (now != BarSwipe.None) HapticFeedbackType.GestureThresholdActivate else HapticFeedbackType.SegmentTick,
                    )
                    armed = now
                }
            }
            update()
            drag(start.id) { change ->
                velocity.addPointerInputChange(change)
                total += change.positionChange()
                change.consume()
                update()
            }

            // Let go: what's armed happens; a quick flick counts too.
            val fling = velocity.calculateVelocity()
            val action = when {
                armed != BarSwipe.None -> armed
                fling.x < -1200f && total.x < -flickAt && nextAllowed -> BarSwipe.Next
                fling.x > 1200f && total.x > flickAt -> BarSwipe.Previous
                else -> BarSwipe.None
            }
            if (action == BarSwipe.None) return@awaitEachGesture
            if (armed == BarSwipe.None) haptics.performHapticFeedback(HapticFeedbackType.GestureThresholdActivate)
            direction = if (action == BarSwipe.Next) -1 else 1
            if (action == BarSwipe.Next) next() else previous()
            // Songs that change later on their own animate the usual way.
            directionReset?.cancel()
            directionReset = scope.launch {
                delay(SONG_CHANGE_MS + 600L)
                direction = 0
            }
        }
    }
    return BarGestures(modifier = modifier, directionState = { direction })
}

/** Fades content out over [width] at the left and right edges. */
private fun Modifier.fadingEdges(width: Dp) = this
    .graphicsLayer { compositingStrategy = CompositingStrategy.Offscreen }
    .drawWithContent {
        drawContent()
        val edge = (width.toPx() / size.width).coerceIn(0f, 0.5f)
        drawRect(
            brush = Brush.horizontalGradient(
                0f to Color.Transparent,
                edge to Color.Black,
                1f - edge to Color.Black,
                1f to Color.Transparent,
            ),
            blendMode = BlendMode.DstIn,
        )
    }

/** White play/pause circle; shows a spinner while the song is loading. Shared with the player card. */
@Composable
internal fun PlayPauseButton(
    state: PlayerState,
    onClick: () -> Unit,
    size: Dp = 44.dp,
    iconSize: Dp = 26.dp,
    interactive: Boolean = true,
) {
    val showPause = state.playWhenReady && state.error == null
    val buffering = state.isBuffering && state.playWhenReady
    Box(
        modifier = Modifier
            .size(size)
            .then(
                if (interactive) {
                    Modifier.pressable(
                        onClick = onClick,
                        pressedScale = 0.86f,
                        haptic = if (showPause) HapticFeedbackType.ToggleOff else HapticFeedbackType.ToggleOn,
                    )
                } else {
                    Modifier
                },
            )
            .clip(CircleShape)
            .background(ZColors.TextPrimary),
        contentAlignment = Alignment.Center,
    ) {
        AnimatedContent(
            targetState = when {
                buffering -> 0
                showPause -> 1
                else -> 2
            },
            transitionSpec = {
                // The new icon pops in as the old one shrinks away; the button itself stays put.
                (fadeIn(Motion.fadeIn(160)) + scaleIn(Motion.pop(), initialScale = 0.55f)) togetherWith
                    (fadeOut(Motion.fadeOut(100)) + scaleOut(Motion.fadeOut(140), targetScale = 0.55f)) using
                    SizeTransform(clip = false)
            },
            label = "playPause",
        ) { mode ->
            when (mode) {
                0 -> CircularProgressIndicator(
                    color = ZColors.Black,
                    strokeWidth = 2.dp,
                    modifier = Modifier.size(iconSize * 0.7f),
                )
                else -> Icon(
                    painter = painterResource(if (mode == 1) R.drawable.ic_pause else R.drawable.ic_play_arrow),
                    contentDescription = if (mode == 1) "Pause" else "Play",
                    tint = ZColors.Black,
                    modifier = Modifier.size(iconSize),
                )
            }
        }
    }
}
