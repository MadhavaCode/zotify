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

