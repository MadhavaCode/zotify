package com.madhava.zotify.playback

import android.content.ComponentName
import android.content.Context
import androidx.core.content.ContextCompat
import androidx.media3.common.C
import androidx.media3.common.Player
import androidx.media3.session.MediaController
import androidx.media3.session.SessionToken
import com.google.common.util.concurrent.ListenableFuture
import com.madhava.zotify.data.AppError
import com.madhava.zotify.data.Song
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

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
    /** Audio is actually coming out. Drives the "now playing" animation. */
    val isPlaying: Boolean = false,
    val isBuffering: Boolean = false,
    val hasNext: Boolean = false,
    /** Next picks a random song from the queue (see SecureShuffleOrder). */
    val shuffle: Boolean = false,
    val error: AppError? = null,
    /** Covers of the songs next and previous would play, so their colors can be ready in advance. */
    val nextCoverArtId: String? = null,
    val previousCoverArtId: String? = null,
)

/**
 * The app's side of playback: a MediaController connected to [PlaybackService].
 * Connect while the UI is visible; actions sent before the connection is ready are queued.
 */
class PlayerConnection(private val context: Context, private val queue: PlaybackQueue) {
    private val _state = MutableStateFlow(PlayerState())
    val state: StateFlow<PlayerState> = _state.asStateFlow()

    private var future: ListenableFuture<MediaController>? = null
    private var controller: MediaController? = null
    private val pending = mutableListOf<(MediaController) -> Unit>()

    private val listener = object : Player.Listener {
        override fun onEvents(player: Player, events: Player.Events) = sync(player)
    }

    fun connect() {
        if (future != null) return
        val token = SessionToken(context, ComponentName(context, PlaybackService::class.java))
        val newFuture = MediaController.Builder(context, token)
            .setListener(object : MediaController.Listener {
                // The service went away (stopped or crashed): forget this controller so the
                // next action reconnects instead of being silently ignored.
                override fun onDisconnected(controller: MediaController) {
                    if (this@PlayerConnection.controller !== controller) return
                    disconnect()
                    _state.value = PlayerState()
                }
            })
            .buildAsync()
        future = newFuture
        newFuture.addListener({
            if (future !== newFuture) return@addListener // disconnected meanwhile
            val connected = runCatching { newFuture.get() }.getOrNull() ?: run {
                future = null
                pending.clear()
                return@addListener
            }
            controller = connected
            connected.addListener(listener)
            sync(connected)
            pending.forEach { it(connected) }
            pending.clear()
        }, ContextCompat.getMainExecutor(context))
    }

    fun disconnect() {
        controller?.removeListener(listener)
        controller = null
        future?.let(MediaController::releaseFuture)
        future = null
    }

    // Queue changes go to the PlaybackQueue once the service (and its player) is up.

    /** Plays a list queued in full (album, playlist, artist, search results); see [PlaybackQueue.playList]. */
    fun playList(songs: List<Song>, startIndex: Int, shuffle: Boolean? = null, key: String? = null) =
        withController { queue.playList(songs, startIndex, shuffle, key) }

    /** Plays from the library or a genre, fed in batches; see [PlaybackQueue.playLibrary]. */
    fun playLibrary(genre: String?, loaded: List<Song>, startIndex: Int, shuffle: Boolean? = null) =
        withController { queue.playLibrary(genre, loaded, startIndex, shuffle) }

    /** Random songs from everything (or a genre), topped up as you listen. */
    fun shuffleLibrary(genre: String?) = withController { queue.shuffleLibrary(genre) }

    /** Shuffle on/off; see [PlaybackQueue.setShuffle]. */
    fun setShuffle(enabled: Boolean, inOrderFrom: Int = 0) = withController { queue.setShuffle(enabled, inOrderFrom) }

    fun togglePlayPause() = withController { player ->
        when {
            // After an error (e.g. Tailscale was off), pressing play retries.
            player.playerError != null || player.playbackState == Player.STATE_IDLE -> {
                player.prepare()
                player.play()
            }
            player.playbackState == Player.STATE_ENDED -> {
                player.seekTo(0, 0L)
                player.play()
            }
            player.playWhenReady -> player.pause()
            else -> player.play()
        }
    }

    fun skipToNext() = withController { player ->
        if (player.hasNextMediaItem()) {
            player.seekToNextMediaItem()
            // Another device plays: it skips there, and this one stays quiet.
            if (queue.otherDevicePlays()) return@withController
            if (player.playerError != null || player.playbackState == Player.STATE_IDLE) player.prepare()
            player.play()
        }
    }

    /** Back to the song that played before this one; see [PlaybackQueue.skipToPrevious]. */
    fun skipToPrevious() = withController { queue.skipToPrevious(play = true) }

    /** Jumps to [positionMs] in the current song. */
    fun seekTo(positionMs: Long) = withController { player -> player.seekTo(positionMs.coerceAtLeast(0L)) }

    /** Stops playback, empties the queue and forgets the saved one (used when signing out). */
    fun stopAndClear() = queue.clear()

    /** Progress of the current song from 0 to 1, or 0 if unknown. */
    fun progress(): Float {
        val duration = durationMs()
        if (duration <= 0) return 0f
        return (positionMs().toFloat() / duration).coerceIn(0f, 1f)
    }

    /** Where the current song is, in milliseconds. */
    /** The song playing now, in full (for downloading it from the player). */
    fun currentSong(): Song? = controller?.currentMediaItem?.toSong()

    fun positionMs(): Long = controller?.currentPosition?.coerceAtLeast(0L) ?: 0L

    /** Length of the current song in milliseconds, or 0 if unknown. */
    fun durationMs(): Long {
        val player = controller ?: return 0L
        // Before the song is loaded (e.g. a restored queue), fall back to the length from its tags.
        return player.duration.takeIf { it > 0 } ?: player.mediaMetadata.durationMs ?: 0L
    }

    private fun withController(action: (MediaController) -> Unit) {
        val current = controller
        if (current != null) {
            action(current)
        } else {
            pending += action
            connect()
        }
    }

    private fun sync(player: Player) {
        val item = player.currentMediaItem
        val metadata = player.mediaMetadata
        _state.value = PlayerState(
            nowPlaying = item?.let {
                NowPlaying(
                    songId = it.mediaId,
                    title = metadata.title?.toString().orEmpty(),
                    artist = metadata.artist?.toString().orEmpty(),
                    coverArtId = metadata.coverArtId ?: it.mediaMetadata.coverArtId,
                )
            },
            playWhenReady = player.playWhenReady,
            isPlaying = player.isPlaying,
            isBuffering = player.playbackState == Player.STATE_BUFFERING,
            hasNext = player.hasNextMediaItem(),
            shuffle = player.shuffleModeEnabled,
            error = player.playerError?.toPlayerError(),
            nextCoverArtId = player.nextMediaItemIndex.takeIf { it != C.INDEX_UNSET }
                ?.let { player.getMediaItemAt(it).mediaMetadata.coverArtId },
            previousCoverArtId = queue.previousSong()?.mediaMetadata?.coverArtId,
        )
    }
}
