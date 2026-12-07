package com.madhava.zotify.playback

import com.madhava.zotify.data.AppErrorException
import com.madhava.zotify.data.MusicRepository
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/**
 * Tells Navidrome what you listen to ("scrobbling"): once you've listened to 30 seconds of a
 * song, it counts as a play (play counts,
 * "Most played", "Recently played"). Only time actually spent listening counts, so skipping
 * ahead or skipping the song early doesn't. (The phone's rules; [PlaybackQueue] calls in.)
 */
class Scrobbler(private val repository: MusicRepository, private val scope: CoroutineScope) {
    /** The play being tracked (a song played twice in a row is two plays). */
    private var songId: String? = null
    private var lengthMs = 0L
    private var startedAtMs = 0L
    private var listenedMs = 0L
    /** When listening last (re)started (ms, monotonic); 0 while not playing. */
    private var listeningSince = 0L
    private var sentNowPlaying = false
    private var counted = false
    private var playing = false
    private var timer: Job? = null

    /** A new play of [songId] (null: nothing) begins; [lengthMs] is the song's length. */
    fun songChanged(songId: String?, lengthMs: Long) {
        pause()
        timer?.cancel()
        this.songId = songId
        this.lengthMs = lengthMs
        startedAtMs = 0L
        listenedMs = 0L
        listeningSince = 0L
        sentNowPlaying = false
        counted = false
        if (playing) resume()
    }

    /** Audio started or stopped coming out. */
    fun playingChanged(isPlaying: Boolean) {
        playing = isPlaying
        if (isPlaying) resume() else pause()
    }

    private fun resume() {
        val id = songId ?: return
        if (counted || listeningSince != 0L) return
        listeningSince = now()
        if (!sentNowPlaying) {
            // "Playing now" itself (with play/pause and position) is reported by QueueSync.
            sentNowPlaying = true
            startedAtMs = System.currentTimeMillis()
        }
        val left = (playThresholdMs() - listenedMs).coerceAtLeast(0L)
        timer?.cancel()
        timer = scope.launch {
            delay(left)
            if (songId == id && !counted) {
                counted = true
                countPlay(id)
            }
        }
    }

    private fun pause() {
        timer?.cancel()
        if (listeningSince != 0L) {
            listenedMs += now() - listeningSince
            listeningSince = 0L
        }
    }

    /** 30 seconds (or, for a song shorter than that, most of it). */
    private fun playThresholdMs(): Long =
        if (lengthMs in 1 until PLAY_THRESHOLD_MS) lengthMs * 3 / 4 else PLAY_THRESHOLD_MS

    private fun countPlay(id: String) {
        val startedAt = startedAtMs
        scope.launch {
            try {
                repository.scrobble(id, submission = true, startedAtMs = startedAt)
            } catch (e: AppErrorException) {
                // Not worth bothering you about (e.g. Tailscale was off); the song still plays.
                System.err.println("Couldn't report a play: ${e.error.title}")
            }
        }
    }

    private fun now() = System.nanoTime() / 1_000_000 + 1

    private companion object {
        const val PLAY_THRESHOLD_MS = 30_000L
    }
}
