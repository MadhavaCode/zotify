package com.madhava.zotify.ui.theme

import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.MotionScheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.ui.graphics.Color

/** Color taken from the playing song's cover art. Tints the glow, mini player and "playing" marks. */
val LocalAccent = compositionLocalOf { ZColors.DefaultAccent }

/**
 * True for the part of the screen the player card covers, while it's open. Looping
 * animations there (the "playing" bars, the mini player's scrolling title) pause, so that
 * part can be drawn once and kept, and the card stays smooth.
 */
val LocalCovered = compositionLocalOf { false }

private val ZotifyColors = darkColorScheme(
    primary = ZColors.TextPrimary,
    onPrimary = ZColors.Black,
    primaryContainer = ZColors.Surface3,
    onPrimaryContainer = ZColors.TextPrimary,
    secondary = ZColors.TextSecondary,
    onSecondary = ZColors.Black,
    tertiary = ZColors.DefaultAccent,
    background = ZColors.Black,
    onBackground = ZColors.TextPrimary,
    surface = ZColors.Black,
    onSurface = ZColors.TextPrimary,
    surfaceVariant = ZColors.Surface2,
    onSurfaceVariant = ZColors.TextSecondary,
    surfaceContainerLowest = ZColors.Black,
    surfaceContainerLow = ZColors.Surface1,
    surfaceContainer = ZColors.Surface2,
    surfaceContainerHigh = ZColors.Surface3,
    surfaceContainerHighest = Color(0xFF2A2A31),
    outline = Color(0xFF3A3A42),
    outlineVariant = ZColors.Hairline,
    error = ZColors.Error,
    onError = ZColors.Black,
    scrim = Color.Black,
)

@Composable
fun ZotifyTheme(content: @Composable () -> Unit) {
    MaterialTheme(
        colorScheme = ZotifyColors,
        motionScheme = MotionScheme.expressive(),
        typography = ZotifyTypography,
        content = content,
    )
}
