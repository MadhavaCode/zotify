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

/** The accent for a cover: from the cache, or worked out from the (small) image. Null if it can't load. */
private suspend fun loadAccent(context: Context, coverArtId: String): Color? {
    accentCache.get(coverArtId)?.let { return it }
    val request = ImageRequest.Builder(context)
        .data(SubsonicUrls.coverArt(coverArtId, CoverSize.SMALL))
        .size(48)
        .allowHardware(false)
        .build()
    val result = context.imageLoader.execute(request) as? SuccessResult ?: return null
    val accent = withContext(Dispatchers.Default) { accentFrom(result.image.toBitmap()) }
    accentCache.put(coverArtId, accent)
    return accent
}

/**
 * Picks the most vivid common hue in the image and turns it into a color that reads well
 * on near-black: same hue, controlled saturation and lightness. Mostly grey covers get a
 * soft tint of their overall hue instead of a flat grey.
 */
internal fun accentFrom(bitmap: Bitmap): Color {
    val bins = 36
    val weight = FloatArray(bins)
    val sumH = FloatArray(bins)
    val sumS = FloatArray(bins)
    val hsv = FloatArray(3)
    var pixels = 0
    // Running totals for the soft fallback tint (hue averaged as an angle).
    var tintX = 0.0
    var tintY = 0.0
    var tintS = 0.0
    var tintW = 0.0

    val width = bitmap.width
    val height = bitmap.height
    val row = IntArray(width)
    for (y in 0 until height) {
        bitmap.getPixels(row, 0, width, 0, y, width, 1)
        for (argb in row) {
            if ((argb ushr 24) < 128) continue
            pixels++
            android.graphics.Color.colorToHSV(argb, hsv)
            val h = hsv[0]
            val s = hsv[1]
            val v = hsv[2]
            if (v >= 0.25f && s >= 0.04f) {
                val w = (s * v).toDouble()
                val angle = Math.toRadians(h.toDouble())
                tintX += cos(angle) * w
                tintY += sin(angle) * w
                tintS += s * w
                tintW += w
            }
            if (s < 0.22f || v < 0.18f) continue
            val bin = ((h / 360f) * bins).toInt().coerceIn(0, bins - 1)
            val w = s * v
            weight[bin] += w
            sumH[bin] += h * w
            sumS[bin] += s * w
        }
    }
    if (pixels == 0) return ZColors.NeutralAccent

    // Let neighbouring hue bins support each other so a gradient counts as one color.
    val smoothed = FloatArray(bins) { i ->
        weight[i] + 0.5f * (weight[(i + bins - 1) % bins] + weight[(i + 1) % bins])
    }
    val best = smoothed.indices.maxBy { smoothed[it] }
    val colorful = weight.sum() >= pixels * 0.04f && weight[best] > 0f

    if (!colorful) {
        if (tintW == 0.0) return ZColors.NeutralAccent
        val hue = ((Math.toDegrees(atan2(tintY, tintX)) + 360.0) % 360.0).toFloat()
        val saturation = (tintS / tintW).toFloat().coerceIn(0.12f, 0.30f)
        return Color(ColorUtils.HSLToColor(floatArrayOf(hue, saturation, 0.74f)))
    }

    val hue = sumH[best] / weight[best]
    val saturation = (sumS[best] / weight[best]).coerceIn(0.45f, 0.85f)
    return Color(ColorUtils.HSLToColor(floatArrayOf(hue, saturation, 0.70f)))
}

/** 0 for grey, up to 1 for a fully saturated color. Used to soften the glow for muted accents. */
fun Color.vividness(): Float {
    val hsl = FloatArray(3)
    ColorUtils.colorToHSL(
        android.graphics.Color.argb(255, (red * 255).toInt(), (green * 255).toInt(), (blue * 255).toInt()),
        hsl,
    )
    return (hsl[1] / 0.6f).coerceIn(0f, 1f)
}
