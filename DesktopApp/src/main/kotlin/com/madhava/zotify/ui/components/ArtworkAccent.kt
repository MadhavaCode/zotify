package com.madhava.zotify.ui.components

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
import androidx.compose.ui.graphics.asComposeImageBitmap
import coil3.PlatformContext
import coil3.SingletonImageLoader
import coil3.compose.LocalPlatformContext
import coil3.request.ImageRequest
import coil3.request.SuccessResult
import coil3.toBitmap
import com.madhava.zotify.data.CoverSize
import com.madhava.zotify.data.SubsonicUrls
import com.madhava.zotify.ui.theme.ZColors
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlin.math.abs
import kotlin.math.atan2
import kotlin.math.cos
import kotlin.math.max
import kotlin.math.min
import kotlin.math.sin

/**
 * How long a song change takes on screen: the accent color, cover and title all move
 * together over this time.
 */
const val SONG_CHANGE_MS = 420

/** Accent colors already worked out, by cover art id, so a song change recolors at once. */
private val accentCache = object : LinkedHashMap<String, Color>(64, 0.75f, true) {
    override fun removeEldestEntry(eldest: MutableMap.MutableEntry<String, Color>?) = size > 300
}

private fun cached(id: String): Color? = synchronized(accentCache) { accentCache[id] }

/**
 * The accent color for [coverArtId], animated smoothly between songs. Falls back to the
 * default accent when nothing is playing. [upcoming] covers (the next and previous songs)
 * are worked out ahead of time, so the color is ready the moment the song changes.
 */
@Composable
fun rememberArtworkAccent(coverArtId: String?, upcoming: List<String?> = emptyList()): State<Color> {
    val context = LocalPlatformContext.current
    var target by remember { mutableStateOf(coverArtId?.let(::cached) ?: ZColors.DefaultAccent) }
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
private suspend fun loadAccent(context: PlatformContext, coverArtId: String): Color? {
    cached(coverArtId)?.let { return it }
    val request = ImageRequest.Builder(context)
        .data(SubsonicUrls.coverArt(coverArtId, CoverSize.SMALL))
        .size(48)
        .build()
    val result = SingletonImageLoader.get(context).execute(request) as? SuccessResult ?: return null
    val accent = withContext(Dispatchers.Default) {
        val image = result.image.toBitmap().asComposeImageBitmap()
        val pixels = IntArray(image.width * image.height)
        image.readPixels(pixels)
        accentFrom(pixels)
    }
    synchronized(accentCache) { accentCache[coverArtId] = accent }
    return accent
}

/**
 * Picks the most vivid common hue in the image ([pixels], ARGB) and turns it into a color that
 * reads well on near-black: same hue, controlled saturation and lightness. Mostly grey covers
 * get a soft tint of their overall hue instead of a flat grey.
 */
internal fun accentFrom(pixels: IntArray): Color {
    val bins = 36
    val weight = FloatArray(bins)
    val sumH = FloatArray(bins)
    val sumS = FloatArray(bins)
    val hsv = FloatArray(3)
    var counted = 0
    // Running totals for the soft fallback tint (hue averaged as an angle).
    var tintX = 0.0
    var tintY = 0.0
    var tintS = 0.0
    var tintW = 0.0

    for (argb in pixels) {
        if ((argb ushr 24) < 128) continue
        counted++
        colorToHsv(argb, hsv)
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
    if (counted == 0) return ZColors.NeutralAccent

    // Let neighbouring hue bins support each other so a gradient counts as one color.
    val smoothed = FloatArray(bins) { i ->
        weight[i] + 0.5f * (weight[(i + bins - 1) % bins] + weight[(i + 1) % bins])
    }
    val best = smoothed.indices.maxBy { smoothed[it] }
    val colorful = weight.sum() >= counted * 0.04f && weight[best] > 0f

    if (!colorful) {
        if (tintW == 0.0) return ZColors.NeutralAccent
        val hue = ((Math.toDegrees(atan2(tintY, tintX)) + 360.0) % 360.0).toFloat()
        val saturation = (tintS / tintW).toFloat().coerceIn(0.12f, 0.30f)
        return Color.hsl(hue, saturation, 0.74f)
    }

    val hue = sumH[best] / weight[best]
    val saturation = (sumS[best] / weight[best]).coerceIn(0.45f, 0.85f)
    return Color.hsl(hue, saturation, 0.70f)
}

/** Android's Color.colorToHSV: hue 0–360, saturation and value 0–1. */
private fun colorToHsv(argb: Int, out: FloatArray) {
    val r = ((argb shr 16) and 0xFF) / 255f
    val g = ((argb shr 8) and 0xFF) / 255f
    val b = (argb and 0xFF) / 255f
    val maxC = max(r, max(g, b))
    val minC = min(r, min(g, b))
    val delta = maxC - minC
    val hue = when {
        delta == 0f -> 0f
        maxC == r -> 60f * (((g - b) / delta) % 6f)
        maxC == g -> 60f * ((b - r) / delta + 2f)
        else -> 60f * ((r - g) / delta + 4f)
    }
    out[0] = if (hue < 0f) hue + 360f else hue
    out[1] = if (maxC == 0f) 0f else delta / maxC
    out[2] = maxC
}

/** 0 for grey, up to 1 for a fully saturated color. Used to soften the glow for muted accents. */
fun Color.vividness(): Float {
    val maxC = max(red, max(green, blue))
    val minC = min(red, min(green, blue))
    val lightness = (maxC + minC) / 2f
    val delta = maxC - minC
    val saturation = if (delta == 0f) 0f else delta / (1f - abs(2f * lightness - 1f))
    return (saturation / 0.6f).coerceIn(0f, 1f)
}
