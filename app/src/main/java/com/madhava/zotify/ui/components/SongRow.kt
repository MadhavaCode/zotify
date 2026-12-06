package com.madhava.zotify.ui.components

import com.madhava.zotify.ui.theme.Motion
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.madhava.zotify.R
import com.madhava.zotify.data.Song
import com.madhava.zotify.ui.theme.LocalAccent
import com.madhava.zotify.ui.theme.TabularNumbers
import com.madhava.zotify.ui.theme.ZColors

/**
 * One song in a list: cover, title, artist, length. The playing song is marked in the accent
 * color. With a [number] (album track lists) the number stands in for the cover. A small mark
 * before the artist shows a downloaded song.
 */
@Composable
fun SongRow(
    song: Song,
    isCurrent: Boolean,
    isPlaying: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    number: Int? = null,
    onMore: (() -> Unit)? = null,
) {
    val accent = LocalAccent.current
    val interaction = remember { MutableInteractionSource() }
    val pressed by interaction.collectIsPressedAsState()
    val highlight by animateColorAsState(
        if (pressed) Color.White.copy(alpha = 0.06f) else Color.Transparent,
        // Lights at once under the finger, fades gently after.
        if (pressed) Motion.fadeIn(60) else Motion.fadeIn(280),
        label = "rowHighlight",
    )
    val overlay by animateFloatAsState(
        if (isCurrent) 1f else 0f,
        tween(SONG_CHANGE_MS, easing = FastOutSlowInEasing),
        label = "rowOverlay",
    )
    // Mixed straight from the accent (not animated separately), so the title recolors in
    // step with everything else when the song changes.
    val titleColor = lerp(ZColors.TextPrimary, accent, overlay)

    Row(
        modifier = modifier
            .fillMaxWidth()
            .padding(horizontal = 8.dp)
            .pressable(onClick = onClick, pressedScale = 0.985f, interactionSource = interaction, onLongClick = onMore)
            .clip(RoundedCornerShape(14.dp))
            .background(highlight)
            .padding(horizontal = 16.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (number != null) {
            Box(Modifier.width(30.dp), contentAlignment = Alignment.Center) {
                if (isCurrent) {
                    PlayingBars(animating = isPlaying, color = accent)
                } else {
                    Text(
                        text = number.toString(),
                        style = MaterialTheme.typography.bodyMedium.merge(TabularNumbers),
                        color = ZColors.TextTertiary,
                    )
                }
            }
        } else Box {
            CoverArt(coverArtId = song.coverArtId, size = 50.dp)
            if (overlay > 0f) {
                Box(
                    Modifier
                        .matchParentSize()
                        .graphicsLayer {
                            alpha = overlay
                            val scale = 0.7f + 0.3f * overlay
                            scaleX = scale
                            scaleY = scale
                        }
                        .clip(RoundedCornerShape(8.dp))
                        .background(Color.Black.copy(alpha = 0.55f)),
                    contentAlignment = Alignment.Center,
                ) {
                    PlayingBars(animating = isPlaying, color = accent)
                }
            }
        }
        Spacer(Modifier.width(14.dp))
        Column(Modifier.weight(1f)) {
            Text(
                text = song.title,
                style = MaterialTheme.typography.titleMedium,
                color = titleColor,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Spacer(Modifier.height(2.dp))
            Row(verticalAlignment = Alignment.CenterVertically) {
                // Marks a song that's downloaded (or downloading); no room taken otherwise.
                DownloadBadge(song.id)
                Text(
                    text = song.artist,
                    style = MaterialTheme.typography.bodySmall,
                    color = ZColors.TextSecondary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f, fill = false),
                )
            }
        }
        Spacer(Modifier.width(12.dp))
        Text(
            text = formatDuration(song.durationSeconds),
            style = MaterialTheme.typography.bodySmall.merge(TabularNumbers),
            color = ZColors.TextTertiary,
        )
        if (onMore != null) {
            IconCircleButton(
                icon = R.drawable.ic_more_horiz,
                contentDescription = "More for ${song.title}",
                onClick = onMore,
                tint = ZColors.TextSecondary,
                size = 40.dp,
                iconSize = 22.dp,
                modifier = Modifier.padding(start = 4.dp).offset(x = 8.dp),
            )
        }
    }
}

fun formatDuration(seconds: Int): String {
    if (seconds <= 0) return ""
    val h = seconds / 3600
    val m = (seconds % 3600) / 60
    val s = seconds % 60
    return if (h > 0) "%d:%02d:%02d".format(h, m, s) else "%d:%02d".format(m, s)
}
