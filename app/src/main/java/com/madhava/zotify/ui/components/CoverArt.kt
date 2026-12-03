package com.madhava.zotify.ui.components

import androidx.annotation.DrawableRes
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import coil3.compose.AsyncImage
import com.madhava.zotify.R
import com.madhava.zotify.data.CoverSize
import com.madhava.zotify.data.SubsonicUrls
import com.madhava.zotify.ui.theme.ZColors

/**
 * Square art with rounded corners (album cover, playlist mosaic or artist photo). Shows a
 * quiet [placeholder] icon until the image arrives. Pass [Dp.Unspecified] as [size] to size
 * it with [modifier] instead.
 */
@Composable
fun CoverArt(
    coverArtId: String?,
    size: Dp,
    modifier: Modifier = Modifier,
    corner: Dp = 8.dp,
    pixelSize: Int = CoverSize.SMALL,
    @DrawableRes placeholder: Int = R.drawable.ic_music_note,
    version: String? = null,
    /** A smaller size of the same art, shown first while [pixelSize] loads (it's usually cached already). */
    previewPixelSize: Int? = null,
) {
    val shape = RoundedCornerShape(corner)
    Box(
        modifier = modifier
            .size(size)
            .clip(shape)
            .background(ZColors.Surface3),
        contentAlignment = Alignment.Center,
    ) {
        Icon(
            painter = painterResource(placeholder),
            contentDescription = null,
            tint = ZColors.TextTertiary,
            modifier = Modifier.fillMaxWidth(0.42f),
        )
        if (coverArtId != null && previewPixelSize != null) {
            AsyncImage(
                model = SubsonicUrls.coverArt(coverArtId, previewPixelSize, version),
                contentDescription = null,
                contentScale = ContentScale.Crop,
                modifier = Modifier.fillMaxSize(),
            )
        }
        if (coverArtId != null) {
            AsyncImage(
                model = SubsonicUrls.coverArt(coverArtId, pixelSize, version),
                contentDescription = null,
                contentScale = ContentScale.Crop,
                modifier = Modifier.fillMaxSize(),
            )
        }
        // A hairline edge keeps dark covers from melting into the background.
        Box(Modifier.fillMaxSize().border(0.5.dp, ZColors.Hairline, shape))
    }
}
