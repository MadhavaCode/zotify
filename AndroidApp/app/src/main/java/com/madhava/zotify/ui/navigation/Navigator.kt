package com.madhava.zotify.ui.navigation

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.lifecycle.ViewModelStore
import androidx.lifecycle.ViewModelStoreOwner
import java.util.concurrent.atomic.AtomicLong

/** The two tabs in the bottom bar. */
enum class Tab { Home, Library }

/** Every screen in the app (once signed in). */
sealed interface Route {
    data object Home : Route
    data object Library : Route
    data class Album(val id: String) : Route
    data class Artist(val id: String) : Route
    data class Playlist(val id: String) : Route
    data class Genre(val name: String, val songCount: Int) : Route
    /** Your liked songs. */
    data object Liked : Route
    /** The albums, playlists and songs downloaded to the phone. */
    data object Downloads : Route
    /**
     * A downloaded album or playlist, opened from Downloads ([key] as in Downloads: "album:<id>",
     * "playlist:<id>", "liked"): its songs from the phone, and the way to remove it.
     */
    data class DownloadedCollection(val key: String) : Route
}

/**
 * One screen on a back stack. It owns its view models, so a screen keeps its data while
 * you visit a deeper one, and lets it go when you leave it for good.
 */
class BackStackEntry(val route: Route) : ViewModelStoreOwner {
    val id: String = "entry-${nextId.incrementAndGet()}"
    override val viewModelStore = ViewModelStore()

    private companion object {
        val nextId = AtomicLong()
    }
}

/**
 * Each tab has its own back stack (like Spotify): opening an album from Library and
 * switching to Home and back leaves you on that album.
 */
class Navigator {
    /** How the last change happened, so the screen change can animate to match. */
    enum class Move { Forward, Back, Tab }

    private val stacks = mapOf(
        Tab.Home to mutableStateListOf(BackStackEntry(Route.Home)),
        Tab.Library to mutableStateListOf(BackStackEntry(Route.Library)),
    )

    var tab by mutableStateOf(Tab.Home)
        private set

    var lastMove by mutableStateOf(Move.Tab)
        private set

    /** Goes up each time a tab's root screen should scroll back to the top. */
    var scrollToTop by mutableIntStateOf(0)
        private set

    val current: BackStackEntry get() = stack().last()

    /** How deep the current tab is (1 = its root screen). */
    val depth: Int get() = stack().size

    fun open(route: Route) {
        lastMove = Move.Forward
        stack().add(BackStackEntry(route))
    }

    /** Back: up one screen, or from Library's root to Home. False if there's nowhere to go. */
    fun back(): Boolean {
        val stack = stack()
        if (stack.size > 1) {
            lastMove = Move.Back
            stack.removeAt(stack.lastIndex)
            return true
        }
        if (tab != Tab.Home) {
            lastMove = Move.Tab
            tab = Tab.Home
            return true
        }
        return false
    }

    /** Tapping the tab you're on goes back to its root, then to the top of it. */
    fun select(newTab: Tab) {
        if (newTab != tab) {
            lastMove = Move.Tab
            tab = newTab
            return
        }
        val stack = stack()
        if (stack.size > 1) {
            lastMove = Move.Back
            // Screens under the top one aren't showing, so nothing else will let them go.
            stack.subList(1, stack.lastIndex).forEach { it.viewModelStore.clear() }
            stack.removeRange(1, stack.size)
        } else {
            scrollToTop++
        }
    }

    /**
     * Closes every screen showing [route] (e.g. a playlist that was just deleted): the one
     * you're looking at goes back, any others are dropped quietly.
     */
    fun close(route: Route) {
        stacks.values.forEach { stack ->
            val gone = stack.drop(1).filter { it.route == route && it !== current }
            gone.forEach { it.viewModelStore.clear() }
            stack.removeAll(gone)
        }
        if (current.route == route) back()
    }

    /** Closes every screen whose route matches [gone] (see [close]). */
    fun closeWhere(gone: (Route) -> Boolean) {
        stacks.values.flatMap { stack -> stack.map { it.route } }.filter(gone).distinct().forEach(::close)
    }

    /** Whether [entry] is still on any back stack (if not, its state can go). */
    fun contains(entry: BackStackEntry): Boolean = stacks.values.any { entry in it }

    /** Lets go of every screen's view models (when signing out). */
    fun clear() {
        stacks.values.forEach { stack -> stack.forEach { it.viewModelStore.clear() } }
    }

    private fun stack() = stacks.getValue(tab)
}
