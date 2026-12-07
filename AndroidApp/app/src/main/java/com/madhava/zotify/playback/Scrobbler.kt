package com.madhava.zotify.playback

import android.os.SystemClock
import android.util.Log
import androidx.media3.common.MediaItem
import androidx.media3.common.Player
import com.madhava.zotify.data.AppErrorException
import com.madhava.zotify.data.MusicRepository
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/**
 * Tells Navidrome what you listen to ("scrobbling"). When a song starts playing it's sent as
 * "playing now"; once you've listened to 30 seconds of it, it counts as a play (play counts,
 * "Most played", "Recently played"). Only time actually spent listening counts, so skipping
 * ahead or skipping the song early doesn't.
 */
class Scrobbler(private val player: Player, private val repository: MusicRepository) : Player.Listener {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)

    /** The play being tracked (a song played twice in a row is two plays). */
    private var songId: String? = null
    private var startedAtMs = 0L
    private var listenedMs = 0L
    /** When listening last (re)started, by the uptime clock; 0 while not playing. */
    private var listeningSince = 0L
    private var sentNowPlaying = false
    private var counted = false
    private var timer: Job? = null

    fun start() {
        player.addListener(this)
        begin(player.currentMediaItem)
        if (player.isPlaying) resume()
    }

    fun release() {
        player.removeListener(this)
        scope.cancel()
    }

    override fun onMediaItemTransition(mediaItem: MediaItem?, reason: Int) {
        pause()
        begin(mediaItem)
        if (player.isPlaying) resume()
    }

    override fun onIsPlayingChanged(isPlaying: Boolean) {
        if (isPlaying) resume() else pause()
    }

    private fun begin(item: MediaItem?) {
        timer?.cancel()
        songId = item?.mediaId
        startedAtMs = 0L
        listenedMs = 0L
        listeningSince = 0L
        sentNowPlaying = false
        counted = false
    }

    private fun resume() {
        val id = songId ?: return
        if (counted || listeningSince != 0L) return
        listeningSince = SystemClock.elapsedRealtime()
        if (!sentNowPlaying) {
            sentNowPlaying = true
            startedAtMs = System.currentTimeMillis()
            send(id, submission = false)
        }
        val left = (playThresholdMs() - listenedMs).coerceAtLeast(0L)
        timer?.cancel()
        timer = scope.launch {
            delay(left)
            if (songId == id && !counted) {
                counted = true
                send(id, submission = true)
            }
        }
    }

    private fun pause() {
        timer?.cancel()
        if (listeningSince != 0L) {
            listenedMs += SystemClock.elapsedRealtime() - listeningSince
            listeningSince = 0L
        }
    }

    /** 30 seconds (or, for a song shorter than that, most of it). */
    private fun playThresholdMs(): Long {
        val length = player.duration.takeIf { it > 0 } ?: player.mediaMetadata.durationMs ?: 0L
        return if (length in 1 until PLAY_THRESHOLD_MS) length * 3 / 4 else PLAY_THRESHOLD_MS
    }

    private fun send(id: String, submission: Boolean) {
        val startedAt = startedAtMs
        scope.launch {
            try {
                repository.scrobble(id, submission, startedAt)
                Log.d(TAG, "Reported ${if (submission) "play" else "now playing"}: $id")
            } catch (e: AppErrorException) {
                // Not worth bothering you about (e.g. Tailscale was off); the song still plays.
                Log.w(TAG, "Couldn't report ${if (submission) "play" else "now playing"}: ${e.error.title}")
            }
        }
    }

    private companion object {
        const val TAG = "Scrobbler"
        const val PLAY_THRESHOLD_MS = 30_000L
    }
}
