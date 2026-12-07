package com.madhava.zotify.ui

import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.focus.onFocusChanged

/**
 * Whether you're typing somewhere (search, a playlist name, the login form), so keyboard
 * shortcuts like Space for play/pause leave your typing alone.
 */
object Typing {
    @Volatile private var fields = 0

    val active: Boolean get() = fields > 0

    /** Marks a text field: while it has focus, [active] is true. */
    fun Modifier.typingField(): Modifier = composed {
        val focused = remember { booleanArrayOf(false) }
        DisposableEffect(Unit) {
            onDispose {
                if (focused[0]) fields--
                focused[0] = false
            }
        }
        onFocusChanged {
            if (it.isFocused != focused[0]) {
                focused[0] = it.isFocused
                fields += if (it.isFocused) 1 else -1
            }
        }
    }
}
