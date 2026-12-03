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

/**
 * Items sent from the app to the service can lose their URI on the way, so the service
 * rebuilds it from the media id.
 */
fun MediaItem.withStreamUri(): MediaItem = buildUpon()
    .setUri(SubsonicUrls.stream(mediaId))
    .setCustomCacheKey(cacheKey(mediaId))
    .setTag(nextQueueKey())
    .build()

/**
 * A number that stays with this queue item, even when the same song is queued twice or
 * the item moves. The Up next list uses it to follow each row as it animates.
 */
val MediaItem.queueKey: Long
    get() = localConfiguration?.tag as? Long ?: System.identityHashCode(this).toLong()

private val queueKeys = AtomicLong()

private fun nextQueueKey(): Long = queueKeys.incrementAndGet()

val MediaMetadata.coverArtId: String? get() = extras?.getString(EXTRA_COVER_ART_ID)

