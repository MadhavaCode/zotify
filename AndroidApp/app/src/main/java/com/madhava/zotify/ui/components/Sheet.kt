package com.madhava.zotify.ui.components

import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.Animatable
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.draggable
import androidx.compose.foundation.gestures.rememberDraggableState
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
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
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.nestedscroll.NestedScrollConnection
import androidx.compose.ui.input.nestedscroll.NestedScrollSource
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.unit.Velocity
import androidx.compose.ui.unit.dp
import com.madhava.zotify.ui.theme.Motion
import com.madhava.zotify.ui.theme.ZColors
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.launch

/**
 * A sheet that rises from the bottom over a dimmed screen, showing [content] for [target] while
 * it isn't null. Drawn in the app itself (not in a window of its own), so it moves like the rest
 * of it and the toast still floats above it.
 *
 * - It rises with [Motion.settle], the dimming coming up with it.
 * - A tap outside, back, or a pull down closes it ([onDismiss]; the sheet follows [target]).
 * - It follows the finger: drag it, or keep pulling once a list inside is at its top. Let go
 *   and it carries on at the finger's speed, closing or settling back.
 * - The last [target]'s content stays on screen while it slides away.
 */
@Composable
fun <T : Any> SheetHost(target: T?, onDismiss: () -> Unit, content: @Composable ColumnScope.(T) -> Unit) {
    var last by remember { mutableStateOf<T?>(null) }
    SideEffect { if (target != null) last = target }
    val shown = target ?: last ?: return

    val state = remember { SheetMotion() }
    val isOpen = target != null
    val currentOnDismiss by rememberUpdatedState(onDismiss)
    val keyboard = LocalSoftwareKeyboardController.current
    LaunchedEffect(isOpen) {
        if (isOpen) {
            keyboard?.hide()
            state.settleOpen()
        } else {
            state.close()
            last = null
        }
    }
    BackHandler(enabled = isOpen) { currentOnDismiss() }

    val scope = rememberCoroutineScope()
    val flingPx = with(LocalDensity.current) { DISMISS_FLING.toPx() }
    val drag = remember(state, scope) { SheetDrag(state, scope, flingPx) { currentOnDismiss() } }
    SideEffect { drag.enabled = isOpen }

    Box(Modifier.fillMaxSize()) {
        // The dimming: drawn from the sheet's progress, so it tracks the finger too.
        Box(
            Modifier
                .fillMaxSize()
                .drawBehind { drawRect(Color.Black, alpha = SCRIM_ALPHA * state.progress.value.coerceIn(0f, 1f)) }
                .pointerInput(isOpen) { if (isOpen) detectTapGestures { currentOnDismiss() } },
        )
        Column(
            Modifier
                .align(Alignment.BottomCenter)
                .windowInsetsPadding(WindowInsets.statusBars)
                .padding(top = TOP_ROOM)
                .fillMaxWidth()
                .layout { measurable, constraints ->
                    val placeable = measurable.measure(constraints)
                    state.heightPx = placeable.height
                    layout(placeable.width, placeable.height) {
                        // Moved in the draw phase only: following a finger redoes nothing else.
                        placeable.placeWithLayer(0, 0) {
                            translationY = (1f - state.progress.value) * placeable.height
                        }
                    }
                }
                .nestedScroll(drag)
                .draggable(
                    state = rememberDraggableState { drag.dragBy(it) },
                    orientation = Orientation.Vertical,
                    enabled = isOpen,
                    onDragStopped = { velocity -> drag.release(velocity) },
                )
                .clip(SheetShape)
                .background(ZColors.Surface2)
                .navigationBarsPadding(),
        ) {
            Handle()
            content(shown)
        }
    }
}

/** The small bar at the top that says "this can be pulled". */
@Composable
private fun Handle() {
    Box(Modifier.fillMaxWidth().padding(top = 14.dp, bottom = 18.dp), contentAlignment = Alignment.Center) {
        Box(
            Modifier
                .size(width = 36.dp, height = 4.dp)
                .clip(RoundedCornerShape(2.dp))
                .background(ZColors.TextTertiary.copy(alpha = 0.5f)),
        )
    }
}

/** Where the sheet is: [progress] 0 = gone below the screen, 1 = fully up. */
private class SheetMotion {
    val progress = Animatable(0f)
    var heightPx by mutableIntStateOf(0)

    /** How fast a drag let go of it (progress per second, + = up), for the next move. */
    var handOff by mutableFloatStateOf(0f)

    suspend fun settleOpen() {
        val velocity = handOff.also { handOff = 0f }
        progress.animateTo(1f, Motion.settle(), initialVelocity = velocity)
    }

    suspend fun close() {
        val velocity = handOff.also { handOff = 0f }
        progress.animateTo(0f, Motion.page(), initialVelocity = velocity)
    }
}

/**
 * Moving the sheet by hand: dragged directly, or with what a list inside leaves over (pulling
 * down once it's at its top; pushing up while the sheet is lowered raises the sheet first).
 */
private class SheetDrag(
    private val state: SheetMotion,
    private val scope: CoroutineScope,
    private val flingPx: Float,
    private val dismiss: () -> Unit,
) : NestedScrollConnection {
    var enabled = true

    fun dragBy(deltaPx: Float) {
        val height = state.heightPx
        if (!enabled || height == 0) return
        // Applied at once (not on the next frame), so the sheet stays under the finger.
        scope.launch(start = CoroutineStart.UNDISPATCHED) {
            state.progress.snapTo((state.progress.value - deltaPx / height).coerceIn(0f, 1f))
        }
    }

    /** Let go at [velocityPx] (pixels per second, + = down): close, or settle back up. */
    fun release(velocityPx: Float) {
        val height = state.heightPx
        if (!enabled || height == 0) return
        state.handOff = -velocityPx / height
        val closing = velocityPx > flingPx || (velocityPx > -flingPx && state.progress.value < CLOSE_BELOW)
        if (closing) dismiss() else scope.launch { state.settleOpen() }
    }

    override fun onPreScroll(available: Offset, source: NestedScrollSource): Offset {
        if (!enabled || source != NestedScrollSource.UserInput || available.y >= 0f) return Offset.Zero
        val lowered = (1f - state.progress.value) * state.heightPx
        if (lowered <= 0f) return Offset.Zero
        val used = maxOf(available.y, -lowered)
        dragBy(used)
        return Offset(0f, used)
    }

    override fun onPostScroll(consumed: Offset, available: Offset, source: NestedScrollSource): Offset {
        if (!enabled || source != NestedScrollSource.UserInput || available.y <= 0f) return Offset.Zero
        dragBy(available.y)
        return Offset(0f, available.y)
    }

    override suspend fun onPreFling(available: Velocity): Velocity {
        if (!enabled || state.progress.value >= 1f) return Velocity.Zero
        release(available.y)
        return available
    }
}

private val SheetShape = RoundedCornerShape(topStart = 28.dp, topEnd = 28.dp)

/** How dark the screen behind gets with the sheet fully up. */
private const val SCRIM_ALPHA = 0.6f

/** Room kept above the tallest sheet, under the status bar. */
private val TOP_ROOM = 48.dp

/** Let go while moving down at least this fast and it closes, wherever it is (up this fast: it stays). */
private val DISMISS_FLING = 300.dp

/** Let go lower than this (of its height) without flicking up, and it closes. */
private const val CLOSE_BELOW = 0.6f
