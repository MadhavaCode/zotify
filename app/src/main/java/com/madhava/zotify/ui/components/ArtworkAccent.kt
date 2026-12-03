package com.madhava.zotify.ui.components

import android.content.Context
import android.graphics.Bitmap
import android.util.LruCache
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.tween
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.State
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.core.graphics.ColorUtils
import coil3.imageLoader
import coil3.request.ImageRequest
import coil3.request.SuccessResult
import coil3.request.allowHardware
import coil3.toBitmap
import com.madhava.zotify.data.CoverSize
import com.madhava.zotify.data.SubsonicUrls
import com.madhava.zotify.ui.theme.ZColors
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlin.math.atan2
import kotlin.math.cos
import kotlin.math.sin

/**
 * How long a song change takes on screen: the accent color, cover and title all move
 * together over this time.
 */
const val SONG_CHANGE_MS = 420

/** Accent colors already worked out, by cover art id, so a song change recolors at once. */
private val accentCache = LruCache<String, Color>(300)

/**
 * The accent color for [coverArtId], animated smoothly between songs. Falls back to the
 * default accent when nothing is playing. [upcoming] covers (the next and previous songs)
 * are worked out ahead of time, so the color is ready the moment the song changes.
 */
@Composable
fun rememberArtworkAccent(coverArtId: String?, upcoming: List<String?> = emptyList()): State<Color> {
    val context = LocalContext.current
    var target by remember { mutableStateOf(coverArtId?.let(accentCache::get) ?: ZColors.DefaultAccent) }
    LaunchedEffect(coverArtId) {
        if (coverArtId == null) return@LaunchedEffect
        loadAccent(context, coverArtId)?.let { target = it }
    }
    LaunchedEffect(upcoming) {
        upcoming.filterNotNull().forEach { loadAccent(context, it) }
    }
    return animateColorAsState(target, tween(SONG_CHANGE_MS, easing = FastOutSlowInEasing), label = "accent")
}

