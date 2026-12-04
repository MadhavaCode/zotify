package com.madhava.zotify.ui.components

import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.snap
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.MarqueeSpacing
import androidx.compose.foundation.background
import androidx.compose.foundation.basicMarquee
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.CompositingStrategy
import androidx.compose.ui.graphics.Outline
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.coerceAtLeast
import androidx.compose.ui.unit.coerceAtMost
import androidx.compose.ui.unit.dp
import coil3.imageLoader
import coil3.request.ImageRequest
import com.madhava.zotify.R
import com.madhava.zotify.data.CoverSize
import com.madhava.zotify.data.SubsonicUrls
import com.madhava.zotify.playback.NowPlaying
import com.madhava.zotify.playback.PlayerState
import com.madhava.zotify.playback.QueueEntry
import com.madhava.zotify.playback.RemovedEntry
import com.madhava.zotify.ui.theme.LocalAccent
import com.madhava.zotify.ui.theme.TabularNumbers
import com.madhava.zotify.ui.theme.ZColors
import kotlin.math.roundToInt
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.StateFlow

/** What the Up next part of the card can do with the queue. */
class UpNextActions(
    val onPlay: (key: Long) -> Unit,
    val onMove: (from: Int, to: Int) -> Unit,
    val onRemove: (key: Long) -> RemovedEntry?,
    val onUndo: (RemovedEntry) -> Unit,
)

/**
 * The player card: big cover, title and artist, a seek bar, previous / play-pause / next,
 * and a heart; or, at Up next, the song small at the top with the queue underneath. It is
 * the mini player grown: it opens out of the bar (pull the bar up and it follows your finger)
 * and folds back into it (tap outside, ✕, back, or pull its top down). It sits in the middle
 * of the screen; the seek bar and buttons never move between the player and Up next.
 */
@Composable
fun PlayerCard(
    controller: PlayerCardController,
    state: PlayerState,
    barProgress: () -> Float,
    positionMs: () -> Long,
    durationMs: () -> Long,
    onSeek: (Long) -> Unit,
    onPlayPause: () -> Unit,
    onNext: () -> Unit,
    onPrevious: () -> Unit,
    liked: Boolean,
    onToggleLike: () -> Unit,
    onToggleDownload: () -> Unit,
    upNext: StateFlow<List<QueueEntry>>,
    upNextActions: UpNextActions,
) {
    CardBackHandler(controller)

    // Keep showing the last song while the card folds away.
    var last by remember { mutableStateOf<NowPlaying?>(null) }
    val current = state.nowPlaying
    SideEffect { if (current != null) last = current }
    val nowPlaying = current ?: last ?: return

    BoxWithConstraints(Modifier.fillMaxSize()) {
        Scrim(controller)

        // Centered on the screen: the same room above and below, clear of the status bar
        // and the navigation buttons, whichever is taller.
        val top = WindowInsets.statusBars.asPaddingValues().calculateTopPadding()
        val bottom = WindowInsets.navigationBars.asPaddingValues().calculateBottomPadding()
        val edge = maxOf(top, bottom) + CARD_MARGIN
        // The cover is as big as the card is wide, unless the screen is too short for that.
        val coverSize = (minOf(maxWidth, 480.dp) - (CARD_MARGIN + CARD_PADDING) * 2)
            .coerceAtMost(maxHeight - edge * 2 - CARD_PADDING * 2 - CARD_CONTENT)
            .coerceAtLeast(120.dp)

        CenteredCard(controller) {
            CardContent(
                controller = controller,
                nowPlaying = nowPlaying,
                state = state,
                coverSize = coverSize,
                barProgress = barProgress,
                positionMs = positionMs,
                durationMs = durationMs,
                onSeek = onSeek,
                onPlayPause = onPlayPause,
                onNext = onNext,
                onPrevious = onPrevious,
                liked = liked,
                onToggleLike = onToggleLike,
                onToggleDownload = onToggleDownload,
                upNext = upNext,
                upNextActions = upNextActions,
            )
        }
    }
}

/*
 * The card's own parts read whether it's out ([PlayerCardController.shown]) and which side
 * it's on ([PlayerCardController.queueMode]) themselves, in small pieces or while drawing, so
 * opening it or switching sides only touches those pieces, never the whole card: the first
 * frame of opening has almost nothing to do.
 */

/** Back from Up next goes to the player; back from the player folds the card away. */
@Composable
private fun CardBackHandler(controller: PlayerCardController) {
    BackHandler(enabled = controller.shown) {
        if (controller.queueMode) controller.showQueue(false) else controller.close()
    }
}

/** The dim behind the card: deepens as it opens. Only touchable while the card is out. */
@Composable
private fun Scrim(controller: PlayerCardController) {
    Box(
        Modifier
            .fillMaxSize()
            .graphicsLayer { alpha = SCRIM_ALPHA * controller.progress.value.coerceIn(0f, 1f) }
            .background(Color.Black)
            .then(
                if (controller.shown) Modifier.pointerInput(Unit) { detectTapGestures { controller.close() } } else Modifier,
            ),
    )
}

/**
 * Puts the card in the middle of the screen and tells [controller] where that is. The card
 * is always built (so opening never waits for it), but while it's closed it's placed off
 * screen, where it can't be seen or touched.
 */
@Composable
private fun CenteredCard(controller: PlayerCardController, content: @Composable () -> Unit) {
    Layout(content = content, modifier = Modifier.fillMaxSize()) { measurables, constraints ->
        val margin = CARD_MARGIN.roundToPx()
        val width = minOf(constraints.maxWidth - margin * 2, 480.dp.roundToPx())
        val card = measurables.first().measure(
            Constraints(minWidth = width, maxWidth = width, maxHeight = constraints.maxHeight),
        )
        val x = (constraints.maxWidth - card.width) / 2
        val y = (constraints.maxHeight - card.height) / 2
        controller.cardRect = Rect(x.toFloat(), y.toFloat(), (x + card.width).toFloat(), (y + card.height).toFloat())
        layout(constraints.maxWidth, constraints.maxHeight) {
            if (controller.shown) card.place(x, y) else card.place(x, constraints.maxHeight + card.height)
        }
    }
}

/** Space around the card, inside it, and everything in it except the cover. */
private val CARD_MARGIN = 12.dp
private val CARD_PADDING = CARD_INSET
private val CARD_CONTENT = 340.dp

/** How dark the screen behind the open card gets. */
private const val SCRIM_ALPHA = 0.66f

/** The card's corners when open (the bar's are 22 dp; it grows from one to the other). */
private val CARD_CORNER = 32.dp
private val BAR_CORNER = 22.dp

/** The card's visible outline: a rounded [rect] (the window that grows from the bar). */
private class WindowShape(private val rect: Rect, private val radius: Float) : Shape {
    override fun createOutline(size: Size, layoutDirection: LayoutDirection, density: Density): Outline =
        Outline.Rounded(RoundRect(rect, CornerRadius(radius)))
}

@Composable
private fun CardContent(
    controller: PlayerCardController,
    nowPlaying: NowPlaying,
    state: PlayerState,
    coverSize: Dp,
    barProgress: () -> Float,
    positionMs: () -> Long,
    durationMs: () -> Long,
    onSeek: (Long) -> Unit,
    onPlayPause: () -> Unit,
    onNext: () -> Unit,
    onPrevious: () -> Unit,
    liked: Boolean,
    onToggleLike: () -> Unit,
    onToggleDownload: () -> Unit,
    upNext: StateFlow<List<QueueEntry>>,
    upNextActions: UpNextActions,
) {
    val accent = LocalAccent.current
    val barColor = lerp(ZColors.Surface2, accent, 0.14f)
    val progress = controller.progress

    // Fetch the big covers of the songs next and previous would play, so they're sharp the
    // moment you skip (the server can be slow to answer).
    val context = LocalContext.current
    LaunchedEffect(state.nextCoverArtId, state.previousCoverArtId) {
        listOfNotNull(state.nextCoverArtId, state.previousCoverArtId).forEach { id ->
            context.imageLoader.enqueue(
                ImageRequest.Builder(context).data(SubsonicUrls.coverArt(id, CoverSize.LARGE)).build(),
            )
        }
    }

    Box(
        Modifier
            .fillMaxWidth()
            .graphicsLayer {
                val p = progress.value
                // Closed, the card sits where the bar is (its matching part over the bar's);
                // open, in the middle. It moves with your finger in between.
                val shift = controller.closedShift(this, size)
                translationX = (1f - p) * shift.x
                translationY = (1f - p) * shift.y
                // Only the part inside the growing window shows: the bar's outline at first,
                // the whole card when open.
                val t = p.coerceIn(0f, 1f)
                val radius = BAR_CORNER.toPx() + (CARD_CORNER.toPx() - BAR_CORNER.toPx()) * t
                shape = WindowShape(controller.window(p, this, size), radius)
                clip = true
                shadowElevation = 24.dp.toPx() * phase(p, 0.6f, 1f)
                ambientShadowColor = accent
                spotShadowColor = accent
            }
            // The card's color, filling the whole window (which starts as wide as the bar,
            // a little wider than the card), with the bar's color melting into it as it opens.
            .drawBehind {
                val window = controller.window(progress.value, this, size)
                drawRect(
                    brush = Brush.verticalGradient(
                        listOf(lerp(ZColors.Surface2, accent, 0.20f), lerp(ZColors.Surface1, accent, 0.05f)),
                        startY = 0f,
                        endY = size.height,
                    ),
                    topLeft = window.topLeft,
                    size = window.size,
                )
                val fade = 1f - phase(progress.value, 0f, 0.4f)
                if (fade > 0f) drawRect(barColor, topLeft = window.topLeft, size = window.size, alpha = fade)
            }
            // The hairline edge follows the window.
            .drawWithContent {
                drawContent()
                val p = progress.value
                val t = p.coerceIn(0f, 1f)
                val window = controller.window(p, this, size)
                val radius = BAR_CORNER.toPx() + (CARD_CORNER.toPx() - BAR_CORNER.toPx()) * t
                val inset = 0.5.dp.toPx()
                drawRoundRect(
                    color = ZColors.Hairline,
                    topLeft = Offset(window.left + inset, window.top + inset),
                    size = Size(window.width - inset * 2, window.height - inset * 2),
                    cornerRadius = CornerRadius(radius),
                    style = Stroke(width = 1.dp.toPx()),
                )
            }
            // Taps on the card stay on the card (only taps outside close it).
            .pointerInput(Unit) { detectTapGestures { } },
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                // The card's own content comes in as the bar's goes out.
                .graphicsLayer {
                    // At Up next the card's top row is the bar's own cover and title, exactly
                    // where they were, so they stay solid and the growing window simply reveals
                    // the rest. From the player, the card's content fades in as the bar's goes.
                    alpha = if (controller.queueMode) 1f else phase(progress.value, 0.02f, 0.2f)
                    // Faded by drawing each part fainter rather than through a temporary image,
                    // so opening needn't set one up first.
                    compositingStrategy = CompositingStrategy.ModulateAlpha
                }
                .padding(CARD_PADDING),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Row(
                Modifier
                    .fillMaxWidth()
                    .height(40.dp)
                    .pullToClose(controller),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = "NOW PLAYING",
                    style = MaterialTheme.typography.labelSmall,
                    color = ZColors.TextSecondary,
                    modifier = Modifier.weight(1f),
                )
                QueueButton(
                    active = { controller.queueMode },
                    // Fades when you press it; set already when the card opens at either side.
                    animate = { controller.settled },
                    onClick = { controller.showQueue(!controller.queueMode) },
                )
                Spacer(Modifier.width(4.dp))
                IconCircleButton(
                    icon = R.drawable.ic_close,
                    contentDescription = "Close",
                    onClick = controller::close,
                    tint = ZColors.TextSecondary,
                    size = 40.dp,
                    iconSize = 22.dp,
                    // Its middle lines up with the heart and the queue's drag handles.
                    modifier = Modifier.offset(x = 4.dp),
                )
            }
            Spacer(Modifier.height(16.dp))

            MorphArea(
                morph = { controller.morph.value },
                // Up next's heart arrives just after the bar's buttons have gone.
                heartEntrance = { if (controller.queueMode) phase(progress.value, 0.08f, 0.24f) else 1f },
                queueMode = { controller.queueMode },
                scrollTitle = { !controller.queueMode && controller.settled },
                coverModifier = Modifier.pullToClose(controller),
                nowPlaying = nowPlaying,
                state = state,
                coverSize = coverSize,
                liked = liked,
                onToggleLike = onToggleLike,
                onToggleDownload = onToggleDownload,
                upNext = upNext,
                upNextActions = upNextActions,
            )
            Spacer(Modifier.height(20.dp))

            SeekBar(
                songId = nowPlaying.songId,
                playing = state.isPlaying,
                // Only keeps time while the card is out.
                active = { controller.shown },
                accent = accent,
                positionMs = positionMs,
                durationMs = durationMs,
                onSeek = onSeek,
            )
            Spacer(Modifier.height(18.dp))

            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceEvenly,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                IconCircleButton(
                    icon = R.drawable.ic_skip_previous,
                    contentDescription = "Previous",
                    onClick = onPrevious,
                    size = 60.dp,
                    iconSize = 38.dp,
                )
                PlayPauseButton(state = state, onClick = onPlayPause, size = 76.dp, iconSize = 40.dp)
                IconCircleButton(
                    icon = R.drawable.ic_skip_next,
                    contentDescription = "Next",
                    onClick = onNext,
                    enabled = state.hasNext,
                    size = 60.dp,
                    iconSize = 38.dp,
                )
            }
        }

        // The bar's own look, laid over the card while it's still bar-sized, so the very first
        // frame of opening looks exactly like the bar (and the last frame of closing). Always
        // there (invisible otherwise), so its cover is loaded the moment it's needed.
        MiniPlayerGhost(
            state = state,
            progress = barProgress,
            // At Up next the card shows the same cover and title in the same place.
            showSong = { !controller.queueMode },
            modifier = Modifier
                .layout { measurable, _ ->
                    // Exactly over where the bar was (the window's start).
                    val closed = controller.window(0f, this, controller.cardRect.size)
                    val placeable = measurable.measure(
                        Constraints.fixed(closed.width.roundToInt().coerceAtLeast(0), closed.height.roundToInt().coerceAtLeast(0)),
                    )
                    // It's wider than the card; taking up no room itself keeps it from
                    // being re-centred, so it lands exactly where it's put.
                    layout(0, 0) {
                        placeable.place(closed.left.roundToInt(), closed.top.roundToInt())
                    }
                }
                .graphicsLayer {
                    alpha = 1f - phase(progress.value, 0f, GHOST_FADE)
                    compositingStrategy = CompositingStrategy.ModulateAlpha
                },
        )
    }
}

/** The bar's own look fades out over this much of the opening. */
private const val GHOST_FADE = 0.12f

/** Shows or hides Up next. Lit in the accent color while Up next is showing. */
@Composable
private fun QueueButton(active: () -> Boolean, animate: () -> Boolean, onClick: () -> Unit) {
    val accent = LocalAccent.current
    val active = active()
    val spec = if (animate()) tween<Color>(220) else snap()
    val tint by animateColorAsState(if (active) accent else ZColors.TextSecondary, spec, label = "queueTint")
    val fill by animateColorAsState(if (active) accent.copy(alpha = 0.16f) else Color.Transparent, spec, label = "queueFill")
    Box(
        modifier = Modifier
            .size(40.dp)
            .pressable(onClick = onClick, pressedScale = 0.86f, haptic = HapticFeedbackType.ContextClick)
            .clip(CircleShape)
            .background(fill),
        contentAlignment = Alignment.Center,
    ) {
        Icon(
            painter = painterResource(R.drawable.ic_queue_music),
            contentDescription = if (active) "Hide Up next" else "Show Up next",
            tint = tint,
            modifier = Modifier.size(22.dp),
        )
    }
}

