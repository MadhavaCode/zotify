package com.madhava.zotify.ui.components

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
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.horizontalDrag
import androidx.compose.foundation.gestures.scrollBy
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
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChange
import androidx.compose.ui.input.pointer.util.VelocityTracker
import androidx.compose.ui.input.pointer.util.addPointerInputChange
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.zIndex
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.madhava.zotify.R
import com.madhava.zotify.playback.QueueEntry
import com.madhava.zotify.playback.RemovedEntry
import com.madhava.zotify.ui.theme.LocalAccent
import com.madhava.zotify.ui.theme.ZColors
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch
import kotlin.math.abs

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
    val reorder = remember(listState) {
        ReorderState(listState, scope, haptics, edgePx = with(density) { 56.dp.toPx() }, speedPxPerSecond = with(density) { 900.dp.toPx() })
    }
    // The queue as it is right now (moves change it straight away, before the next redraw).
    // Made once: a new one each time would make every row rebuild when a drag starts.
    val currentEntries = remember(upNext) { { upNext.value } }
    // While dragging (and until the queue has caught up with the drop), show the dragged order.
    val dragged = reorder.order
    val caughtUp = dragged != null && reorder.draggingKey == null && sameOrder(dragged, entries)
    val shown = if (dragged == null || caughtUp) entries else dragged
    if (caughtUp) SideEffect { reorder.clearOrder() }
    LaunchedEffect(dragged, reorder.draggingKey) {
        // The queue didn't take the move (it changed meanwhile): show it as it is.
        if (dragged != null && reorder.draggingKey == null) {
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
        Box(Modifier.fillMaxWidth().weight(1f)) {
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
                    val dragging by remember(entry.key) { derivedStateOf { reorder.draggingKey == entry.key } }
                    QueueRow(
                        entry = entry,
                        isLifted = { reorder.draggingKey == entry.key },
                        reorder = reorder,
                        canSwipe = { reorder.draggingKey == null },
                        onClick = {
                            haptics.performHapticFeedback(HapticFeedbackType.ContextClick)
                            onPlay(entry.key)
                        },
                        onRemove = {
                            onRemove(entry.key)?.let { removed = it }
                        },
                        handleModifier = Modifier.pointerInput(entry.key) {
                            detectDragGestures(
                                onDragStart = { reorder.start(entry.key, currentEntries) },
                                onDragEnd = { reorder.end(currentEntries, onMove) },
                                onDragCancel = { reorder.end(currentEntries, onMove) },
                            ) { change, amount ->
                                change.consume()
                                reorder.drag(amount.y)
                            }
                        },
                        modifier = if (dragging) {
                            Modifier.zIndex(1f)
                        } else {
                            Modifier.animateItem(
                                fadeInSpec = tween(220),
                                placementSpec = spring(
                                    dampingRatio = Spring.DampingRatioNoBouncy,
                                    stiffness = Spring.StiffnessMediumLow,
                                    visibilityThreshold = IntOffset.VisibilityThreshold,
                                ),
                                fadeOutSpec = tween(160),
                            )
                        },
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
 * One song in Up next: cover, title, artist and a drag handle. Swipe it left to remove it:
 * it slides over a red strip with a bin, and past the point of no return you feel a tick.
 */
@Composable
private fun QueueRow(
    entry: QueueEntry,
    isLifted: () -> Boolean,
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
                    if (isLifted()) {
                        translationY = reorder.offset
                        val lift = reorder.lift.value
                        scaleX = 1f + 0.025f * lift
                        scaleY = 1f + 0.025f * lift
                        shadowElevation = 14.dp.toPx() * lift
                        this.shape = shape
                    }
                }
                .clip(shape)
                .drawBehind {
                    // Solid while it's being swiped, so what's behind doesn't show through it;
                    // while held it fades in and out with the lift, along with the shadow.
                    val held = if (isLifted()) reorder.lift.value.coerceIn(0f, 1f) else 0f
                    val solid = if (swipe.value != 0f) 1f else held
                    if (solid > 0f) drawRect(ZColors.Surface3, alpha = solid)
                }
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
            Box(
                modifier = Modifier
                    .size(48.dp)
                    .then(handleModifier)
                    // A tap on the handle does nothing (it's for dragging), rather than playing the song.
                    .pointerInput(Unit) { detectTapGestures { } },
                contentAlignment = Alignment.Center,
            ) {
                // Dim at rest, bright while held (decided while drawing, not rebuilt).
                Icon(
                    painter = painterResource(R.drawable.ic_drag_handle),
                    contentDescription = "Drag to move",
                    tint = ZColors.TextPrimary,
                    modifier = Modifier
                        .size(22.dp)
                        .graphicsLayer { alpha = 0.38f + 0.62f * reorder.lift.value.coerceIn(0f, 1f) * (if (isLifted()) 1f else 0f) },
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

/**
 * Drag-to-reorder for the list. While you drag, the rows are shown in [order] (a copy that
 * changes as the row passes its neighbours, so they glide out of the way); the queue itself
 * changes once, when you let go. Near the top or bottom the list scrolls on its own.
 */
@Stable
private class ReorderState(
    private val listState: LazyListState,
    private val scope: CoroutineScope,
    private val haptics: HapticFeedback,
    private val edgePx: Float,
    private val speedPxPerSecond: Float,
) {
    /** The row being dragged (or settling back into place after you let go). */
    var draggingKey by mutableStateOf<Long?>(null)
        private set

    /** How far the dragged row is from its place in the list. */
    var offset by mutableFloatStateOf(0f)
        private set

    /** 0 to 1: how "picked up" the dragged row looks. */
    val lift = Animatable(0f)

    /** The order shown while dragging; null otherwise. */
    var order by mutableStateOf<List<QueueEntry>?>(null)
        private set

    private var startPosition = -1
    private var settleJob: Job? = null
    /** The move to make once the dropped row has settled (or right away, if a new drag starts). */
    private var pendingMove: (() -> Unit)? = null
    private var scrollJob: Job? = null
    private var scrollSpeed = 0f

    fun start(key: Long, entries: () -> List<QueueEntry>) {
        // Still settling from the last drag: make that move now, then start afresh.
        settleJob?.cancel()
        settleJob = null
        commitPending()
        val queue = entries()
        val position = queue.indexOfFirst { it.key == key }
        if (position < 0) return
        startPosition = position
        order = queue
        offset = 0f
        draggingKey = key
        haptics.performHapticFeedback(HapticFeedbackType.LongPress)
        scope.launch { lift.animateTo(1f, spring(dampingRatio = 0.7f, stiffness = Spring.StiffnessMedium)) }
    }

    fun drag(dy: Float) {
        if (draggingKey == null) return
        offset += dy
        swapIfPassed()
        updateAutoScroll()
    }

    /**
     * Let go: the row springs into its slot, and only then does the queue change. Changing
     * the queue takes the player a moment, so it happens once nothing is moving.
     */
    fun end(entries: () -> List<QueueEntry>, onMove: (Int, Int) -> Unit) {
        val key = draggingKey ?: return
        scrollJob?.cancel()
        scrollSpeed = 0f
        val from = startPosition
        val to = order?.indexOfFirst { it.key == key } ?: -1
        val size = order?.size
        pendingMove = {
            val queue = entries()
            // Only if the queue hasn't changed under us meanwhile (e.g. the song ended).
            if (queue.getOrNull(from)?.key == key && queue.size == size && to >= 0 && to != from) onMove(from, to)
        }
        haptics.performHapticFeedback(HapticFeedbackType.GestureEnd)
        val job = scope.launch {
            try {
                launch { lift.animateTo(0f, spring(dampingRatio = 1f, stiffness = Spring.StiffnessMediumLow)) }
                animate(offset, 0f, animationSpec = spring(dampingRatio = 0.85f, stiffness = Spring.StiffnessMediumLow)) { value, _ ->
                    offset = value
                }
            } finally {
                // Also when the card closes mid-settle. Not if a new drag already took over.
                if (settleJob === coroutineContext[Job]) {
                    commitPending()
                    // The dragged order stays on screen until the list's copy of the queue
                    // matches it (see clearOrder), so there's no flash of the old order.
                    draggingKey = null
                    settleJob = null
                }
            }
        }
        settleJob = job
    }

    /** The queue on screen has caught up: stop showing the dragged copy. */
    fun clearOrder() {
        if (draggingKey == null) order = null
    }

    private fun commitPending() {
        val move = pendingMove ?: return
        pendingMove = null
        move()
    }

    /** Once the dragged row's middle passes a neighbour, they trade places. */
    private fun swapIfPassed() {
        val key = draggingKey ?: return
        val current = order ?: return
        val visible = listState.layoutInfo.visibleItemsInfo
        val dragged = visible.firstOrNull { it.key == key } ?: return
        val from = current.indexOfFirst { it.key == key }
        // The list hasn't laid out the last swap yet.
        if (from != dragged.index) return
        val middle = dragged.offset + offset + dragged.size / 2f
        val target = visible.firstOrNull {
            it.key != key && middle > it.offset && middle < it.offset + it.size
        } ?: return
        val to = current.indexOfFirst { it.key == target.key }
        if (to < 0) return
        // Moving the top visible row would otherwise make the list jump to follow it.
        val first = listState.firstVisibleItemIndex
        if (from == first || to == first) {
            listState.requestScrollToItem(first, listState.firstVisibleItemScrollOffset)
        }
        order = current.toMutableList().apply { add(to, removeAt(from)) }
        offset += dragged.offset - target.offset
        haptics.performHapticFeedback(HapticFeedbackType.SegmentFrequentTick)
    }

    /** Near an edge, the list scrolls by itself: faster the closer the row is to the edge. */
    private fun updateAutoScroll() {
        val key = draggingKey ?: return
        val info = listState.layoutInfo
        val dragged = info.visibleItemsInfo.firstOrNull { it.key == key } ?: return
        val top = dragged.offset + offset
        val bottom = top + dragged.size
        scrollSpeed = when {
            top < info.viewportStartOffset + edgePx ->
                -((info.viewportStartOffset + edgePx - top) / edgePx).coerceIn(0f, 1f) * speedPxPerSecond
            bottom > info.viewportEndOffset - edgePx ->
                ((bottom - (info.viewportEndOffset - edgePx)) / edgePx).coerceIn(0f, 1f) * speedPxPerSecond
            else -> 0f
        }
        if (scrollSpeed == 0f || scrollJob?.isActive == true) return
        scrollJob = scope.launch {
            var last = withFrameNanos { it }
            while (isActive && draggingKey != null && scrollSpeed != 0f) {
                val now = withFrameNanos { it }
                val step = scrollSpeed * ((now - last) / 1_000_000_000f)
                last = now
                val moved = listState.scrollBy(step)
                if (moved == 0f) break
                offset += moved
                swapIfPassed()
                updateAutoScroll()
            }
        }
    }
}

/** Whether two lists hold the same queue items in the same order. */
private fun sameOrder(a: List<QueueEntry>, b: List<QueueEntry>): Boolean =
    a.size == b.size && a.indices.all { a[it].key == b[it].key }
