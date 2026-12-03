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

