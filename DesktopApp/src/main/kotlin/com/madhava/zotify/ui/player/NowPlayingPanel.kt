package com.madhava.zotify.ui.player

import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.madhava.zotify.R
import com.madhava.zotify.data.CoverSize
import com.madhava.zotify.playback.PlayerState
import com.madhava.zotify.playback.QueueEntry
import com.madhava.zotify.playback.RemovedEntry
import com.madhava.zotify.ui.components.AmbientGlow
import com.madhava.zotify.ui.components.CoverArt
import com.madhava.zotify.ui.components.MessageView
import com.madhava.zotify.ui.components.UpNextList
import com.madhava.zotify.ui.components.vividness
import com.madhava.zotify.ui.theme.LocalAccent
import com.madhava.zotify.ui.theme.Motion
import com.madhava.zotify.ui.theme.ZColors
import kotlinx.coroutines.flow.StateFlow

/** What Up next can do: the same as on the phone's player card. */
class UpNextActions(
    val onPlay: (key: Long) -> Unit,
    val onMove: (from: Int, to: Int) -> Unit,
    val onRemove: (key: Long) -> RemovedEntry?,
    val onUndo: (RemovedEntry) -> Unit,
)

/**
 * The right-hand panel: the song playing now (big cover in its own glow, title, artist, heart),
 * then Up next, where a click jumps, the handle reorders, and ✕ (or a drag left) removes.
 * The desktop's version of the phone's player card.
 */
@Composable
fun NowPlayingPanel(
    state: PlayerState,
    liked: Boolean,
    onToggleLike: () -> Unit,
    upNext: StateFlow<List<QueueEntry>>,
    actions: UpNextActions,
    modifier: Modifier = Modifier,
) {
    val accent = LocalAccent.current
    Box(
        modifier
            .fillMaxSize()
            .background(ZColors.Black)
            .drawBehind { drawRect(ZColors.Hairline, size = Size(1.dp.toPx(), size.height)) },
    ) {
        AmbientGlow(
            color = accent,
            strength = 0.34f * (0.45f + 0.55f * accent.vividness()),
            modifier = Modifier.fillMaxWidth().height(420.dp),
        )
        val song = state.nowPlaying
        if (song == null) {
            MessageView(
                icon = R.drawable.ic_music_note,
                title = "Nothing playing",
                message = "Pick a song, or Shuffle on Home.",
                modifier = Modifier.align(Alignment.Center),
            )
            return@Box
        }
        Column(Modifier.fillMaxSize().padding(top = PANEL_PADDING)) {
            AnimatedContent(
                targetState = song,
                contentKey = { it.songId },
                transitionSpec = { fadeIn(Motion.fadeIn(260)) togetherWith fadeOut(Motion.fadeOut(160)) },
                label = "panelSong",
            ) { shown ->
                Column(Modifier.fillMaxWidth().padding(horizontal = PANEL_PADDING)) {
                    val shape = RoundedCornerShape(14.dp)
                    CoverArt(
                        coverArtId = shown.coverArtId,
                        size = Dp.Unspecified,
                        corner = 14.dp,
                        pixelSize = CoverSize.LARGE,
                        modifier = Modifier
                            .fillMaxWidth()
                            .aspectRatio(1f)
                            .shadow(30.dp, shape, ambientColor = accent, spotColor = accent),
                    )
                    Spacer(Modifier.height(20.dp))
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Column(Modifier.weight(1f)) {
                            Text(
                                text = shown.title,
                                style = MaterialTheme.typography.titleLarge,
                                color = ZColors.TextPrimary,
                                maxLines = 2,
                                overflow = TextOverflow.Ellipsis,
                            )
                            Spacer(Modifier.height(4.dp))
                            Text(
                                text = shown.artist,
                                style = MaterialTheme.typography.bodyMedium,
                                color = ZColors.TextSecondary,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                        Spacer(Modifier.width(8.dp))
                        HeartButton(liked = liked, onClick = onToggleLike, size = 44.dp)
                    }
                }
            }
            Spacer(Modifier.height(20.dp))
            UpNextList(
                upNext = upNext,
                shuffle = state.shuffle,
                interactive = { true },
                onPlay = actions.onPlay,
                onMove = actions.onMove,
                onRemove = actions.onRemove,
                onUndo = actions.onUndo,
                modifier = Modifier.weight(1f).padding(horizontal = 4.dp),
            )
        }
    }
}

/** The panel's width beside the page. */
val PANEL_WIDTH = 340.dp

private val PANEL_PADDING = 24.dp
