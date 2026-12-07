package com.madhava.zotify.playback

import com.sun.jna.Library
import com.sun.jna.Memory
import com.sun.jna.Native
import com.sun.jna.Pointer
import java.util.Locale
import java.util.concurrent.ConcurrentHashMap

/** The parts of libmpv's C API (mpv/client.h) that Zotify uses. */
@Suppress("FunctionName")
internal interface LibMpv : Library {
    fun mpv_create(): Pointer?
    fun mpv_initialize(ctx: Pointer): Int
    fun mpv_set_option_string(ctx: Pointer, name: String, data: String): Int
    fun mpv_command(ctx: Pointer, args: Array<String?>): Int
    fun mpv_set_property_string(ctx: Pointer, name: String, data: String): Int
    fun mpv_get_property(ctx: Pointer, name: String, format: Int, data: Pointer): Int
    fun mpv_observe_property(ctx: Pointer, userdata: Long, name: String, format: Int): Int
    fun mpv_wait_event(ctx: Pointer, timeout: Double): Pointer
    fun mpv_wakeup(ctx: Pointer)
    fun mpv_terminate_destroy(ctx: Pointer)
    fun mpv_error_string(error: Int): String
}

/** libc: the one setting libmpv insists on, and handing freed memory back. */
@Suppress("FunctionName")
internal interface LibC : Library {
    fun setlocale(category: Int, locale: String): Pointer?
    fun malloc_trim(pad: Long): Int
    fun _exit(status: Int)

    companion object {
        val instance: LibC by lazy { Native.load("c", LibC::class.java) }
    }
}

/**
 * Plays audio through libmpv (the mpv player as a library): it streams, decodes and sends
 * sound to PipeWire, where it shows up as "Zotify". Holds the song playing now and the next
 * one, lined up so mpv opens it ahead of time and it follows without a gap. The queue itself
 * lives in [PlaybackQueue].
 *
 * Call everything from the main thread. Events arrive through [listener], on the main thread
 * too ([post]). mpv is started on first use, so nothing runs until something plays.
 */
class AudioEngine(
    /** Runs a callback on the main thread. */
    private val post: (() -> Unit) -> Unit,
    /** Fixed volume (0–100) for silent testing; null leaves mpv at full volume (use the system's). */
    private val testVolume: Int?,
) {
    interface Listener {
        /** The song with [key] started (it was loaded, or the lined-up song followed on). */
        fun onStarted(key: Long, followedOn: Boolean)

        /** The current song is ready; its length is known. */
        fun onLoaded(durationMs: Long)

        /** The song with [key] couldn't be played ([reason] is mpv's). */
        fun onFailed(key: Long, reason: String)

        /** The last song ended with nothing lined up after it. */
        fun onIdle()

        fun onPausedChanged(paused: Boolean)

        /** Waiting for data (the server's drive waking up, a slow connection). */
        fun onBufferingChanged(buffering: Boolean)

        /** A seek finished, or playback (re)started: the position jumped. */
        fun onPositionJumped()
    }

    var listener: Listener? = null

    private val mpv: LibMpv by lazy { Native.load("mpv", LibMpv::class.java) }
    private var handle: Pointer? = null
    private var eventThread: Thread? = null

    /** mpv's playlist entry ids → queue keys. Written on the main thread, read on mpv's. */
    private val keys = ConcurrentHashMap<Long, Long>()

    /** Queue key of the song loaded now, and of the one lined up after it. */
    var currentKey: Long = NONE
        private set
    var nextKey: Long = NONE
        private set

    /** mpv's playlist entry ids of those two (mpv's playlist holds nothing else that matters). */
    private var currentEntry: Long = NONE
    private var nextEntry: Long = NONE

    /**
     * Loads [url] as the current song (for queue item [key]) from [startMs]. Plays it if [play].
     * False if mpv couldn't be started at all.
     */
    fun load(key: Long, url: String, startMs: Long, play: Boolean): Boolean {
        val ctx = try {
            start()
        } catch (e: Throwable) {
            System.err.println("Couldn't start libmpv: $e")
            return false
        }
        mpv.mpv_set_property_string(ctx, "pause", if (play) "no" else "yes")
        val start = String.format(Locale.ROOT, "start=%.3f", startMs.coerceAtLeast(0L) / 1000.0)
        command(ctx, "loadfile", url, "replace", "-1", start)
        currentKey = key
        nextKey = NONE
        nextEntry = NONE
        currentEntry = entryId(ctx, 0) ?: NONE
        if (currentEntry != NONE) keys[currentEntry] = key
        return true
    }

    /** Lines up [url] (queue item [key]) to follow the current song. Replaces anything lined up before. */
    fun lineUp(key: Long, url: String) {
        val ctx = handle ?: return
        if (currentKey == NONE || key == nextKey) return
        // mpv has just moved on to the song lined up before: its start (coming as an event)
        // lines up the next one.
        if (movedOn(ctx)) return
        trimToCurrent(ctx)
        command(ctx, "loadfile", url, "append")
        nextKey = key
        val count = getLong(ctx, "playlist-count") ?: return
        nextEntry = entryId(ctx, (count - 1).toInt()) ?: NONE
        if (nextEntry != NONE) keys[nextEntry] = key
    }

    /** Nothing follows the current song. */
    fun clearLineUp() {
        val ctx = handle ?: return
        if (nextKey == NONE || movedOn(ctx)) return
        trimToCurrent(ctx)
        nextKey = NONE
        nextEntry = NONE
    }

    /** Moves on to the lined-up song now (its start arrives as [Listener.onStarted]). */
    fun playLinedUp(): Boolean {
        val ctx = handle ?: return false
        if (nextKey == NONE) return false
        command(ctx, "playlist-next", "force")
        return true
    }

    fun setPaused(paused: Boolean) {
        val ctx = handle ?: return
        mpv.mpv_set_property_string(ctx, "pause", if (paused) "yes" else "no")
    }

    fun seekTo(positionMs: Long) {
        val ctx = handle ?: return
        command(ctx, "seek", String.format(Locale.ROOT, "%.3f", positionMs.coerceAtLeast(0L) / 1000.0), "absolute+exact")
    }

    /** Where the current song is, in ms (null if nothing is loaded). */
    fun positionMs(): Long? {
        val ctx = handle ?: return null
        return getDouble(ctx, "time-pos")?.let { (it * 1000).toLong() }
    }

    /** Stops and unloads everything (mpv itself keeps running, idle). */
    fun stop() {
        val ctx = handle ?: return
        command(ctx, "stop")
        currentKey = NONE
        nextKey = NONE
        currentEntry = NONE
        nextEntry = NONE
        keys.clear()
    }

    /** Shuts mpv down (Zotify is quitting). Waits at most a couple of seconds. */
    fun release() {
        val ctx = handle ?: return
        handle = null
        // mpv stops, its event thread sees that and ends; only then is the handle destroyed
        // (destroying it while that thread still waits on it would hang).
        command(ctx, "quit")
        eventThread?.join(2_000)
        if (eventThread?.isAlive == true) return
        val destroy = Thread({ mpv.mpv_terminate_destroy(ctx) }, "mpv-destroy").apply {
            isDaemon = true
            start()
        }
        destroy.join(2_000)
    }

    private fun start(): Pointer {
        handle?.let { return it }
        // libmpv only works with C number formatting (a decimal point, whatever your language).
        LibC.instance.setlocale(LC_NUMERIC, "C")
        val ctx = mpv.mpv_create() ?: error("libmpv couldn't start")
        val options = linkedMapOf(
            // Ignore your own mpv settings and scripts: Zotify only plays audio, its own way.
            "config" to "no",
            "load-scripts" to "no",
            "ytdl" to "no",
            "terminal" to "no",
            "input-default-bindings" to "no",
            "vid" to "no",
            "audio-display" to "no",
            "cover-art-auto" to "no",
            "sub-auto" to "no",
            "idle" to "yes",
            "audio-client-name" to "Zotify",
            // The server's drive may need several seconds to wake up.
            "network-timeout" to "45",
            // Open the next song before this one ends, and join them without a gap.
            "prefetch-playlist" to "yes",
            "gapless-audio" to "weak",
            // Keep the whole song in memory once loaded, so seeking back never fetches it again.
            "cache" to "yes",
            "demuxer-max-bytes" to "40MiB",
            "demuxer-max-back-bytes" to "40MiB",
            "hr-seek" to "yes",
            "volume" to (testVolume ?: 100).toString(),
            "volume-max" to "100",
        )
        for ((name, value) in options) mpv.mpv_set_option_string(ctx, name, value)
        check(mpv.mpv_initialize(ctx) >= 0) { "libmpv couldn't start" }
        mpv.mpv_observe_property(ctx, OBSERVE_PAUSE, "pause", FORMAT_FLAG)
        mpv.mpv_observe_property(ctx, OBSERVE_BUFFERING, "paused-for-cache", FORMAT_FLAG)
        mpv.mpv_observe_property(ctx, OBSERVE_IDLE, "idle-active", FORMAT_FLAG)
        handle = ctx
        eventThread = Thread({ readEvents(ctx) }, "mpv-events").apply {
            isDaemon = true
            start()
        }
        return ctx
    }

    /** mpv's events, read on their own thread (it sleeps in mpv until something happens). */
    private fun readEvents(ctx: Pointer) {
        // mpv reports "idle" once at the start too, and after every stop (Zotify stopping it to
        // load another song: by the time that idle reaches the main thread, the new song may
        // already be loading). Only idle after a song played to its end means the music ran out.
        var fileStarted = false
        var endedNaturally = false
        while (true) {
            val event = mpv.mpv_wait_event(ctx, -1.0)
            val id = event.getInt(0)
            val data = event.getPointer(16)
            when (id) {
                EVENT_SHUTDOWN -> return
                EVENT_START_FILE -> {
                    fileStarted = true
                    val key = keys[data.getLong(0)] ?: continue
                    post.invoke { onStarted(key) }
                }
                EVENT_FILE_LOADED -> {
                    val duration = getDouble(ctx, "duration")?.let { (it * 1000).toLong() } ?: 0L
                    post.invoke { listener?.onLoaded(duration) }
                }
                EVENT_END_FILE -> {
                    val reason = data.getInt(0)
                    endedNaturally = reason == END_REASON_EOF
                    if (reason == END_REASON_ERROR) {
                        val error = mpv.mpv_error_string(data.getInt(4))
                        val key = keys[data.getLong(8)] ?: continue
                        post.invoke { listener?.onFailed(key, error) }
                    }
                }
                EVENT_PLAYBACK_RESTART -> post.invoke { listener?.onPositionJumped() }
                EVENT_PROPERTY_CHANGE -> {
                    val format = data.getInt(8)
                    val value = data.getPointer(16)
                    if (format != FORMAT_FLAG || value == null) continue
                    val on = value.getInt(0) != 0
                    when (event.getLong(8)) {
                        OBSERVE_PAUSE -> post.invoke { listener?.onPausedChanged(on) }
                        OBSERVE_BUFFERING -> post.invoke { listener?.onBufferingChanged(on) }
                        OBSERVE_IDLE -> if (on && fileStarted) {
                            fileStarted = false
                            if (endedNaturally) post.invoke { onIdle() }
                        }
                    }
                }
            }
        }
    }

    private fun onStarted(key: Long) {
        val followedOn = key == nextKey
        if (followedOn) {
            currentKey = key
            currentEntry = nextEntry
            nextKey = NONE
            nextEntry = NONE
        }
        listener?.onStarted(key, followedOn)
    }

    private fun onIdle() {
        if (currentKey == NONE) return
        currentKey = NONE
        nextKey = NONE
        currentEntry = NONE
        nextEntry = NONE
        listener?.onIdle()
    }

    /**
     * Removes every playlist entry but the current song's (songs already played, a song lined
     * up before). Goes by entry id: right after loading, mpv may not count the new song as
     * playing yet.
     */
    private fun trimToCurrent(ctx: Pointer) {
        val count = getLong(ctx, "playlist-count")?.toInt() ?: return
        val playing = playingEntry(ctx)
        for (index in count - 1 downTo 0) {
            val id = entryId(ctx, index) ?: continue
            if (id != currentEntry && id != playing) {
                command(ctx, "playlist-remove", index.toString())
                keys.remove(id)
            }
        }
    }

    private fun entryId(ctx: Pointer, index: Int): Long? = getLong(ctx, "playlist/$index/id")

    /** The entry mpv is playing (or opening) right now, if any. */
    private fun playingEntry(ctx: Pointer): Long? =
        getLong(ctx, "playlist-playing-pos")?.takeIf { it >= 0 }?.let { entryId(ctx, it.toInt()) }

    /** mpv already plays the lined-up song, and its start hasn't reached the main thread yet. */
    private fun movedOn(ctx: Pointer): Boolean = nextEntry != NONE && playingEntry(ctx) == nextEntry

    private fun command(ctx: Pointer, vararg args: String) {
        val result = mpv.mpv_command(ctx, arrayOf(*args, null))
        if (result < 0) System.err.println("mpv ${args.first()}: ${mpv.mpv_error_string(result)}")
    }

    private fun getLong(ctx: Pointer, name: String): Long? {
        val memory = Memory(8)
        return if (mpv.mpv_get_property(ctx, name, FORMAT_INT64, memory) >= 0) memory.getLong(0) else null
    }

    private fun getDouble(ctx: Pointer, name: String): Double? {
        val memory = Memory(8)
        return if (mpv.mpv_get_property(ctx, name, FORMAT_DOUBLE, memory) >= 0) memory.getDouble(0) else null
    }

    companion object {
        const val NONE = Long.MIN_VALUE

        private const val LC_NUMERIC = 1

        private const val FORMAT_FLAG = 3
        private const val FORMAT_INT64 = 4
        private const val FORMAT_DOUBLE = 5

        private const val EVENT_SHUTDOWN = 1
        private const val EVENT_START_FILE = 6
        private const val EVENT_END_FILE = 7
        private const val EVENT_FILE_LOADED = 8
        private const val EVENT_PLAYBACK_RESTART = 21
        private const val EVENT_PROPERTY_CHANGE = 22

        private const val END_REASON_EOF = 0
        private const val END_REASON_ERROR = 4

        private const val OBSERVE_PAUSE = 1L
        private const val OBSERVE_BUFFERING = 2L
        private const val OBSERVE_IDLE = 3L
    }
}
