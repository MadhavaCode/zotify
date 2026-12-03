package com.madhava.zotify.playback

import android.net.Uri
import android.os.Bundle
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import java.util.concurrent.atomic.AtomicLong
import com.madhava.zotify.data.CoverSize
import com.madhava.zotify.data.Song
import com.madhava.zotify.data.SubsonicUrls

private const val EXTRA_COVER_ART_ID = "coverArtId"
private const val EXTRA_ALBUM_ID = "albumId"
private const val EXTRA_ARTIST_ID = "artistId"
private const val EXTRA_TRACK = "track"

/** A song as a Media3 item: stream URL + metadata for the notification and lock screen. */
fun Song.toMediaItem(): MediaItem = MediaItem.Builder()
    .setMediaId(id)
    .setUri(SubsonicUrls.stream(id))
    .setCustomCacheKey(cacheKey(id))
    .setTag(nextQueueKey())
    .setMediaMetadata(
        MediaMetadata.Builder()
            .setTitle(title)
            .setArtist(artist)
            .setAlbumTitle(album)
            .setArtworkUri(coverArtId?.let { Uri.parse(SubsonicUrls.coverArt(it, CoverSize.LARGE)) })
            .setDurationMs(durationSeconds * 1000L)
            .setIsPlayable(true)
            .setIsBrowsable(false)
            .setMediaType(MediaMetadata.MEDIA_TYPE_MUSIC)
            .setExtras(
                Bundle().apply {
                    putString(EXTRA_COVER_ART_ID, coverArtId)
                    putString(EXTRA_ALBUM_ID, albumId)
                    putString(EXTRA_ARTIST_ID, artistId)
                    track?.let { putInt(EXTRA_TRACK, it) }
                },
            )
            .build(),
    )
    .build()

