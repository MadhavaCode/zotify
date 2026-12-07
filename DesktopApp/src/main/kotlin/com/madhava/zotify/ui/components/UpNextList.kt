package com.madhava.zotify.ui.components

import androidx.compose.foundation.hoverable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsHoveredAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.ui.input.pointer.PointerIcon
import androidx.compose.ui.input.pointer.pointerHoverIcon
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.VisibilityThreshold
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.animate
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.awaitTouchSlopOrCancellation
import androidx.compose.foundation.gestures.horizontalDrag
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListItemInfo
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.BlendMode
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.CompositingStrategy
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.hapticfeedback.HapticFeedback
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.PointerId
import androidx.compose.ui.input.pointer.PointerInputScope
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChange
import androidx.compose.ui.input.pointer.util.VelocityTracker
import androidx.compose.ui.input.pointer.util.addPointerInputChange
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import com.madhava.zotify.ui.painterResource
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.zIndex
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.madhava.zotify.R
import com.madhava.zotify.playback.QueueEntry
import com.madhava.zotify.playback.RemovedEntry
import com.madhava.zotify.ui.theme.LocalAccent
import com.madhava.zotify.ui.theme.Motion
import com.madhava.zotify.ui.theme.ZColors
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch
import kotlin.math.abs
import kotlin.math.sign

/** Height of one row in Up next. */
private val ROW_HEIGHT = 60.dp

/** Size of a row's cover (the same as the small cover above the list, so they line up). */
val UP_NEXT_COVER = 48.dp

/** Space between a cover and its text, in a row and above the list alike. */
val UP_NEXT_TEXT_GAP = 12.dp

/** The rows' side padding: the list is this much wider than the card's content on each side. */
val UP_NEXT_ROW_INSET = 8.dp

/**
 * The songs coming up, in the order they'll play. Tap one to play it; drag the handle to
 * move it; swipe it left to take it out (with Undo). [interactive] is false while the list
 * is hidden behind the player, so it ignores touches then (checked as each touch comes in,
 * so switching it costs nothing).
 */
@Composable
fun UpNextList(
    upNext: StateFlow<List<QueueEntry>>,
    shuffle: Boolean,
    interactive: () -> Boolean,
    onPlay: (key: Long) -> Unit,
    onMove: (from: Int, to: Int) -> Unit,
    onRemove: (key: Long) -> RemovedEntry?,
    onUndo: (RemovedEntry) -> Unit,
    modifier: Modifier = Modifier,
) {
    // Watched here, so a queue change only redraws the list.
    val entries by upNext.collectAsStateWithLifecycle()
    val accent = LocalAccent.current
    val density = LocalDensity.current
    val scope = rememberCoroutineScope()
    val haptics = LocalHapticFeedback.current
    val listState = rememberLazyListState()
    val currentOnMove by rememberUpdatedState(onMove)
    val reorder = remember(listState, upNext, density) {
        ReorderState(listState, upNext, scope, haptics, density, onMove = { from, to -> currentOnMove(from, to) })
    }
    // While a row is held or landing (and until the list's copy of the queue has caught up with
    // the move), show the order you made.
    val moved = reorder.order
    val idle = reorder.idle
    val caughtUp = moved != null && idle && sameOrder(moved, entries)
    val shown = if (moved == null || caughtUp) entries else moved
    if (caughtUp) SideEffect { reorder.clearOrder() }
    LaunchedEffect(moved, idle) {
        // The queue changed some other way meanwhile: show it as it is.
        if (moved != null && idle) {
            delay(600)
            reorder.clearOrder()
        }
    }

    // The last song taken out, offered back for a few seconds.
    var removed by remember { mutableStateOf<RemovedEntry?>(null) }
    LaunchedEffect(removed) {
        if (removed != null) {
            delay(4_000)
            removed = null
        }
    }

    Column(
        modifier = modifier.pointerInput(Unit) {
            // Hidden behind the player: swallow every touch before the rows see it.
            awaitPointerEventScope {
                while (true) {
                    val event = awaitPointerEvent(PointerEventPass.Initial)
                    if (!interactive()) event.changes.forEach { it.consume() }
                }
            }
        },
    ) {
        Header(count = entries.size, shuffle = shuffle, accent = accent)
        Box(
            Modifier
                .fillMaxWidth()
                .weight(1f)
                // A held row follows the finger from here, in the list's own coordinates, so
                // it stays exactly under it (and keeps going if the row scrolls out of view).
                .pointerInput(reorder) { with(reorder) { followHeldFinger() } },
        ) {
            if (shown.isEmpty()) {
                Text(
                    text = "Nothing queued after this song",
                    style = MaterialTheme.typography.bodyMedium,
                    color = ZColors.TextTertiary,
                    modifier = Modifier.align(Alignment.Center),
                )
            }
            LazyColumn(
                state = listState,
                contentPadding = PaddingValues(top = 4.dp, bottom = 28.dp),
                modifier = Modifier
                    .fillMaxSize()
                    .verticalFadingEdges(top = 12.dp, bottom = 32.dp),
            ) {
                // Rows don't get their position, so moving one never rebuilds the others.
                items(shown, key = { it.key }) { entry ->
                    // Only this row changes when it's picked up or put down (not every row).
                    val raised by remember(entry.key) { derivedStateOf { reorder.raisedOf(entry.key) } }
                    QueueRow(
                        entry = entry,
                        reorder = reorder,
                        canSwipe = { !reorder.holding },
                        onClick = {
                            haptics.performHapticFeedback(HapticFeedbackType.ContextClick)
                            onPlay(entry.key)
                        },
                        onRemove = {
                            onRemove(entry.key)?.let { removed = it }
                        },
                        handleModifier = Modifier.pointerInput(entry.key) {
                            awaitEachGesture {
                                // Picked up the moment the handle is touched. (A touch the list
                                // swallowed, while it's hidden behind the player, doesn't count.)
                                val down = awaitFirstDown()
                                if (!reorder.pickUp(entry.key, down.id)) return@awaitEachGesture
                                down.consume()
                                // Everything this finger does now is the move: the list doesn't
                                // scroll with it, the row isn't swiped or tapped. Where it goes is
                                // followed by the list (followHeldFinger).
                                while (true) {
                                    val change = awaitPointerEvent().changes.firstOrNull { it.id == down.id } ?: continue
                                    change.consume()
                                    if (!change.pressed) break
                                }
                            }
                        },
                        modifier = Modifier
                            // Above the rows it passes over, and still while it lands.
                            .zIndex(
                                when (raised) {
                                    Raised.Held -> 2f
                                    Raised.Landing -> 1f
                                    Raised.No -> 0f
                                },
                            )
                            .animateItem(
                                fadeInSpec = tween(220),
                                // The held row is always exactly where it's drawn; the others
                                // glide out of its way.
                                placementSpec = if (raised == Raised.Held) null else ROW_PLACEMENT,
                                fadeOutSpec = tween(160),
                            ),
                    )
                }
            }
            UndoPill(
                removed = removed,
                onUndo = { entry ->
                    removed = null
                    haptics.performHapticFeedback(HapticFeedbackType.Confirm)
                    onUndo(entry)
                },
                modifier = Modifier
                    .align(Alignment.BottomCenter)
                    .padding(horizontal = UP_NEXT_ROW_INSET)
                    .padding(bottom = 6.dp),
            )
        }
    }
}

/** "Up next · 312 songs", with "Shuffling" on the right while shuffle is on. */
@Composable
private fun Header(count: Int, shuffle: Boolean, accent: Color) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .height(34.dp)
            .padding(horizontal = UP_NEXT_ROW_INSET),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text("Up next", style = MaterialTheme.typography.titleSmall, color = ZColors.TextPrimary)
        if (count > 0) {
            Text(
                text = "  ·  ${songCount(count)}",
                style = MaterialTheme.typography.bodySmall,
                color = ZColors.TextTertiary,
            )
        }
        Spacer(Modifier.weight(1f))
        AnimatedVisibility(visible = shuffle, enter = fadeIn(), exit = fadeOut()) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Icon(painterResource(R.drawable.ic_shuffle), contentDescription = null, tint = accent, modifier = Modifier.size(15.dp))
                Spacer(Modifier.width(6.dp))
                Text("Shuffling", style = MaterialTheme.typography.labelMedium, color = accent)
            }
        }
    }
}

/**
 * One song in Up next: cover, title, artist and a drag handle. Remove it with the ✕ that shows
 * under the mouse, or drag it left: it slides over a red strip with a bin.
 */
@Composable
private fun QueueRow(
    entry: QueueEntry,
    reorder: ReorderState,
    canSwipe: () -> Boolean,
    onClick: () -> Unit,
    onRemove: () -> Unit,
    handleModifier: Modifier,
    modifier: Modifier = Modifier,
) {
    val scope = rememberCoroutineScope()
    val haptics = LocalHapticFeedback.current
    val swipe = remember { Animatable(0f) }
    var width by remember { mutableFloatStateOf(1f) }
    var pastThreshold by remember { mutableStateOf(false) }
    val currentOnRemove by rememberUpdatedState(onRemove)
    val shape = RoundedCornerShape(14.dp)
    val hover = remember { MutableInteractionSource() }
    val hovered by hover.collectIsHoveredAsState()
    val hoverShown by animateFloatAsState(if (hovered) 1f else 0f, Motion.fadeIn(140), label = "queueHover")

    Box(
        modifier = modifier
            .fillMaxWidth()
            .height(ROW_HEIGHT)
            .onSizeChanged { width = it.width.toFloat().coerceAtLeast(1f) }
            .semantics {
                customActions = listOf(CustomAccessibilityAction("Remove from queue") { currentOnRemove(); true })
            },
    ) {
        // Behind the row: the red strip and bin that a left swipe reveals.
        Box(
            Modifier
                .fillMaxSize()
                .padding(vertical = 3.dp)
                .graphicsLayer {
                    val reveal = (-swipe.value / (width * REMOVE_THRESHOLD)).coerceIn(0f, 1f)
                    alpha = if (swipe.value < 0f) (reveal * 1.6f).coerceAtMost(1f) else 0f
                }
                .clip(shape)
                .background(ZColors.Error.copy(alpha = 0.22f)),
            contentAlignment = Alignment.CenterEnd,
        ) {
            Icon(
                painter = painterResource(R.drawable.ic_delete),
                contentDescription = null,
                tint = ZColors.Error,
                modifier = Modifier
                    .padding(end = 12.dp)
                    .size(24.dp)
                    .graphicsLayer {
                        val reveal = (-swipe.value / (width * REMOVE_THRESHOLD)).coerceIn(0f, 1f)
                        val scale = 0.6f + 0.4f * reveal + if (reveal >= 1f) 0.12f else 0f
                        scaleX = scale
                        scaleY = scale
                    },
            )
        }

        Row(
            modifier = Modifier
                .fillMaxSize()
                .graphicsLayer {
                    translationX = swipe.value
                    val lift = reorder.liftOf(entry.key)
                    val moved = reorder.translationOf(entry.key)
                    if (lift != 0f || moved != 0f) {
                        translationY = moved
                        scaleX = 1f + LIFT_SCALE * lift
                        scaleY = 1f + LIFT_SCALE * lift
                        shadowElevation = 14.dp.toPx() * lift.coerceAtLeast(0f)
                        this.shape = shape
                    }
                }
                .clip(shape)
                .drawBehind {
                    // Solid while it's being swiped, so what's behind doesn't show through it;
                    // while held it fades in and out with the lift, along with the shadow.
                    val held = reorder.liftOf(entry.key).coerceIn(0f, 1f)
                    val solid = if (swipe.value != 0f) 1f else held
                    if (solid > 0f) drawRect(ZColors.Surface3, alpha = solid)
                    // Under the mouse: a faint light, like every other row.
                    if (hoverShown > 0f && solid < 1f) drawRect(Color.White, alpha = 0.04f * hoverShown)
                }
                .hoverable(hover)
                .pointerInput(Unit) {
                    swipeToRemove(
                        swipe = swipe,
                        width = { width },
                        canSwipe = canSwipe,
                        scope = scope,
                        onThreshold = { past ->
                            if (past != pastThreshold) {
                                pastThreshold = past
                                haptics.performHapticFeedback(
                                    if (past) HapticFeedbackType.GestureThresholdActivate else HapticFeedbackType.SegmentTick,
                                )
                            }
                        },
                        onRemove = { currentOnRemove() },
                    )
                }
                .pressable(onClick = onClick, pressedScale = 0.985f)
                .padding(start = UP_NEXT_ROW_INSET),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            CoverArt(coverArtId = entry.song.coverArtId, size = UP_NEXT_COVER, corner = 8.dp)
            Spacer(Modifier.width(UP_NEXT_TEXT_GAP))
            Column(Modifier.weight(1f)) {
                Text(
                    text = entry.song.title,
                    style = MaterialTheme.typography.titleSmall,
                    color = ZColors.TextPrimary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Spacer(Modifier.height(1.dp))
                Text(
                    text = entry.song.artist,
                    style = MaterialTheme.typography.bodySmall,
                    color = ZColors.TextSecondary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            // Remove, shown while the mouse is over the row.
            IconCircleButton(
                icon = R.drawable.ic_close,
                contentDescription = "Remove from queue",
                onClick = { currentOnRemove() },
                tint = ZColors.TextSecondary,
                size = 34.dp,
                iconSize = 18.dp,
                haptic = null,
                modifier = Modifier.graphicsLayer { alpha = hoverShown },
            )
            // The handle takes the whole touch (see handleModifier), so a tap on it never
            // plays the song.
            Box(
                modifier = Modifier
                    .size(44.dp)
                    .pointerHoverIcon(PointerIcon.Hand)
                    .then(handleModifier),
                contentAlignment = Alignment.Center,
            ) {
                // Dim at rest, bright while held (decided while drawing, not rebuilt).
                Icon(
                    painter = painterResource(R.drawable.ic_drag_handle),
                    contentDescription = "Drag to move",
                    tint = ZColors.TextPrimary,
                    modifier = Modifier
                        .size(22.dp)
                        .graphicsLayer { alpha = 0.38f + 0.62f * reorder.liftOf(entry.key).coerceIn(0f, 1f) },
                )
            }
        }
    }
}

/** How far (of the row's width) a left swipe must go to remove the song. */
private const val REMOVE_THRESHOLD = 0.4f

/**
 * Swipe left to remove. Only a clearly sideways drag counts, so scrolling the list up and
 * down never catches a row. Past [REMOVE_THRESHOLD] (or with a quick flick) the row slides
 * off and [onRemove] runs; otherwise it springs back.
 */
private suspend fun androidx.compose.ui.input.pointer.PointerInputScope.swipeToRemove(
    swipe: Animatable<Float, *>,
    width: () -> Float,
    canSwipe: () -> Boolean,
    scope: CoroutineScope,
    onThreshold: (Boolean) -> Unit,
    onRemove: () -> Unit,
) {
    awaitEachGesture {
        val down = awaitFirstDown(requireUnconsumed = false)
        var sideways = false
        val start = awaitTouchSlopOrCancellation(down.id) { change, over ->
            if (abs(over.x) > abs(over.y) * 1.3f) {
                sideways = true
                change.consume()
            }
        }
        // Not while another row is being dragged.
        if (start == null || !sideways || !canSwipe()) return@awaitEachGesture
        val velocity = VelocityTracker()
        velocity.addPointerInputChange(start)
        var offset = swipe.value + start.positionChange().x
        val ok = horizontalDrag(start.id) { change ->
            velocity.addPointerInputChange(change)
            val dx = change.positionChange().x
            // A right swipe does nothing: let it give only a little.
            offset += if (offset + dx > 0f) dx * 0.15f else dx
            change.consume()
            scope.launch { swipe.snapTo(offset) }
            onThreshold(-offset >= width() * REMOVE_THRESHOLD)
        }
        val flingX = velocity.calculateVelocity().x
        val remove = ok && offset < 0f && (-offset >= width() * REMOVE_THRESHOLD || (flingX < -1400f && -offset > 24.dp.toPx()))
        scope.launch {
            if (remove) {
                // Off it goes at the speed your finger was moving (and never slower than a
                // brisk exit), so the motion carries straight on rather than pausing.
                val speed = maxOf(-flingX, 600.dp.toPx())
                val distance = width() + swipe.value
                val millis = (distance / speed * 1000f).toInt().coerceIn(60, 240)
                swipe.animateTo(-width(), tween(millis, easing = LinearEasing))
                onRemove()
            } else {
                onThreshold(false)
                swipe.animateTo(0f, spring(dampingRatio = 0.75f, stiffness = Spring.StiffnessMedium))
            }
        }
    }
}

/** "Removed “Song”   Undo": a bar across the bottom of the list for a few seconds. */
@Composable
private fun UndoPill(removed: RemovedEntry?, onUndo: (RemovedEntry) -> Unit, modifier: Modifier = Modifier) {
    // Keep the last one while it animates away.
    var last by remember { mutableStateOf<RemovedEntry?>(null) }
    SideEffect { if (removed != null) last = removed }
    AnimatedVisibility(
        visible = removed != null,
        enter = slideInVertically(spring(dampingRatio = 0.85f, stiffness = Spring.StiffnessMediumLow)) { it } + fadeIn(tween(160)),
        exit = slideOutVertically(tween(200)) { it } + fadeOut(tween(160)),
        modifier = modifier,
    ) {
        val entry = removed ?: last ?: return@AnimatedVisibility
        val accent = LocalAccent.current
        val shape = RoundedCornerShape(16.dp)
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .height(52.dp)
                .shadow(elevation = 10.dp, shape = shape)
                .clip(shape)
                .background(lerp(ZColors.Surface3, accent, 0.10f))
                .border(1.dp, ZColors.Hairline, shape)
                .padding(start = 16.dp, end = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = "Removed “${entry.title}”",
                style = MaterialTheme.typography.bodyMedium,
                color = ZColors.TextPrimary,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f),
            )
            Box(
                modifier = Modifier
                    .height(44.dp)
                    .pressable(onClick = { onUndo(entry) }, pressedScale = 0.92f)
                    .padding(horizontal = 14.dp),
                contentAlignment = Alignment.Center,
            ) {
                Text("Undo", style = MaterialTheme.typography.labelLarge, color = accent)
            }
        }
    }
}

/** Fades the list out over [top] and [bottom] at its edges, so rows melt away instead of being cut. */
private fun Modifier.verticalFadingEdges(top: Dp, bottom: Dp) = this
    .graphicsLayer { compositingStrategy = CompositingStrategy.Offscreen }
    .drawWithContent {
        drawContent()
        val h = size.height
        if (h <= 0f) return@drawWithContent
        val t = (top.toPx() / h).coerceIn(0f, 0.5f)
        val b = (bottom.toPx() / h).coerceIn(0f, 0.5f)
        drawRect(
            brush = Brush.verticalGradient(
                0f to Color.Transparent,
                t to Color.Black,
                1f - b to Color.Black,
                1f to Color.Transparent,
            ),
            blendMode = BlendMode.DstIn,
        )
    }

/** How much a held row grows. */
private const val LIFT_SCALE = 0.025f

/** How the other rows glide out of the held row's way (and back). */
private val ROW_PLACEMENT = Motion.settle(IntOffset.VisibilityThreshold)

/** Whether a row is up off the list: held under the finger, or landing back in its place. */
private enum class Raised { No, Held, Landing }

/**
 * Near the top or bottom of the list, the list scrolls by itself: from when the held row comes
 * within this distance of the edge. It creeps at first and speeds up the further the finger
 * goes (the row itself stays in the list; the finger can go on past it).
 */
private val EDGE = 20.dp

/** How far past the edge the finger has to go for the list to scroll at full speed. */
private val FULL_SPEED_PAST_EDGE = 120.dp

/** The fastest the list scrolls by itself, per second. */
private val MAX_EDGE_SPEED = 1400.dp

/** The list scrolls by itself only once the row is moved this much further toward the edge than it has been. */
private val EDGE_SLACK = 6.dp

/** Scrolling by itself starts gently and comes up to speed over this long, so the list never lurches. */
private const val EDGE_EASE_IN_SECONDS = 0.4f

/**
 * How far (of a row's height) the held row's middle must go past a neighbour's edge to take its
 * place. A little, so a finger resting on the line doesn't make the two rows flicker back and forth.
 */
private const val SWAP_MARGIN = 0.1f

/**
 * Drag-to-reorder for the list.
 *
 * Touching a row's handle picks the row up ([pickUp]). From then on the list follows that
 * finger ([followHeldFinger]), and the row is drawn exactly under it: where the finger is in the
 * list, not added-up movements, so it never drifts. The row stays inside the list; pushed past
 * the top or bottom, the list scrolls instead, faster the further you push.
 *
 * While it's held, the rows are shown in [order], a copy that changes as the held row's middle
 * passes its neighbours, so they glide out of its way. Once a frame, in this order: scroll at
 * the edges, then trade places. Letting go, the row lands in its place, and only then does the
 * queue change (once, by the songs' keys, so it's right even if the queue changed meanwhile).
 */
@Stable
private class ReorderState(
    private val listState: LazyListState,
    private val upNext: StateFlow<List<QueueEntry>>,
    private val scope: CoroutineScope,
    private val haptics: HapticFeedback,
    density: Density,
    private val onMove: (from: Int, to: Int) -> Unit,
) {
    /** A row up off the list. The same one carries on if a landing row is picked up again. */
    private class Lifted(val key: Long) {
        /** 0 to 1: how "picked up" it looks. */
        val lift = Animatable(0f)

        /** While it lands: how far it still is from its place. */
        var glide by mutableFloatStateOf(0f)

        /** The order it was dropped into, to give the queue once it has landed. */
        var dropped: List<QueueEntry>? = null

        var landingJob: Job? = null
    }

    /** The order shown while a row is held or landing (and until the queue catches up); null otherwise. */
    var order by mutableStateOf<List<QueueEntry>?>(null)
        private set

    private var held by mutableStateOf<Lifted?>(null)
    private var landing by mutableStateOf<Lifted?>(null)

    /** A row is under a finger. */
    val holding: Boolean get() = held != null

    /** Nothing held, nothing landing. */
    val idle: Boolean get() = held == null && landing == null

    // Where the held row is, in the list's own coordinates (from its top edge): where it's
    // drawn, and where its place in the list is now. It's drawn moved by the difference.
    private var heldTop by mutableFloatStateOf(0f)
    private var slotTop by mutableFloatStateOf(0f)
    private var heldIndex = -1

    private var pointer: PointerId? = null
    /** Where the finger is (NaN until the list has seen it), and where on the row it took hold. */
    private var fingerY = Float.NaN
    private var grab = 0f

    /** The furthest the row has been from each edge since it was picked up. */
    private var furthestFromTop = 0f
    private var furthestFromBottom = 0f
    /** Where the row was picked up: always part of its room, so it never jumps when it's lifted. */
    private var pickedUpTop = 0f
    private var lastFrameNanos = 0L
    private var edgeScrollingFor = 0f
    private var frames: Job? = null

    private val rowPx = with(density) { ROW_HEIGHT.roundToPx() }.toFloat()
    private val edgePx = with(density) { EDGE.toPx() }
    private val fullSpeedPx = with(density) { (EDGE + FULL_SPEED_PAST_EDGE).toPx() }
    private val slackPx = with(density) { EDGE_SLACK.toPx() }
    private val maxSpeedPx = with(density) { MAX_EDGE_SPEED.toPx() }

    fun raisedOf(key: Long): Raised = when (key) {
        held?.key -> Raised.Held
        landing?.key -> Raised.Landing
        else -> Raised.No
    }

    /** How far the row with [key] is drawn from its place in the list (read while drawing). */
    fun translationOf(key: Long): Float {
        held?.let { if (it.key == key) return heldTop - slotTop }
        landing?.let { if (it.key == key) return it.glide }
        return 0f
    }

    /** How picked up the row with [key] looks, 0 to 1 (read while drawing). */
    fun liftOf(key: Long): Float {
        held?.let { if (it.key == key) return it.lift.value }
        landing?.let { if (it.key == key) return it.lift.value }
        return 0f
    }

    /** The list's copy of the queue has caught up with the move: stop showing ours. */
    fun clearOrder() {
        if (idle) order = null
    }

    /**
     * A finger ([pointer]) touched the handle of the row with [key]: picks the row up. False if
     * it can't be (another row is held, or the song has just left the queue).
     */
    fun pickUp(key: Long, pointer: PointerId): Boolean {
        if (held != null) return false
        // A row still landing from the last move: its move is made now, so this one starts from
        // the queue as it really is.
        landing?.let(::commit)
        val queue = upNext.value
        val index = queue.indexOfFirst { it.key == key }
        if (index < 0) return false
        val info = listState.layoutInfo
        val item = info.visibleItemsInfo.firstOrNull { it.key == key } ?: return false

        // Caught while landing: it carries on from exactly where it is. (Another row landing
        // just finishes landing.)
        val caught = landing?.takeIf { it.key == key }
        if (caught != null) {
            landing = null
            caught.landingJob?.cancel()
        }
        val lifted = caught ?: Lifted(key)
        slotTop = (item.offset + info.beforeContentPadding).toFloat()
        heldTop = slotTop + (caught?.glide ?: 0f)
        heldIndex = index
        order = queue
        held = lifted
        this.pointer = pointer
        fingerY = Float.NaN
        furthestFromTop = heldTop
        furthestFromBottom = heldTop + rowPx
        pickedUpTop = heldTop
        lastFrameNanos = 0L
        edgeScrollingFor = 0f
        haptics.performHapticFeedback(HapticFeedbackType.LongPress)
        scope.launch { lifted.lift.animateTo(1f, Motion.pop()) }
        frames?.cancel()
        frames = scope.launch {
            while (held === lifted) withFrameNanos(::onFrame)
        }
        return true
    }

    /**
     * Follows the finger holding a row, in the list's coordinates, until it lets go (or the
     * touch is cancelled). The handle takes the finger first; this sees it after.
     */
    suspend fun PointerInputScope.followHeldFinger() = awaitPointerEventScope {
        try {
            while (true) {
                val event = awaitPointerEvent()
                val id = pointer ?: continue
                val change = event.changes.firstOrNull { it.id == id } ?: continue
                if (change.pressed) {
                    val y = change.position.y
                    if (fingerY.isNaN()) grab = y - heldTop
                    fingerY = y
                    change.consume()
                } else {
                    drop()
                }
            }
        } finally {
            drop()
        }
    }

    /** Let go: the row lands in its place, and then the queue changes. */
    private fun drop() {
        val lifted = held ?: return
        held = null
        pointer = null
        frames?.cancel()
        frames = null
        // A row still landing from before has had its move made (when this one was picked up).
        landing?.let {
            landing = null
            it.landingJob?.cancel()
        }
        lifted.dropped = order
        lifted.glide = heldTop - slotTop
        landing = lifted
        haptics.performHapticFeedback(HapticFeedbackType.GestureEnd)
        // Changing the queue takes the player a moment, so it happens once nothing is moving.
        lifted.landingJob = scope.launch {
            try {
                val lower = launch { lifted.lift.animateTo(0f, Motion.settle()) }
                animate(lifted.glide, 0f, animationSpec = Motion.settle()) { value, _ -> lifted.glide = value }
                lower.join()
            } finally {
                // Also if the list goes away mid-landing; not if the row was picked up again.
                if (landing === lifted) {
                    landing = null
                    commit(lifted)
                    // The dropped order stays on screen until the list's copy of the queue
                    // matches it (see clearOrder), so the old order never flashes back.
                    if (held == null) order = upNext.value
                }
            }
        }
    }

    /** Gives the queue the move [lifted] was dropped into (once). */
    private fun commit(lifted: Lifted) {
        val dropped = lifted.dropped ?: return
        lifted.dropped = null
        val queue = upNext.value
        val from = queue.indexOfFirst { it.key == lifted.key }
        val at = dropped.indexOfFirst { it.key == lifted.key }
        if (from < 0 || at < 0) return
        // It goes right after the song it was dropped below (the nearest one still queued: a
        // song may have started playing meanwhile), or first.
        val queued = queue.mapTo(HashSet(queue.size * 2)) { it.key }
        val after = (at - 1 downTo 0).firstOrNull { dropped[it].key in queued }?.let { dropped[it].key }
        val to = if (after == null) {
            0
        } else {
            val afterIndex = queue.indexOfFirst { it.key == after }
            if (afterIndex < from) afterIndex + 1 else afterIndex
        }
        if (to != from) onMove(from, to)
    }

    /**
     * Once a frame while a row is held: places the row under the finger (inside the list),
     * scrolls if it's pushed at an edge, then lets it trade places with the rows it has passed.
     * All here, in this order, so the list always moves the rows from one settled layout.
     */
    private fun onFrame(frameNanos: Long) {
        val lifted = held ?: return
        val seconds = if (lastFrameNanos == 0L) 0f else ((frameNanos - lastFrameNanos) / 1e9f).coerceIn(0f, 0.05f)
        lastFrameNanos = frameNanos
        takePlaceFromList(lifted.key)
        if (!fingerY.isNaN()) {
            val (top, bottom) = room()
            val wanted = fingerY - grab
            heldTop = wanted.coerceIn(top, maxOf(top, bottom - rowPx))
            val speed = edgeSpeed(wanted, top, bottom, seconds)
            if (speed != 0f && seconds > 0f) {
                val scrolled = listState.dispatchRawDelta(speed * seconds)
                if (scrolled != 0f) {
                    slotTop -= scrolled
                    takePlaceFromList(lifted.key)
                }
            }
        }
        tradePlaces(lifted.key)
    }

    /** Where the held row's place is, from the list (once the list shows the current order). */
    private fun takePlaceFromList(key: Long) {
        val info = listState.layoutInfo
        val item = info.visibleItemsInfo.firstOrNull { it.key == key } ?: return
        if (item.index == heldIndex) slotTop = (item.offset + info.beforeContentPadding).toFloat()
    }

    /**
     * The room the held row has: the list between its top and bottom padding (and wherever it
     * was picked up: a row partly in the padding lifts where it is), or less when the songs
     * don't fill it. In the list's coordinates.
     */
    private fun room(): Pair<Float, Float> {
        val info = listState.layoutInfo
        val before = info.beforeContentPadding
        var top = minOf(before.toFloat(), pickedUpTop)
        var bottom = maxOf((info.viewportSize.height - info.afterContentPadding).toFloat(), pickedUpTop + rowPx)
        val first = info.visibleItemsInfo.firstOrNull()
        if (first != null && first.index == 0) top = maxOf(top, (first.offset + before).toFloat())
        val last = info.visibleItemsInfo.lastOrNull()
        if (last != null && last.index == info.totalItemsCount - 1) {
            bottom = minOf(bottom, (last.offset + last.size + before).toFloat())
        }
        return top to bottom
    }

    /**
     * How fast the list scrolls by itself (pixels a second; positive is down the list), with
     * the row wanting to be at [wantedTop]. Only once the row has been moved toward an edge
     * (a row picked up near the bottom doesn't set it off); slowly at first, faster the further
     * past it the finger goes, and easing in so it never lurches.
     */
    private fun edgeSpeed(wantedTop: Float, top: Float, bottom: Float, seconds: Float): Float {
        val wantedBottom = wantedTop + rowPx
        furthestFromTop = maxOf(furthestFromTop, wantedTop)
        furthestFromBottom = minOf(furthestFromBottom, wantedBottom)
        val upFrom = minOf(top + edgePx, furthestFromTop - slackPx)
        val downFrom = maxOf(bottom - edgePx, furthestFromBottom + slackPx)
        val into = when {
            wantedTop < upFrom -> wantedTop - upFrom
            wantedBottom > downFrom -> wantedBottom - downFrom
            else -> 0f
        }
        if (into == 0f) {
            edgeScrollingFor = 0f
            return 0f
        }
        edgeScrollingFor += seconds
        val depth = (abs(into) / fullSpeedPx).coerceAtMost(1f)
        val easeIn = 0.35f + 0.65f * (edgeScrollingFor / EDGE_EASE_IN_SECONDS).coerceAtMost(1f)
        return sign(into) * maxSpeedPx * depth * depth * easeIn
    }

    /** Once the held row's middle passes a neighbour (by [SWAP_MARGIN]), they trade places. */
    private fun tradePlaces(key: Long) {
        val current = order ?: return
        val info = listState.layoutInfo
        val visible = info.visibleItemsInfo
        if (visible.isEmpty() || info.totalItemsCount != current.size) return
        // The list hasn't laid out the last move yet.
        val first = visible.first()
        if (current.getOrNull(first.index)?.key != first.key) return
        visible.firstOrNull { it.key == key }?.let { if (it.index != heldIndex) return }

        val before = info.beforeContentPadding
        // In the list's item positions (they start after the top padding).
        val middle = heldTop - before + rowPx / 2f
        val placeMiddle = slotTop - before + rowPx / 2f
        val margin = rowPx * SWAP_MARGIN
        var target: LazyListItemInfo? = null
        if (middle > placeMiddle) {
            // Down: the furthest row it has passed.
            for (item in visible) if (item.index > heldIndex && middle > item.offset + margin) target = item
        } else if (middle < placeMiddle) {
            for (i in visible.indices.reversed()) {
                val item = visible[i]
                if (item.index < heldIndex && middle < item.offset + item.size - margin) target = item
            }
        }
        val to = target ?: return
        val down = to.index > heldIndex
        order = current.toMutableList().apply { add(to.index, removeAt(heldIndex)) }
        slotTop = before + if (down) to.offset + to.size - rowPx else to.offset.toFloat()
        heldIndex = to.index
        // The list keeps its first row where it is by default, following it if it moves; the
        // rows here only trade places, so it must stay put whichever rows they are.
        listState.requestScrollToItem(listState.firstVisibleItemIndex, listState.firstVisibleItemScrollOffset)
        haptics.performHapticFeedback(HapticFeedbackType.SegmentFrequentTick)
    }
}

/** Whether two lists hold the same queue items in the same order. */
private fun sameOrder(a: List<QueueEntry>, b: List<QueueEntry>): Boolean =
    a.size == b.size && a.indices.all { a[it].key == b[it].key }
