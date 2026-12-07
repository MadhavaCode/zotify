package com.madhava.zotify.ui.components

import androidx.compose.ui.unit.IntSize
import androidx.compose.animation.core.VisibilityThreshold
import com.madhava.zotify.ui.theme.Motion
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.animation.expandHorizontally
import androidx.compose.animation.expandVertically
import androidx.compose.animation.shrinkVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
import androidx.compose.animation.shrinkHorizontally
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Icon
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.State
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.snapshots.Snapshot
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.madhava.zotify.R
import com.madhava.zotify.data.Song
import com.madhava.zotify.downloads.DownloadMark
import com.madhava.zotify.downloads.DownloadStatus
import com.madhava.zotify.downloads.DownloadWait
import com.madhava.zotify.downloads.Downloads
import com.madhava.zotify.downloads.LocalDownloads
import com.madhava.zotify.ui.theme.LocalAccent
import com.madhava.zotify.ui.theme.ZColors

/**
 * The small mark before a song's artist: a ring while it waits, the ring filling as it
 * downloads, then a solid dot with an arrow once it's on the phone. Red if it failed.
 * Takes no room at all for songs that aren't downloaded.
 */
@Composable
fun DownloadBadge(songId: String) {
    val downloads = LocalDownloads.current ?: return
    val mark = remember(songId, downloads) { downloads.mark(songId) }
    val status = mark.status
    AnimatedVisibility(
        visible = status != DownloadStatus.None,
        enter = expandHorizontally(Motion.settle(IntSize.VisibilityThreshold), expandFrom = Alignment.Start) +
            fadeIn(Motion.fadeIn(200)) + scaleIn(Motion.pop(), initialScale = 0.4f),
        exit = shrinkHorizontally(Motion.settle(IntSize.VisibilityThreshold), shrinkTowards = Alignment.Start) +
            fadeOut(Motion.fadeOut(140)) + scaleOut(Motion.fadeOut(180), targetScale = 0.4f),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            DownloadDot(status, mark::progress, Modifier.size(13.dp))
            Spacer(Modifier.width(6.dp))
        }
    }
}

/**
 * The same mark for a downloaded album or playlist in Downloads: a ring filling while its
 * songs download, solid once they're all on the phone, red if some couldn't download.
 */
@Composable
fun CollectionDownloadBadge(download: CollectionDownload) {
    val status = when (download.state) {
        CollectionDownloadState.Done -> DownloadStatus.Done
        CollectionDownloadState.Downloading -> DownloadStatus.Downloading
        CollectionDownloadState.Partial -> if (download.anyFailed) DownloadStatus.Failed else DownloadStatus.Queued
        CollectionDownloadState.None -> DownloadStatus.Queued
    }
    Row(verticalAlignment = Alignment.CenterVertically) {
        DownloadDot(status, download::progress, Modifier.size(13.dp))
        Spacer(Modifier.width(6.dp))
    }
}

/** [progress] is read only while drawing. */
@Composable
private fun DownloadDot(status: DownloadStatus, progress: () -> Float, modifier: Modifier) {
    val accent = LocalAccent.current
    // Done fills the ring in from the middle, with a little spring.
    val fill = animateFloatAsState(
        targetValue = if (status == DownloadStatus.Done) 1f else 0f,
        animationSpec = spring(dampingRatio = 0.6f, stiffness = Spring.StiffnessMediumLow),
        label = "downloadFill",
    )
    val shownProgress = rememberSmoothProgress(active = status == DownloadStatus.Downloading, progress)
    val ringColor = when (status) {
        DownloadStatus.Failed -> ZColors.Error
        else -> ZColors.TextTertiary
    }
    Canvas(modifier) {
        val stroke = 1.4.dp.toPx()
        val radius = size.minDimension / 2f
        val f = fill.value.coerceIn(0f, 1.2f)
        if (f < 1f) {
            drawCircle(ringColor.copy(alpha = ringColor.alpha * (1f - f.coerceAtMost(1f))), radius - stroke / 2f, style = Stroke(stroke))
        }
        if (status == DownloadStatus.Downloading || (status == DownloadStatus.Done && f < 1f)) {
            drawProgressArc(accent, if (status == DownloadStatus.Done) 1f else shownProgress.value, stroke, inset = stroke / 2f)
        }
        if (status == DownloadStatus.Failed) {
            // "!"
            val c = center
            drawLine(ZColors.Error, Offset(c.x, c.y - radius * 0.42f), Offset(c.x, c.y + radius * 0.1f), stroke, StrokeCap.Round)
            drawCircle(ZColors.Error, stroke * 0.6f, Offset(c.x, c.y + radius * 0.42f))
        }
        if (f > 0f) {
            drawCircle(accent, radius * f.coerceAtMost(1f))
            drawDownArrow(Color.Black.copy(alpha = ((f - 0.4f) / 0.6f).coerceIn(0f, 1f)), radius * 0.95f, stroke * 1.05f)
        }
    }
}

/** What a whole album's or playlist's download looks like. */
enum class CollectionDownloadState {
    /** Not in Downloads (its songs may still be, on their own or in another download). */
    None,

    /** In Downloads, but some songs aren't on the phone (e.g. songs were added to the playlist since). */
    Partial,
    Downloading,
    Done,
}

/**
 * The download state of an album or playlist ([songs] as they are now), kept up to date as
 * their downloads change. [inDownloads]: whether it's in Downloads as an album or playlist
 * (read as state). Songs downloaded on their own don't make it downloaded.
 */
@Stable
class CollectionDownload(downloads: Downloads, songs: List<Song>, private val inDownloads: () -> Boolean) {
    val songIds: List<String> = songs.map { it.id }.distinct()
    private val marks = songIds.map(downloads::mark)

    val state: CollectionDownloadState by derivedStateOf {
        var done = 0
        var active = 0
        for (mark in marks) {
            when (mark.status) {
                DownloadStatus.Done -> done++
                DownloadStatus.Queued, DownloadStatus.Downloading -> active++
                else -> Unit
            }
        }
        when {
            marks.isEmpty() || !inDownloads() -> CollectionDownloadState.None
            active > 0 -> CollectionDownloadState.Downloading
            done == marks.size -> CollectionDownloadState.Done
            else -> CollectionDownloadState.Partial
        }
    }

    /** Some of its songs couldn't download. */
    val anyFailed: Boolean by derivedStateOf { marks.any { it.status == DownloadStatus.Failed } }

    /** How much of it is on the phone, 0 to 1 (songs part-way count part-way). Read it while drawing. */
    fun progress(): Float {
        if (marks.isEmpty()) return 0f
        var sum = 0f
        for (mark in marks) {
            sum += when (mark.status) {
                DownloadStatus.Done -> 1f
                DownloadStatus.Downloading -> mark.progress
                else -> 0f
            }
        }
        return sum / marks.size
    }
}

/**
 * The download state of [songs], the album or playlist called [key] in Downloads ("album:<id>",
 * "playlist:<id>", "liked"); null for one that's opened from Downloads (it's in there, always).
 */
@Composable
fun rememberCollectionDownload(songs: List<Song>, key: String?): CollectionDownload? {
    val downloads = LocalDownloads.current ?: return null
    val inDownloads = if (key == null) {
        rememberUpdatedState(true)
    } else {
        val library by downloads.library.collectAsStateWithLifecycle()
        rememberUpdatedState(library.group(key) != null)
    }
    return remember(downloads, songs) { CollectionDownload(downloads, songs) { inDownloads.value } }
}

/**
 * The round download button beside Play and Shuffle on an album or playlist: an arrow to
 * download it all; a ring filling while it downloads; solid in the accent once it's all on the
 * phone. A ring part-way round means some songs are still missing (tap to get them).
 */
@Composable
fun DownloadButton(download: CollectionDownload, onClick: () -> Unit, size: Dp = 54.dp, contentDescription: String? = null) {
    val accent = LocalAccent.current
    val state = download.state
    val done = state == CollectionDownloadState.Done
    val fill = animateFloatAsState(
        targetValue = if (done) 1f else 0f,
        animationSpec = spring(dampingRatio = 0.62f, stiffness = Spring.StiffnessMediumLow),
        label = "downloadButtonFill",
    )
    val showRing = state == CollectionDownloadState.Downloading || state == CollectionDownloadState.Partial
    val ringAlpha by animateFloatAsState(if (showRing) 1f else 0f, tween(220), label = "downloadRing")
    val progress = rememberSmoothProgress(active = showRing, download::progress)
    val iconTint = when (state) {
        CollectionDownloadState.Downloading -> accent
        else -> ZColors.TextPrimary
    }
    Box(
        Modifier
            .size(size)
            .pressable(onClick = onClick, pressedScale = 0.86f, haptic = HapticFeedbackType.ContextClick)
            .semantics {
                this.contentDescription = contentDescription ?: when (state) {
                    CollectionDownloadState.None -> "Download"
                    CollectionDownloadState.Partial -> "Download the rest"
                    CollectionDownloadState.Downloading -> "Downloading"
                    CollectionDownloadState.Done -> "Downloaded"
                }
            }
            .clip(CircleShape)
            .background(ZColors.Surface2)
            .border(1.dp, ZColors.Hairline, CircleShape)
            .drawBehind {
                val f = fill.value
                if (f > 0f) drawCircle(accent, radius = this.size.minDimension / 2f * f.coerceAtMost(1.15f))
                if (ringAlpha > 0f) {
                    val stroke = 2.5.dp.toPx()
                    val inset = 3.dp.toPx() + stroke / 2f
                    drawProgressArc(
                        color = ZColors.TextTertiary.copy(alpha = 0.35f * ringAlpha),
                        progress = 1f,
                        stroke = stroke,
                        inset = inset,
                    )
                    drawProgressArc(accent.copy(alpha = ringAlpha), progress.value, stroke, inset)
                }
            },
        contentAlignment = Alignment.Center,
    ) {
        Icon(
            painter = painterResource(R.drawable.ic_download),
            contentDescription = null,
            tint = lerp(iconTint, Color.Black, fill.value.coerceIn(0f, 1f)),
            modifier = Modifier
                .size(24.dp)
                .graphicsLayer {
                    // A small hop as it turns solid.
                    val pop = 1f + 0.12f * kotlin.math.sin(fill.value.coerceIn(0f, 1f) * Math.PI.toFloat())
                    scaleX = pop
                    scaleY = pop
                },
        )
    }
}

/**
 * [target] (read while it changes), eased so it glides between the moments it's updated
 * rather than jumping. Read the result's value while drawing.
 */
@Composable
private fun rememberSmoothProgress(active: Boolean, target: () -> Float): State<Float> {
    val currentTarget = rememberUpdatedState(target)
    // Read without subscribing: this composable mustn't redo itself as progress changes.
    val shown = remember { Animatable(Snapshot.withoutReadObservation { target() }) }
    LaunchedEffect(active) {
        if (!active) {
            shown.snapTo(Snapshot.withoutReadObservation { currentTarget.value() })
            return@LaunchedEffect
        }
        snapshotFlow { currentTarget.value() }.collect { value ->
            // Never runs backwards while downloading (a song restarting would look like a glitch).
            if (value < shown.value - 0.25f) shown.snapTo(value) else shown.animateTo(value, tween(PROGRESS_GLIDE_MS, easing = LinearEasing))
        }
    }
    return shown.asState()
}

/** An arc from the top, clockwise, [progress] of the way round, [inset] in from the edge. */
private fun DrawScope.drawProgressArc(color: Color, progress: Float, stroke: Float, inset: Float) {
    if (progress <= 0f) return
    val diameter = size.minDimension - inset * 2f
    drawArc(
        color = color,
        startAngle = -90f,
        sweepAngle = 360f * progress.coerceIn(0f, 1f),
        useCenter = false,
        topLeft = Offset((size.width - diameter) / 2f, (size.height - diameter) / 2f),
        size = Size(diameter, diameter),
        style = Stroke(stroke, cap = StrokeCap.Round),
    )
}

/** A small down arrow in the middle, [radius] from its middle to its ends. */
private fun DrawScope.drawDownArrow(color: Color, radius: Float, stroke: Float) {
    if (color.alpha <= 0f) return
    val c = center
    val top = c.y - radius * 0.45f
    val tip = c.y + radius * 0.42f
    drawLine(color, Offset(c.x, top), Offset(c.x, tip), stroke, StrokeCap.Round)
    val wing = radius * 0.36f
    drawLine(color, Offset(c.x - wing, tip - wing), Offset(c.x, tip), stroke, StrokeCap.Round)
    drawLine(color, Offset(c.x + wing, tip - wing), Offset(c.x, tip), stroke, StrokeCap.Round)
}

private const val PROGRESS_GLIDE_MS = 300

/**
 * The player's download button, beside the heart: an arrow to download the song; a ring
 * filling while it downloads; a solid dot with an arrow once it's on the phone (tap to remove).
 * Red if it couldn't download. When not [interactive] (the copy that's faded out) it's only a
 * picture.
 */
@Composable
fun SongDownloadButton(songId: String, onClick: () -> Unit, interactive: Boolean, modifier: Modifier = Modifier) {
    val downloads = LocalDownloads.current ?: return
    val accent = LocalAccent.current
    val mark = remember(songId, downloads) { downloads.mark(songId) }
    val status = mark.status
    val fill = animateFloatAsState(
        targetValue = if (status == DownloadStatus.Done) 1f else 0f,
        animationSpec = spring(dampingRatio = 0.6f, stiffness = Spring.StiffnessMediumLow),
        label = "songDownloadFill",
    )
    val active = status == DownloadStatus.Queued || status == DownloadStatus.Downloading
    val ringAlpha by animateFloatAsState(if (active) 1f else 0f, tween(220), label = "songDownloadRing")
    val progress = rememberSmoothProgress(active = status == DownloadStatus.Downloading, mark::progress)
    val arrowColor = when (status) {
        DownloadStatus.Failed -> ZColors.Error
        DownloadStatus.Queued, DownloadStatus.Downloading -> accent
        else -> ZColors.TextSecondary
    }
    val base = modifier.size(48.dp)
    val touch = if (interactive) {
        base
            .pressable(
                onClick = onClick,
                pressedScale = 0.86f,
                haptic = if (status == DownloadStatus.None || status == DownloadStatus.Failed) {
                    HapticFeedbackType.ToggleOn
                } else {
                    HapticFeedbackType.ToggleOff
                },
            )
            .semantics {
                contentDescription = when (status) {
                    DownloadStatus.None -> "Download"
                    DownloadStatus.Failed -> "Try downloading again"
                    DownloadStatus.Queued, DownloadStatus.Downloading -> "Cancel download"
                    DownloadStatus.Done -> "Remove download"
                }
            }
    } else {
        base
    }
    Canvas(touch) {
        // The same size as the heart beside it.
        val radius = 12.5.dp.toPx()
        val stroke = 2.dp.toPx()
        val f = fill.value
        val solid = f.coerceIn(0f, 1f)
        if (ringAlpha > 0f && solid < 1f) {
            val inset = size.minDimension / 2f - radius
            drawProgressArc(ZColors.TextTertiary.copy(alpha = 0.45f * ringAlpha * (1f - solid)), 1f, stroke, inset)
            drawProgressArc(accent.copy(alpha = ringAlpha), if (status == DownloadStatus.Downloading) progress.value else 0f, stroke, inset)
        }
        if (solid < 1f) {
            // The outline circle of the plain button (gone while the ring shows).
            val outline = (1f - ringAlpha) * (1f - solid)
            if (outline > 0f) {
                drawCircle(arrowColor.copy(alpha = arrowColor.alpha * outline), radius - stroke / 2f, style = Stroke(stroke))
            }
            drawDownArrow(lerp(arrowColor, Color.Black, solid).copy(alpha = 1f - solid), radius, stroke)
        }
        if (f > 0f) {
            // Done: fills in from the middle with a little spring, and the arrow turns dark.
            drawCircle(accent, radius * f.coerceAtMost(1.12f))
            drawDownArrow(Color.Black.copy(alpha = ((f - 0.4f) / 0.6f).coerceIn(0f, 1f)), radius, stroke)
        }
    }
}

/**
 * On the Downloads page, under the header: what downloads are doing right now (with a thin
 * progress line), why they're waiting, or what went wrong. Not shown while all is done.
 */
@Composable
fun DownloadStatusRow() {
    val downloads = LocalDownloads.current ?: return
    val summary by downloads.summary.collectAsStateWithLifecycle()
    val accent = LocalAccent.current
    val line: Pair<String, String?>? = when {
        summary.active > 0 -> when (summary.waiting) {
            DownloadWait.Tailscale -> "Waiting for Tailscale" to "${songCount(summary.active)} will download once it's on."
            DownloadWait.Connection -> "Waiting for a connection" to "${songCount(summary.active)} will download once you're online."
            DownloadWait.SignedOut -> "Sign in to download" to null
            DownloadWait.None -> "Downloading ${songCount(summary.active)}" to null
        }
        summary.storageFull -> "Phone storage is full" to "Free up space, then try again."
        summary.failed > 0 -> "${songCount(summary.failed)} couldn't download" to "They'll try again when you're back online."
        else -> null
    }
    // The last thing said stays while the row folds away.
    var shown by remember { mutableStateOf(line) }
    if (line != null) shown = line
    val downloading = summary.active > 0 && summary.waiting == DownloadWait.None
    val failed = summary.active == 0 && summary.failed > 0
    AnimatedVisibility(
        visible = line != null,
        enter = expandVertically(Motion.settle(IntSize.VisibilityThreshold)) + fadeIn(Motion.fadeIn(260, delayMillis = 60)),
        exit = shrinkVertically(Motion.settle(IntSize.VisibilityThreshold)) + fadeOut(Motion.fadeOut(140)),
    ) {
        val (title, detail) = shown ?: return@AnimatedVisibility
        Column(
            Modifier
                .fillMaxWidth()
                .padding(horizontal = ScreenGutter)
                .padding(bottom = 16.dp)
                .clip(RoundedCornerShape(14.dp))
                .background(ZColors.Surface1)
                .border(1.dp, ZColors.Hairline, RoundedCornerShape(14.dp))
                .padding(horizontal = 16.dp, vertical = 14.dp),
        ) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f)) {
                    Text(
                        text = title,
                        style = MaterialTheme.typography.titleSmall,
                        color = if (failed) ZColors.Error else ZColors.TextPrimary,
                    )
                    if (detail != null) {
                        Spacer(Modifier.height(2.dp))
                        Text(detail, style = MaterialTheme.typography.bodySmall, color = ZColors.TextSecondary)
                    }
                }
                if (failed && !summary.storageFull) {
                    Spacer(Modifier.width(12.dp))
                    SecondaryButton(text = "Retry", onClick = downloads::retryFailed, icon = R.drawable.ic_refresh, height = 38.dp)
                }
            }
            if (downloading) {
                Spacer(Modifier.height(12.dp))
                val progress = rememberSmoothProgress(active = true) { downloads.roundProgress.value }
                Box(
                    Modifier
                        .fillMaxWidth()
                        .height(3.dp)
                        .clip(CircleShape)
                        .background(ZColors.Surface3)
                        .drawBehind {
                            drawRect(accent, size = Size(size.width * progress.value.coerceIn(0f, 1f), size.height))
                        },
                )
            }
        }
    }
}

/**
 * Under a "can't reach the server" message: the way to the music that's on the phone. Only
 * there when something is downloaded.
 */
@Composable
fun OpenDownloadsButton(onClick: () -> Unit, modifier: Modifier = Modifier) {
    val downloads = LocalDownloads.current ?: return
    val summary by downloads.summary.collectAsStateWithLifecycle()
    if (summary.songCount == 0) return
    Box(modifier.fillMaxWidth().padding(bottom = 32.dp), contentAlignment = Alignment.Center) {
        SecondaryButton(text = "Open Downloads", onClick = onClick, icon = R.drawable.ic_download)
    }
}
