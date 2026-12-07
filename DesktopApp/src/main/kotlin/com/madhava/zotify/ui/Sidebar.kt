package com.madhava.zotify.ui

import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.hoverable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsHoveredAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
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
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.madhava.zotify.R
import com.madhava.zotify.data.Playlist
import com.madhava.zotify.ui.components.CoverArt
import com.madhava.zotify.ui.components.onSecondaryClick
import com.madhava.zotify.ui.components.pressable
import com.madhava.zotify.ui.navigation.Route
import com.madhava.zotify.ui.navigation.Tab
import com.madhava.zotify.ui.theme.LocalAccent
import com.madhava.zotify.ui.theme.Motion
import com.madhava.zotify.ui.theme.ZColors

/** Which sidebar item is the page you're on. */
sealed interface SidebarPlace {
    data class TabRoot(val tab: Tab) : SidebarPlace
    data class Page(val route: Route) : SidebarPlace
}

/**
 * The left side of the window: Home and Library, then Liked Songs and your playlists (the one
 * playing glows in the accent), with New playlist. On a narrow window it's a rail of icons
 * and covers ([compact]).
 */
@Composable
fun Sidebar(
    compact: Boolean,
    place: SidebarPlace,
    playlists: List<Playlist>,
    /** The playlist (or Liked Songs, "liked") the queue is playing, if any. */
    playingList: String?,
    onSelectTab: (Tab) -> Unit,
    onOpen: (Route) -> Unit,
    onNewPlaylist: () -> Unit,
    onPlaylistMenu: (id: String, name: String, at: Offset) -> Unit,
    modifier: Modifier = Modifier,
) {
    Column(
        modifier
            .fillMaxHeight()
            .width(if (compact) RAIL_WIDTH else SIDEBAR_WIDTH)
            .background(ZColors.Black)
            .drawBehind { drawRect(ZColors.Hairline, Offset(size.width - 1.dp.toPx(), 0f), Size(1.dp.toPx(), size.height)) }
            // No logo or name: the window already says Zotify. Home sits level with the page title.
            .padding(top = 24.dp),
    ) {
        NavItem(
            compact = compact,
            text = "Home",
            icon = R.drawable.ic_home,
            selectedIcon = R.drawable.ic_home_filled,
            selected = place == SidebarPlace.TabRoot(Tab.Home),
            onClick = { onSelectTab(Tab.Home) },
        )
        NavItem(
            compact = compact,
            text = "Library",
            icon = R.drawable.ic_library_music,
            selectedIcon = R.drawable.ic_library_music_filled,
            selected = place == SidebarPlace.TabRoot(Tab.Library),
            onClick = { onSelectTab(Tab.Library) },
        )

        // Your playlists.
        Row(
            Modifier
                .fillMaxWidth()
                .padding(start = if (compact) 0.dp else 24.dp, end = if (compact) 0.dp else 12.dp, top = 28.dp, bottom = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = if (compact) Arrangement.Center else Arrangement.Start,
        ) {
            if (!compact) {
                Text(
                    "Playlists",
                    style = MaterialTheme.typography.labelMedium,
                    color = ZColors.TextTertiary,
                    modifier = Modifier.weight(1f),
                )
            }
            com.madhava.zotify.ui.components.IconCircleButton(
                icon = R.drawable.ic_add,
                contentDescription = "New playlist",
                onClick = onNewPlaylist,
                size = 34.dp,
                iconSize = 20.dp,
                tint = ZColors.TextSecondary,
                haptic = null,
            )
        }
        LazyColumn(
            contentPadding = PaddingValues(bottom = 16.dp),
            modifier = Modifier.weight(1f),
        ) {
            item(key = "liked") {
                ListItem(
                    compact = compact,
                    title = "Liked Songs",
                    selected = place == SidebarPlace.Page(Route.Liked),
                    playing = playingList == "liked",
                    onClick = { onOpen(Route.Liked) },
                    art = { LikedArt(it) },
                )
            }
            items(playlists, key = { it.id }) { playlist ->
                ListItem(
                    compact = compact,
                    title = playlist.name,
                    selected = place == SidebarPlace.Page(Route.Playlist(playlist.id)),
                    playing = playingList == "playlist:${playlist.id}",
                    onClick = { onOpen(Route.Playlist(playlist.id)) },
                    modifier = Modifier.onSecondaryClick { at -> onPlaylistMenu(playlist.id, playlist.name, at) },
                    art = { size ->
                        CoverArt(
                            coverArtId = playlist.coverArtId,
                            size = size,
                            corner = 6.dp,
                            placeholder = R.drawable.ic_queue_music,
                            version = playlist.changed,
                        )
                    },
                )
            }
        }
    }
}

/** Home or Library: an icon that fills in when it's the page you're on. */
@Composable
private fun NavItem(
    compact: Boolean,
    text: String,
    icon: String,
    selectedIcon: String,
    selected: Boolean,
    onClick: () -> Unit,
) {
    val lit by animateFloatAsState(if (selected) 1f else 0f, Motion.fadeIn(180), label = "navItem")
    val color = lerp(ZColors.TextSecondary, ZColors.TextPrimary, lit)
    Row(
        Modifier
            .fillMaxWidth()
            .padding(horizontal = 12.dp)
            .hoverRow(onClick)
            .padding(horizontal = if (compact) 0.dp else 12.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = if (compact) Arrangement.Center else Arrangement.Start,
    ) {
        Icon(painterResource(if (selected) selectedIcon else icon), contentDescription = text, tint = color, modifier = Modifier.size(24.dp))
        if (!compact) {
            Spacer(Modifier.width(16.dp))
            Text(text, style = MaterialTheme.typography.titleSmall, color = color)
        }
    }
}

/** Liked Songs or a playlist: its art and name. The one you're on is lit; the one playing glows. */
@Composable
private fun ListItem(
    compact: Boolean,
    title: String,
    selected: Boolean,
    playing: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    art: @Composable (Dp) -> Unit,
) {
    val accent = LocalAccent.current
    val glow by animateFloatAsState(if (playing) 1f else 0f, Motion.fadeIn(300), label = "listPlaying")
    val back by animateColorAsState(
        if (selected) Color.White.copy(alpha = 0.07f) else Color.Transparent,
        Motion.fadeIn(180),
        label = "listSelected",
    )
    Row(
        modifier
            .fillMaxWidth()
            .padding(horizontal = 12.dp)
            .clip(RoundedCornerShape(10.dp))
            .background(back)
            .hoverRow(onClick)
            .padding(horizontal = if (compact) 0.dp else 8.dp, vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = if (compact) Arrangement.Center else Arrangement.Start,
    ) {
        art(ART_SIZE)
        if (!compact) {
            Spacer(Modifier.width(12.dp))
            Text(
                text = title,
                style = MaterialTheme.typography.bodyMedium,
                color = lerp(if (selected) ZColors.TextPrimary else ZColors.TextSecondary, accent, glow),
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

/** Liked Songs' art: a heart on the accent color, like in Library. */
@Composable
private fun LikedArt(size: Dp) {
    val accent = LocalAccent.current
    Box(
        Modifier
            .size(size)
            .clip(RoundedCornerShape(6.dp))
            .background(Brush.linearGradient(listOf(accent, lerp(accent, Color.Black, 0.55f))))
            .border(0.5.dp, ZColors.Hairline, RoundedCornerShape(6.dp)),
        contentAlignment = Alignment.Center,
    ) {
        Icon(painterResource(R.drawable.ic_favorite), contentDescription = null, tint = Color.White.copy(alpha = 0.92f), modifier = Modifier.size(size * 0.5f))
    }
}

/** A sidebar row: a soft light under the mouse, and the usual press. */
@Composable
private fun Modifier.hoverRow(onClick: () -> Unit): Modifier {
    val interaction = remember { MutableInteractionSource() }
    val hovered by interaction.collectIsHoveredAsState()
    val light by animateColorAsState(
        if (hovered) Color.White.copy(alpha = 0.05f) else Color.Transparent,
        if (hovered) Motion.fadeIn(60) else Motion.fadeIn(220),
        label = "sidebarHover",
    )
    return this
        .hoverable(interaction)
        .pressable(onClick = onClick, pressedScale = 0.98f, interactionSource = interaction)
        .clip(RoundedCornerShape(10.dp))
        .background(light)
}

val SIDEBAR_WIDTH = 248.dp
val RAIL_WIDTH = 76.dp
private val ART_SIZE = 40.dp
