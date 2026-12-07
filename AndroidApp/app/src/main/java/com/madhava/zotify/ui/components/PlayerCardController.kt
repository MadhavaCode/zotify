package com.madhava.zotify.ui.components

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.spring
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.awaitTouchSlopOrCancellation
import androidx.compose.foundation.gestures.drag
import androidx.compose.runtime.Stable
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChange
import androidx.compose.ui.input.pointer.util.VelocityTracker
import androidx.compose.ui.input.pointer.util.addPointerInputChange
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import kotlin.math.abs

/**
 * How the player card opens and closes. The card is the mini player, grown: it opens out of
 * the bar and folds back into it. [progress] 0 is the bar, 1 is the card fully open; pulling
 * the bar up (or the card's top down) moves it with your finger, and letting go finishes the
 * move with a spring that carries on at your finger's speed.
 */
@Stable
class PlayerCardController(private val scope: CoroutineScope) {
    val progress = Animatable(0f)

    /** Player (0) or Up next (1) inside the card. */
    val morph = Animatable(0f)
    var queueMode by mutableStateOf(false)
        private set

    /** Anything other than closed and still: the card can be touched and the bar is hidden. */
    var shown by mutableStateOf(false)
        private set

    private var dragging by mutableStateOf(false)

    /** Fully open and at rest (what's behind it can hold still). */
    val settled: Boolean by derivedStateOf { shown && !dragging && !progress.isRunning && progress.value >= 1f }

    /**
     * Where the mini player and the open card sit on screen (set as they're laid out).
     * Observable, so whatever is placed from them (like the bar's ghost) follows when they move.
     */
    var miniRect by mutableStateOf(Rect.Zero)
    var cardRect by mutableStateOf(Rect.Zero)

    private var job: Job? = null
    private var rawProgress = 0f

    /** Opens the card from the bar, at Up next or the player. */
    fun open(atQueue: Boolean) {
        if (!shown) setMode(atQueue)
        shown = true
        settle(1f, 0f)
    }

    /** Folds the card back into the bar. */
    fun close() {
        if (shown) settle(0f, 0f)
    }

    /** Switches between the player and Up next inside the open card. */
    fun showQueue(show: Boolean) {
        queueMode = show
        scope.launch { morph.animateTo(if (show) 1f else 0f, MORPH_SPRING) }
    }

    /** Closes at once, without animating (e.g. nothing's playing any more). */
    fun reset() {
        job?.cancel()
        dragging = false
        shown = false
        scope.launch { progress.snapTo(0f) }
    }

    /** A finger has started pulling the card (from the bar it opens at [atQueue]). */
    fun beginDrag(atQueue: Boolean) {
        job?.cancel()
        if (!shown) setMode(atQueue)
        shown = true
        dragging = true
        rawProgress = progress.value
    }

    /** The finger moved [towardOpenPx] pixels toward open (negative: toward closed). */
    fun dragBy(towardOpenPx: Float, density: Density) {
        if (!dragging) return
        rawProgress = (rawProgress + towardOpenPx / travel(density)).coerceAtLeast(0f)
        // Past fully open it gives, less and less.
        val shown = if (rawProgress > 1f) 1f + (rawProgress - 1f) * 0.25f else rawProgress
        scope.launch { progress.snapTo(shown) }
    }

    /** The finger let go, moving [towardOpenPxPerSecond]. Open or closed, whichever it was heading for. */
    fun endDrag(towardOpenPxPerSecond: Float, density: Density) {
        if (!dragging) return
        dragging = false
        val velocity = towardOpenPxPerSecond / travel(density)
        val target = when {
            velocity > 0.8f -> 1f
            velocity < -0.8f -> 0f
            progress.value > 0.35f -> 1f
            else -> 0f
        }
        settle(target, velocity)
    }

    /** Whether a pull of [towardOpenPx] would open the card if let go now (for the tick). */
    fun wouldOpen(towardOpenPx: Float, density: Density): Boolean = towardOpenPx / travel(density) > 0.35f

    /**
     * How far the card is moved, at [progress] 0, from where it sits when open: the spot in the
     * card that matches the bar (Up next's now-playing row, or the player's buttons) lies
     * exactly over the bar.
     */
    fun closedShift(density: Density, cardSize: Size = cardRect.size): Offset {
        if (miniRect == Rect.Zero || cardRect == Rect.Zero) return Offset.Zero
        with(density) {
            val (cardAnchor, miniAnchor) = if (queueMode) {
                // The now-playing row's cover, under the bar's cover.
                Offset(CARD_INSET.toPx(), CARD_INSET.toPx() + CARD_HEADER.toPx()) to
                    Offset(miniRect.left + MINI_COVER_INSET.toPx(), miniRect.top + MINI_COVER_INSET.toPx())
            } else {
                // The play button row, under the bar's middle.
                Offset(cardSize.width / 2f, cardSize.height - CARD_INSET.toPx() - CARD_CONTROLS_HALF.toPx()) to
                    Offset(miniRect.center.x, miniRect.top + MINI_ROW_HALF.toPx())
            }
            return miniAnchor - (cardRect.topLeft + cardAnchor)
        }
    }

    /** The visible part of the card at [p], in the card's own coordinates: the bar's outline at 0, all of it at 1. */
    fun window(p: Float, density: Density, cardSize: Size): Rect {
        val full = Rect(Offset.Zero, cardSize)
        if (miniRect == Rect.Zero) return full
        val shift = closedShift(density, cardSize)
        val closed = Rect(
            offset = Offset(miniRect.left - (cardRect.left + shift.x), miniRect.top - (cardRect.top + shift.y)),
            size = miniRect.size,
        )
        val t = p.coerceIn(0f, 1f)
        return Rect(
            left = closed.left + (full.left - closed.left) * t,
            top = closed.top + (full.top - closed.top) * t,
            right = closed.right + (full.right - closed.right) * t,
            bottom = closed.bottom + (full.bottom - closed.bottom) * t,
        )
    }

    /** How far a full pull is, in pixels: the distance the card travels between the bar and open. */
    private fun travel(density: Density): Float = abs(closedShift(density).y).coerceAtLeast(with(density) { 240.dp.toPx() })

    private fun setMode(atQueue: Boolean) {
        queueMode = atQueue
        scope.launch { morph.snapTo(if (atQueue) 1f else 0f) }
    }

    private fun settle(target: Float, velocity: Float) {
        job?.cancel()
        rawProgress = target
        job = scope.launch {
            progress.animateTo(target, if (target == 1f) OPEN_SPRING else CLOSE_SPRING, initialVelocity = velocity)
            if (target == 0f) shown = false
        }
    }

    private companion object {
        /** Opening: soft, with a hair of overshoot so it lands with life. */
        val OPEN_SPRING = spring<Float>(dampingRatio = 0.8f, stiffness = 280f)

        /** Closing: quicker and without overshoot, so it tucks neatly into the bar. */
        val CLOSE_SPRING = spring<Float>(dampingRatio = 0.94f, stiffness = 380f)

        /** The switch between the player and Up next: a soft spring, no wobble. */
        val MORPH_SPRING = spring<Float>(dampingRatio = 0.92f, stiffness = 380f)
    }
}

/** Layout facts shared by the card and the bar, so the bar's parts land exactly on the card's. */
internal val CARD_INSET = 24.dp
/** The card's header (40) and the gap below it (16): where the now-playing row starts. */
internal val CARD_HEADER = 56.dp
/** Half the height of the card's play button row. */
internal val CARD_CONTROLS_HALF = 38.dp
/** The bar's cover sits this far in from its top and left. */
internal val MINI_COVER_INSET = 9.dp
/** Half the height of the bar's row (66). */
internal val MINI_ROW_HALF = 33.dp

/**
 * Pull down here to fold the card back into the bar (it follows your finger). Only a
 * downward drag counts; taps and sideways moves go to whatever is underneath.
 */
fun Modifier.pullToClose(controller: PlayerCardController): Modifier = pointerInput(controller) {
    awaitEachGesture {
        val down = awaitFirstDown(requireUnconsumed = false)
        var pulling = false
        val start = awaitTouchSlopOrCancellation(down.id) { change, over ->
            if (over.y > 0f && abs(over.y) > abs(over.x)) {
                pulling = true
                change.consume()
            }
        }
        if (start == null || !pulling) return@awaitEachGesture
        val velocity = VelocityTracker().apply { addPointerInputChange(start) }
        controller.beginDrag(controller.queueMode)
        controller.dragBy(-(start.position - down.position).y, this)
        drag(start.id) { change ->
            velocity.addPointerInputChange(change)
            controller.dragBy(-change.positionChange().y, this)
            change.consume()
        }
        controller.endDrag(-velocity.calculateVelocity().y, this)
    }
}
