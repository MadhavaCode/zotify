package com.madhava.zotify.ui.components

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.PointerEventType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.madhava.zotify.ui.BackHandler
import com.madhava.zotify.ui.theme.Motion
import com.madhava.zotify.ui.theme.ZColors
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.launch

/**
 * A menu card that opens where it was asked for ([at]: a right-click, or under a ⋯ button),
 * drawn in the app itself over everything, for [target] while it isn't null. The desktop's
 * version of the phone's bottom sheet: same contents, same card style as the account menu.
 *
 * - It pops out of the point it was opened from, and fades and shrinks back on close.
 * - It stays inside the window, opening away from the nearer edge (and upward when there's no room below).
 * - A click anywhere outside it, or Esc, closes it ([onDismiss]).
 * - The last [target]'s content stays on screen while it leaves.
 */
@Composable
fun <T : Any> MenuHost(
    target: T?,
    at: (T) -> Offset?,
    onDismiss: () -> Unit,
    width: Dp = 300.dp,
    content: @Composable ColumnScope.(T) -> Unit,
) {
    var last by remember { mutableStateOf<T?>(null) }
    SideEffect { if (target != null) last = target }
    val shown = target ?: last ?: return

    val isOpen = target != null
    val currentOnDismiss by rememberUpdatedState(onDismiss)
    val scale = remember { Animatable(0.86f) }
    val alpha = remember { Animatable(0f) }
    // Where the card grows from, worked out when it's placed (read while drawing).
    val origin = remember { arrayOf(TransformOrigin(0f, 0f)) }
    LaunchedEffect(shown, isOpen) {
        coroutineScope {
            if (isOpen) {
                launch { alpha.animateTo(1f, Motion.fadeIn(140)) }
                launch { scale.animateTo(1f, Motion.pop()) }
            } else {
                launch { alpha.animateTo(0f, Motion.fadeOut(120)) }
                launch { scale.animateTo(0.94f, tween(150, easing = Motion.EmphasizedAccelerate)) }
            }
        }
        if (!isOpen) {
            last = null
            scale.snapTo(0.86f)
        }
    }
    // A new menu (another row right-clicked while one is open) starts its pop afresh.
    LaunchedEffect(target) {
        if (target != null && last != null && last !== target) {
            alpha.snapTo(0f)
            scale.snapTo(0.86f)
        }
    }
    BackHandler(enabled = isOpen) { currentOnDismiss() }

    val anchor = at(shown)
    Box(Modifier.fillMaxSize()) {
        // Anything outside the card: the first press closes the menu and goes no further.
        if (isOpen) {
            Box(
                Modifier
                    .fillMaxSize()
                    .pointerInput(Unit) {
                        awaitPointerEventScope {
                            while (true) {
                                val event = awaitPointerEvent()
                                if (event.type == PointerEventType.Press) {
                                    event.changes.forEach { it.consume() }
                                    currentOnDismiss()
                                }
                            }
                        }
                    },
            )
        }
        Layout(
            content = {
                val shape = RoundedCornerShape(18.dp)
                Column(
                    Modifier
                        .graphicsLayer {
                            this.alpha = alpha.value
                            scaleX = scale.value
                            scaleY = scale.value
                            transformOrigin = origin[0]
                        }
                        .width(width)
                        .shadow(24.dp, shape, ambientColor = Color.Black, spotColor = Color.Black)
                        .clip(shape)
                        .background(ZColors.Surface2)
                        .border(1.dp, ZColors.Hairline, shape)
                        // Presses on the card stay on the card (being hit is enough: the
                        // closing layer behind it never sees them).
                        .pointerInput(Unit) { awaitPointerEventScope { while (true) awaitPointerEvent() } }
                        .padding(vertical = 6.dp),
                ) {
                    content(shown)
                }
            },
            modifier = Modifier.fillMaxSize(),
        ) { measurables, constraints ->
            val margin = MARGIN.roundToPx()
            val maxHeight = (constraints.maxHeight - 2 * margin).coerceAtLeast(0)
            val card = measurables.first().measure(Constraints(maxWidth = constraints.maxWidth, maxHeight = maxHeight))
            layout(constraints.maxWidth, constraints.maxHeight) {
                val point = anchor ?: Offset(constraints.maxWidth / 2f, constraints.maxHeight / 3f)
                val px = point.x.toInt()
                val py = point.y.toInt()
                // Opens away from the nearer side: rightward from a point on the left half of the
                // window, leftward on the right half. Below the point if it fits, else above.
                val leftward = px > constraints.maxWidth / 2 || px + card.width + margin > constraints.maxWidth
                val x = (if (leftward) px - card.width else px)
                    .coerceIn(margin, (constraints.maxWidth - card.width - margin).coerceAtLeast(margin))
                val y = (if (py + card.height + margin <= constraints.maxHeight) py else py - card.height)
                    .coerceIn(margin, (constraints.maxHeight - card.height - margin).coerceAtLeast(margin))
                origin[0] = TransformOrigin(
                    ((px - x).toFloat() / card.width.coerceAtLeast(1)).coerceIn(0f, 1f),
                    ((py - y).toFloat() / card.height.coerceAtLeast(1)).coerceIn(0f, 1f),
                )
                card.place(x, y)
            }
        }
    }
}

/** Space kept between a menu and the window's edges. */
private val MARGIN = 12.dp
