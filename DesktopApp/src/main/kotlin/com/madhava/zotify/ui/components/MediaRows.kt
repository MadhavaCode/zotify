package com.madhava.zotify.ui.components

import com.madhava.zotify.ui.theme.Motion
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.interaction.collectIsHoveredAsState
import androidx.compose.foundation.hoverable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.madhava.zotify.R
import com.madhava.zotify.data.Album
import com.madhava.zotify.data.CoverSize
import com.madhava.zotify.ui.theme.ZColors

/** A list row with art, a title and a line below: used for playlists and artists. */
@Composable
fun MediaRow(
    coverArtId: String?,
    title: String,
    subtitle: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    round: Boolean = false,
    placeholder: String = R.drawable.ic_music_note,
    coverVersion: String? = null,
    /** In place of the cover (e.g. Liked Songs' heart). */
    art: (@Composable () -> Unit)? = null,
    /** A small mark before the subtitle (e.g. how its download stands). */
    badge: (@Composable () -> Unit)? = null,
) {
    val interaction = remember { MutableInteractionSource() }
    val pressed by interaction.collectIsPressedAsState()
    val hovered by interaction.collectIsHoveredAsState()
    val highlight by animateColorAsState(
        when {
            pressed -> Color.White.copy(alpha = 0.07f)
            hovered -> Color.White.copy(alpha = 0.04f)
            else -> Color.Transparent
        },
        // Lights at once, fades gently after.
        if (pressed || hovered) Motion.fadeIn(60) else Motion.fadeIn(280),
        label = "rowHighlight",
    )
    Row(
        modifier = modifier
            .fillMaxWidth()
            .padding(horizontal = 8.dp)
            .hoverable(interaction)
            .pressable(onClick = onClick, pressedScale = 0.985f, interactionSource = interaction)
            .clip(RoundedCornerShape(14.dp))
            .background(highlight)
            .padding(horizontal = 16.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (art != null) {
            art()
        } else {
            CoverArt(
                coverArtId = coverArtId,
                size = 60.dp,
                corner = if (round) 30.dp else 8.dp,
                placeholder = placeholder,
                version = coverVersion,
            )
        }
        Spacer(Modifier.width(14.dp))
        Column(Modifier.weight(1f)) {
            Text(
                text = title,
                style = MaterialTheme.typography.titleMedium,
                color = ZColors.TextPrimary,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Spacer(Modifier.height(3.dp))
            Row(verticalAlignment = Alignment.CenterVertically) {
                badge?.invoke()
                Text(
                    text = subtitle,
                    style = MaterialTheme.typography.bodySmall,
                    color = ZColors.TextSecondary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}

/** An album as a square cover with its name and artist (or year) below. */
@Composable
fun AlbumTile(
    album: Album,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    showYear: Boolean = false,
) {
    Column(
        modifier = modifier.pressable(onClick = onClick, pressedScale = 0.96f),
    ) {
        CoverArt(
            coverArtId = album.coverArtId,
            size = Dp.Unspecified,
            corner = 10.dp,
            pixelSize = CoverSize.LARGE,
            placeholder = R.drawable.ic_album,
            modifier = Modifier
                .fillMaxWidth()
                .aspectRatio(1f),
        )
        Spacer(Modifier.height(10.dp))
        Text(
            text = album.name,
            style = MaterialTheme.typography.titleSmall,
            color = ZColors.TextPrimary,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        Spacer(Modifier.height(2.dp))
        Text(
            text = if (showYear) listOfNotNull(album.year?.toString(), songCount(album.songCount)).joinToString(" · ") else album.artist,
            style = MaterialTheme.typography.bodySmall,
            color = ZColors.TextSecondary,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

/** A genre as a colored card. Each genre always gets the same color. */
@Composable
fun GenreCard(name: String, songs: Int, onClick: () -> Unit, modifier: Modifier = Modifier) {
    val color = genreColor(name)
    val shape = RoundedCornerShape(14.dp)
    Box(
        modifier = modifier
            .height(100.dp)
            .pressable(onClick = onClick, pressedScale = 0.96f)
            .clip(shape)
            .drawBehind {
                drawRect(
                    Brush.linearGradient(
                        listOf(color, lerp(color, Color.Black, 0.45f)),
                        start = Offset.Zero,
                        end = Offset(size.width, size.height),
                    ),
                )
            }
            .border(1.dp, ZColors.Hairline, shape)
            .padding(14.dp),
    ) {
        Text(
            text = name,
            style = MaterialTheme.typography.titleLarge.copy(fontWeight = FontWeight.Bold),
            color = Color.White,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.align(Alignment.TopStart),
        )
        Text(
            text = songCount(songs),
            style = MaterialTheme.typography.bodySmall,
            color = Color.White.copy(alpha = 0.78f),
            modifier = Modifier.align(Alignment.BottomStart),
        )
    }
}

/** A stable, rich color for a genre name. */
fun genreColor(name: String): Color {
    val hue = ((name.lowercase().hashCode().toLong() and 0xFFFFFFFFL) % 360L).toFloat()
    return Color.hsl(hue, 0.58f, 0.42f)
}

/** A pill-shaped filter, white when selected. */
@Composable
fun FilterPill(text: String, selected: Boolean, onClick: () -> Unit, modifier: Modifier = Modifier) {
    val spec = tween<Color>(200)
    val container by animateColorAsState(if (selected) ZColors.TextPrimary else ZColors.Surface2, spec, label = "pillBg")
    val content by animateColorAsState(if (selected) ZColors.Black else ZColors.TextPrimary, spec, label = "pillFg")
    val edge by animateColorAsState(if (selected) Color.Transparent else ZColors.Hairline, spec, label = "pillEdge")
    Box(
        modifier = modifier
            .height(36.dp)
            .semantics { this.selected = selected }
            .pressable(onClick = onClick, pressedScale = 0.94f, role = Role.Tab)
            .clip(CircleShape)
            .background(container)
            .border(1.dp, edge, CircleShape)
            .padding(horizontal = 14.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(text, style = MaterialTheme.typography.labelMedium, color = content)
    }
}

/** A heading inside a list, like "Albums". */
@Composable
fun SectionTitle(text: String, modifier: Modifier = Modifier) {
    Text(
        text = text,
        style = MaterialTheme.typography.headlineSmall,
        color = ZColors.TextPrimary,
        modifier = modifier.padding(start = ScreenGutter, end = ScreenGutter, top = 40.dp, bottom = 16.dp),
    )
}

fun songCount(count: Int): String = if (count == 1) "1 song" else "$count songs"

/** "1 hr 5 min" or "42 min" for a total length. */
fun totalDuration(seconds: Int): String? {
    if (seconds <= 0) return null
    val hours = seconds / 3600
    val minutes = (seconds % 3600) / 60
    return when {
        hours > 0 && minutes > 0 -> "$hours hr $minutes min"
        hours > 0 -> "$hours hr"
        else -> "${minutes.coerceAtLeast(1)} min"
    }
}
