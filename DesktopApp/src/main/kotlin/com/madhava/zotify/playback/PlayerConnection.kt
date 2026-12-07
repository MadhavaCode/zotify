package com.madhava.zotify.playback

import com.madhava.zotify.data.AppError
import com.madhava.zotify.data.Song
import kotlinx.coroutines.flow.StateFlow

data class NowPlaying(
    val songId: String,
    val title: String,
    val artist: String,
    val coverArtId: String?,
)

data class PlayerState(
    val nowPlaying: NowPlaying? = null,
    /** The user wants music playing (it may still be buffering). Drives the play/pause icon. */
    val playWhenReady: Boolean = false,
    /** Audio is actually coming out. */
    val isPlaying: Boolean = false,
    val isBuffering: Boolean = false,
    val hasNext: Boolean = false,
    /** Next picks a random song from the queue (see SecureShuffleOrder). */
    val shuffle: Boolean = false,
    val error: AppError? = null,
    /** Covers of the songs next and previous would play, so their colors can be ready in advance. */
    val nextCoverArtId: String? = null,
    val previousCoverArtId: String? = null,
    /** Where the song was at [positionAtMs] (a monotonic clock, ms); it moves on from there while playing. */
    val positionMs: Long = 0L,
    val positionAtMs: Long = 0L,
    val durationMs: Long = 0L,
) {
    /** Where the song is now, worked out without asking the player. */
    fun positionNow(nowMs: Long = System.nanoTime() / 1_000_000): Long {
        val moved = if (isPlaying) (nowMs - positionAtMs).coerceAtLeast(0L) else 0L
        val position = positionMs + moved
        return if (durationMs > 0) position.coerceAtMost(durationMs) else position
    }
}

/**
 * The app's side of playback, with the same calls as the phone's, so screens port as they are.
 * On the desktop the player lives in the app itself, so this simply passes calls to [queue].
 */
class PlayerConnection(private val queue: PlaybackQueue) {
    val state: StateFlow<PlayerState> get() = queue.state

    /** Plays a list queued in full (album, playlist, artist, search results); see [PlaybackQueue.playList]. */
    fun playList(songs: List<Song>, startIndex: Int, shuffle: Boolean? = null, key: String? = null) =
        queue.playList(songs, startIndex, shuffle, key)

    /** Plays from the library or a genre, fed in batches; see [PlaybackQueue.playLibrary]. */
    fun playLibrary(genre: String?, loaded: List<Song>, startIndex: Int, shuffle: Boolean? = null) =
        queue.playLibrary(genre, loaded, startIndex, shuffle)

    /** Random songs from everything (or a genre), topped up as you listen. */
    fun shuffleLibrary(genre: String?) = queue.shuffleLibrary(genre)

    /** Shuffle on/off; see [PlaybackQueue.setShuffle]. */
    fun setShuffle(enabled: Boolean, inOrderFrom: Int = 0) = queue.setShuffle(enabled, inOrderFrom)

    fun togglePlayPause() = queue.togglePlayPause()

    fun skipToNext() = queue.skipToNext()

    /** Back to the song that played before this one; see [PlaybackQueue.skipToPrevious]. */
    fun skipToPrevious() = queue.skipToPrevious(play = true)

    /** Jumps to [positionMs] in the current song. */
    fun seekTo(positionMs: Long) = queue.seekTo(positionMs.coerceAtLeast(0L))

    /** Stops playback, empties the queue and forgets the saved one (used when signing out). */
    fun stopAndClear() = queue.clear()

    /** Progress of the current song from 0 to 1, or 0 if unknown. */
    fun progress(): Float {
        val duration = durationMs()
        if (duration <= 0) return 0f
        return (positionMs().toFloat() / duration).coerceIn(0f, 1f)
    }

    /** The song playing now, in full. */
    fun currentSong(): Song? = queue.currentSong()

    fun positionMs(): Long = queue.positionMs()

    /** Length of the current song in milliseconds, or 0 if unknown. */
    fun durationMs(): Long = queue.durationMs()
}
