package com.madhava.zotify.ui.components

import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.pointer.PointerEventType
import androidx.compose.ui.input.pointer.isSecondaryPressed
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.layout.onPlaced

/**
 * Where something sits in the window, so a menu can open beside it. Tracked without
 * recomposing anything: only read when it's clicked.
 */
class Anchor {
    private var coordinates: LayoutCoordinates? = null

    val modifier: Modifier = Modifier.onPlaced { coordinates = it }

    /** Its bottom-right corner in the window, or null if it isn't on screen. */
    fun bottomEnd(): Offset? = coordinates?.takeIf { it.isAttached }?.let {
        it.localToRoot(Offset(it.size.width.toFloat(), it.size.height.toFloat()))
    }

    /** A point inside it ([local]), in the window. */
    fun inWindow(local: Offset): Offset? = coordinates?.takeIf { it.isAttached }?.localToRoot(local)
}

@Composable
fun rememberAnchor(): Anchor = remember { Anchor() }

/** A right-click: [onClick] gets where it happened, in the window. */
fun Modifier.onSecondaryClick(onClick: (Offset) -> Unit): Modifier = composed {
    val anchor = rememberAnchor()
    val current by rememberUpdatedState(onClick)
    this
        .then(anchor.modifier)
        .pointerInput(Unit) {
            awaitPointerEventScope {
                while (true) {
                    val event = awaitPointerEvent()
                    if (event.type == PointerEventType.Press && event.buttons.isSecondaryPressed) {
                        val change = event.changes.firstOrNull() ?: continue
                        change.consume()
                        current(anchor.inWindow(change.position) ?: change.position)
                    }
                }
            }
        }
}
