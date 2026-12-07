package com.madhava.zotify.ui.player

import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.hoverable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsHoveredAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.input.pointer.PointerIcon
import androidx.compose.ui.input.pointer.pointerHoverIcon
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.madhava.zotify.R
import com.madhava.zotify.playback.PlayerState
import com.madhava.zotify.ui.components.CoverArt
import com.madhava.zotify.ui.components.IconCircleButton
import com.madhava.zotify.ui.components.formatDuration
import com.madhava.zotify.ui.components.pressable
import com.madhava.zotify.ui.theme.LocalAccent
import com.madhava.zotify.ui.theme.Motion
import com.madhava.zotify.ui.theme.TabularNumbers
import com.madhava.zotify.ui.theme.ZColors
import kotlinx.coroutines.delay

/**
 * The player along the bottom of the window: what's playing (with its heart) on the left,
 * previous / play / next and the seek line in the middle, and the Now playing panel's switch
 * on the right. No volume: the system's volume keys already do that.
 */
@Composable
fun PlayerBar(
    state: PlayerState,
    liked: Boolean,
    panelOpen: Boolean,
    onToggleLike: () -> Unit,
    onPlayPause: () -> Unit,
    onNext: () -> Unit,
    onPrevious: () -> Unit,
    onSeek: (Long) -> Unit,
    onTogglePanel: () -> Unit,
    onOpenSong: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val song = state.nowPlaying ?: return
    Row(
        modifier
            .fillMaxWidth()
            .height(BAR_HEIGHT)
            .background(ZColors.Black)
            .drawBehind { drawRect(ZColors.Hairline, size = Size(size.width, 1.dp.toPx())) }
            .padding(horizontal = 16.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        // What's playing. A click on it shows Now playing.
        Row(Modifier.weight(1f), verticalAlignment = Alignment.CenterVertically) {
            Row(
                Modifier
                    .weight(1f, fill = false)
                    .pressable(onClick = onOpenSong, pressedScale = 0.98f),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                AnimatedContent(
                    targetState = song,
                    contentKey = { it.coverArtId },
                    transitionSpec = { fadeIn(Motion.fadeIn(220)) togetherWith fadeOut(Motion.fadeOut(160)) },
                    label = "barCover",
                ) { shown ->
                    CoverArt(coverArtId = shown.coverArtId, size = 56.dp, corner = 8.dp)
                }
                Spacer(Modifier.width(14.dp))
                Column(Modifier.widthIn(max = 280.dp)) {
                    Text(
                        text = song.title,
                        style = MaterialTheme.typography.titleSmall,
                        color = ZColors.TextPrimary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Spacer(Modifier.height(2.dp))
                    Text(
                        text = song.artist,
                        style = MaterialTheme.typography.bodySmall,
                        color = ZColors.TextSecondary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
            Spacer(Modifier.width(6.dp))
            HeartButton(liked = liked, onClick = onToggleLike)
        }

        // The controls and the seek line.
        Column(
            Modifier.weight(1.3f).widthIn(max = 640.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Row(
                horizontalArrangement = Arrangement.spacedBy(14.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                IconCircleButton(
                    icon = R.drawable.ic_skip_previous,
                    contentDescription = "Previous",
                    onClick = onPrevious,
                    size = 38.dp,
                    iconSize = 24.dp,
                    tint = ZColors.TextSecondary,
                    haptic = null,
                )
                PlayPauseButton(playing = state.playWhenReady, onClick = onPlayPause)
                IconCircleButton(
                    icon = R.drawable.ic_skip_next,
                    contentDescription = "Next",
                    onClick = onNext,
                    size = 38.dp,
                    iconSize = 24.dp,
                    tint = ZColors.TextSecondary,
                    haptic = null,
                )
            }
            Spacer(Modifier.height(4.dp))
            SeekLine(state = state, onSeek = onSeek)
        }

        // The Now playing panel's switch, lit while it's open.
        Row(Modifier.weight(1f), horizontalArrangement = Arrangement.End) {
            val lit by animateFloatAsState(if (panelOpen) 1f else 0f, Motion.fadeIn(180), label = "panelSwitch")
            IconCircleButton(
                icon = R.drawable.ic_queue_music,
                contentDescription = if (panelOpen) "Hide Now playing" else "Show Now playing",
                onClick = onTogglePanel,
                size = 40.dp,
                iconSize = 22.dp,
                tint = lerp(ZColors.TextSecondary, LocalAccent.current, lit),
                haptic = null,
            )
        }
    }
}

/** The heart: like or unlike the song that's playing. */
@Composable
fun HeartButton(liked: Boolean, onClick: () -> Unit, size: androidx.compose.ui.unit.Dp = 40.dp) {
    val accent = LocalAccent.current
    AnimatedContent(
        targetState = liked,
        transitionSpec = { scaleIn(Motion.pop(), initialScale = 0.55f) + fadeIn(Motion.fadeIn(120)) togetherWith fadeOut(Motion.fadeOut(90)) },
        label = "heart",
    ) { isLiked ->
        IconCircleButton(
            icon = if (isLiked) R.drawable.ic_favorite else R.drawable.ic_favorite_border,
            contentDescription = if (isLiked) "Remove from Liked Songs" else "Add to Liked Songs",
            onClick = onClick,
            size = size,
            iconSize = 22.dp,
            tint = if (isLiked) accent else ZColors.TextSecondary,
            haptic = null,
        )
    }
}

/** Play/pause: a white circle, the icon popping as it swaps. */
@Composable
private fun PlayPauseButton(playing: Boolean, onClick: () -> Unit) {
    Box(
        Modifier
            .size(40.dp)
            .pressable(onClick = onClick, pressedScale = 0.9f)
            .drawBehind { drawCircle(ZColors.TextPrimary) },
        contentAlignment = Alignment.Center,
    ) {
        AnimatedContent(
            targetState = playing,
            transitionSpec = { scaleIn(Motion.pop(), initialScale = 0.55f) + fadeIn(Motion.fadeIn(120)) togetherWith fadeOut(Motion.fadeOut(90)) },
            label = "playPause",
        ) { isPlaying ->
            androidx.compose.material3.Icon(
                com.madhava.zotify.ui.painterResource(if (isPlaying) R.drawable.ic_pause else R.drawable.ic_play_arrow),
                contentDescription = if (isPlaying) "Pause" else "Play",
                tint = ZColors.Black,
                modifier = Modifier.size(24.dp),
            )
        }
    }
}

/**
 * Where the song is, with the time on each side. Click or drag to move through it.
 *
 * It's redrawn only when the fill would move by a whole pixel, or the time by a second,
 * whichever comes first: a few times a second at most, never every frame.
 */
@Composable
private fun SeekLine(state: PlayerState, onSeek: (Long) -> Unit) {
    val current by rememberUpdatedState(state)
    val currentOnSeek by rememberUpdatedState(onSeek)
    var widthPx by remember { mutableFloatStateOf(0f) }
    // The clock the line is drawn at: moved on only when something visible changes.
    var now by remember { mutableLongStateOf(uptimeMs()) }
    // While dragging: where the knob is (0–1). Null otherwise.
    var dragging by remember { mutableStateOf<Float?>(null) }
    val hover = remember { MutableInteractionSource() }
    val hovered by hover.collectIsHoveredAsState()
    val lift by animateFloatAsState(if (hovered || dragging != null) 1f else 0f, Motion.fadeIn(140), label = "seekHover")

    LaunchedEffect(state, widthPx) {
        now = uptimeMs()
        if (!state.isPlaying || state.durationMs <= 0) return@LaunchedEffect
        while (true) {
            val position = state.positionNow()
            val msPerPixel = if (widthPx > 0f) state.durationMs / widthPx else Float.MAX_VALUE
            val toNextSecond = 1_000 - position % 1_000
            val wait = minOf(toNextSecond.toFloat(), msPerPixel.coerceAtLeast(MIN_TICK_MS.toFloat())).toLong()
            delay(wait.coerceAtLeast(MIN_TICK_MS))
            now = uptimeMs()
        }
    }

    val duration = state.durationMs
    val shownMs = dragging?.let { (it * duration).toLong() } ?: state.positionNow(now)
    val accent = LocalAccent.current
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        TimeText(formatDuration((shownMs / 1000).toInt()).ifEmpty { "0:00" }, TextAlign.End)
        Box(
            Modifier
                .weight(1f)
                .height(18.dp)
                .padding(horizontal = 10.dp)
                .onSizeChanged { widthPx = it.width.toFloat() }
                .hoverable(hover)
                .then(if (duration > 0) Modifier.pointerHoverIcon(PointerIcon.Hand) else Modifier)
                .pointerInput(Unit) {
                    awaitEachGesture {
                        val down = awaitFirstDown()
                        val length = current.durationMs
                        if (length <= 0 || size.width == 0) return@awaitEachGesture
                        fun fraction(x: Float) = (x / size.width).coerceIn(0f, 1f)
                        dragging = fraction(down.position.x)
                        down.consume()
                        while (true) {
                            val change = awaitPointerEvent().changes.firstOrNull { it.id == down.id } ?: continue
                            change.consume()
                            if (!change.pressed) break
                            dragging = fraction(change.position.x)
                        }
                        val target = dragging
                        dragging = null
                        if (target != null) currentOnSeek((target * length).toLong())
                    }
                }
                .drawBehind {
                    val trackHeight = (3f + 2f * lift).dp.toPx()
                    val top = (size.height - trackHeight) / 2f
                    val radius = CornerRadius(trackHeight / 2f)
                    drawRoundRect(Color.White.copy(alpha = 0.16f), Offset(0f, top), Size(size.width, trackHeight), radius)
                    val fraction = if (duration > 0) (shownMs.toFloat() / duration).coerceIn(0f, 1f) else 0f
                    // Whole pixels only: the fill steps cleanly, in step with the redraws.
                    val filled = kotlin.math.floor(size.width * fraction)
                    if (filled > 0f) {
                        drawRoundRect(lerp(ZColors.TextPrimary, accent, lift), Offset(0f, top), Size(filled, trackHeight), radius)
                    }
                    if (lift > 0f) {
                        drawCircle(ZColors.TextPrimary, radius = 6.dp.toPx() * lift, center = Offset(filled, size.height / 2f))
                    }
                },
        )
        TimeText(formatDuration((duration / 1000).toInt()), TextAlign.Start)
    }
}

@Composable
private fun TimeText(text: String, align: TextAlign) {
    Text(
        text = text,
        style = MaterialTheme.typography.labelSmall.merge(TabularNumbers),
        color = ZColors.TextTertiary,
        textAlign = align,
        maxLines = 1,
        modifier = Modifier.width(44.dp),
    )
}

private fun uptimeMs() = System.nanoTime() / 1_000_000

/** Never redrawn more often than this, however long the song or wide the line. */
private const val MIN_TICK_MS = 120L

/** The player bar's height. */
val BAR_HEIGHT = 88.dp
