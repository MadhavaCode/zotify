package com.madhava.zotify.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.staticCompositionLocalOf

/**
 * "Back" on the desktop (Esc, the mouse's back button, Alt+←), handed to whatever is on top:
 * an open menu or dialog first, then the page. Like Android's back dispatcher.
 */
class BackDispatcher {
    private class Entry(val onBack: () -> Unit) {
        var enabled = true
    }

    private val entries = mutableListOf<Entry>()

    /** Goes back once. False if nothing wanted it. */
    fun back(): Boolean {
        val top = entries.lastOrNull { it.enabled } ?: return false
        top.onBack()
        return true
    }

    @Composable
    fun Register(enabled: Boolean, onBack: () -> Unit) {
        val current by rememberUpdatedState(onBack)
        val entry = remember { Entry { current() } }
        SideEffect { entry.enabled = enabled }
        DisposableEffect(entry) {
            entries += entry
            onDispose { entries -= entry }
        }
    }
}

val LocalBackDispatcher = staticCompositionLocalOf<BackDispatcher?> { null }

/** Handles back while [enabled]: the newest one on screen goes first. */
@Composable
fun BackHandler(enabled: Boolean = true, onBack: () -> Unit) {
    LocalBackDispatcher.current?.Register(enabled, onBack)
}
