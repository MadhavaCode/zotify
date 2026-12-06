package com.madhava.zotify.widget

import android.appwidget.AppWidgetManager
import android.content.ComponentName
import android.content.Context
import android.graphics.Bitmap
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.util.Log
import android.util.LruCache
import android.widget.RemoteViews
import androidx.compose.ui.graphics.toArgb
import androidx.media3.common.Player
import coil3.imageLoader
import coil3.request.ImageRequest
import coil3.request.SuccessResult
import coil3.request.allowHardware
import coil3.toBitmap
import com.madhava.zotify.data.CoverSize
import com.madhava.zotify.data.SessionState
import com.madhava.zotify.data.SessionStore
import com.madhava.zotify.data.Song
import com.madhava.zotify.data.SubsonicUrls
import com.madhava.zotify.playback.PlaybackQueue
import com.madhava.zotify.playback.QueueStore
import com.madhava.zotify.playback.toSong
import com.madhava.zotify.ui.components.accentFrom
import com.madhava.zotify.ui.theme.ZColors
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull

/**
 * Keeps the home-screen widget showing what's playing. Runs on the main thread.
 *
 * While the playback service runs, it follows the player ([attach]). Without it (the app was
 * closed, or the phone restarted), the widgets show the song you'd pick up from, paused.
 *
 * Changes animate (see [WidgetViews]): a new song's cover develops as a glint sweeps the card;
 * play/pause morphs. Once they're over, the widget is sent once more, still.
 */
class PlayerWidgets(
    private val context: Context,
    private val queueStore: QueueStore,
    private val session: SessionStore,
    private val queue: PlaybackQueue,
) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val manager = AppWidgetManager.getInstance(context)
    private val handler = Handler(Looper.getMainLooper())

    private var player: Player? = null

    /** The song shown with no player: the last one played, or the saved queue's (once read). */
    private var idleSong: Song? = null
    private var idleSongKnown = false

    /** What the widgets show now. */
    private var shown: WidgetLook? = null
    /**
     * The next update sends the whole widget (it was just added, or the launcher asked again).
     * Otherwise, after the app restarts, the widget still shows what it showed before: the song
     * you'd pick up from, which is what [startLook] gives.
     */
    private var needsFull = false

    private var updateJob: Job? = null
    private var bufferingSince = 0L

    private val arts = LruCache<String, WidgetArt>(6)
    private val artLoads = mutableMapOf<String, Deferred<WidgetArt?>>()
    private val artFailedAt = mutableMapOf<String, Long>()
    private val coverPx = (COVER_DP * context.resources.displayMetrics.density).toInt()

    private val listener = object : Player.Listener {
        override fun onEvents(player: Player, events: Player.Events) {
            if (!events.containsAny(*WATCHED_EVENTS)) return
            val buffering = player.playWhenReady && player.playbackState == Player.STATE_BUFFERING
            if (buffering && bufferingSince == 0L) {
                bufferingSince = SystemClock.uptimeMillis()
                // Only a slow load shows the spinner (a quick one would just flicker).
                handler.postDelayed(updateRunnable, SPINNER_AFTER_MS)
            } else if (!buffering) {
                bufferingSince = 0L
            }
            update()
        }
    }

    private val updateRunnable = Runnable { update() }
    private val settleRunnable = Runnable { settle() }

    init {
        // Signing in or out changes what the widgets offer (and signing out empties the queue).
        scope.launch {
            session.state.collect {
                idleSongKnown = false
                update()
            }
        }
    }

    /** Called by the playback service once its player is ready. */
    fun attach(player: Player) {
        this.player = player
        player.addListener(listener)
        update()
        // The saved queue comes back a moment later; if there's none, the player stays empty.
        queue.whenRestored { update() }
    }

    /** Called by the playback service before it releases its player: keep showing its song, paused. */
    fun detach() {
        val player = player ?: return
        idleSong = player.currentMediaItem?.toSong()
        idleSongKnown = true
        player.removeListener(listener)
        this.player = null
        bufferingSince = 0L
        handler.removeCallbacks(updateRunnable)
        update()
    }

    /** A widget was added (or the launcher asked again): draw them all in full. [done] runs after. */
    fun refresh(done: () -> Unit) {
        needsFull = true
        update()
        val job = updateJob
        if (job == null) done() else job.invokeOnCompletion { handler.post(done) }
    }

    private fun update() {
        updateJob?.cancel()
        updateJob = null
        if (!hasWidgets()) {
            // Nothing on the home screen. A widget added later asks for a full update.
            shown = null
            needsFull = true
            return
        }
        updateJob = scope.launch {
            val look = currentLook()
            show(look, from = if (needsFull) null else shown ?: startLook(look.signedIn))
        }
    }

    /** What the widget shows when the app starts: the song you'd pick up from, paused. */
    private suspend fun startLook(signedIn: Boolean): WidgetLook {
        val song = idleSong()
        return WidgetLook(song, signedIn, playing = false, moving = false, loading = false, art = song?.let { art(it) } ?: NO_COVER)
    }

    private suspend fun currentLook(): WidgetLook {
        val signedIn = session.state.first { it !is SessionState.Loading } is SessionState.LoggedIn
        val player = player
        val song = when {
            player == null -> idleSong()
            player.mediaItemCount > 0 -> player.currentMediaItem?.toSong()
            // The service just started: the saved queue is on its way.
            queue.isRestoring -> idleSong()
            else -> null
        }
        val playing = player != null && player.playWhenReady && player.playerError == null
        val loading = playing && bufferingSince != 0L &&
            SystemClock.uptimeMillis() - bufferingSince >= SPINNER_AFTER_MS
        return WidgetLook(
            song = song,
            signedIn = signedIn,
            playing = playing,
            moving = player?.isPlaying == true,
            loading = loading,
            art = song?.let { art(it) } ?: NO_COVER,
        )
    }

    /** Sends [look], animating what changed since [from] (what the widget shows; null: unknown). */
    private fun show(look: WidgetLook, from: WidgetLook?) {
        if (from == null) {
            settle(look)
            needsFull = false
        } else if (look != from) {
            val start = buildSet {
                if (look.song != null && look.song.id != from.song?.id) add(WidgetMotion.NewSong)
                if (look.playing != from.playing) add(WidgetMotion.PlayPause)
            }
            if (start.isEmpty() && handler.hasCallbacks(settleRunnable)) {
                // An animation is playing, and any update would start it over (the launcher
                // rebuilds the widget): this waits for the still update that follows it.
                shown = look
                return
            }
            push(WidgetViews.build(context, look, start))
            if (start.isNotEmpty()) {
                handler.removeCallbacks(settleRunnable)
                handler.postDelayed(settleRunnable, SETTLE_MS)
            }
        }
        shown = look
    }

    /** Sends [look] still, with no animation showing (what the launcher redraws from later). */
    private fun settle(look: WidgetLook? = shown) {
        look ?: return
        handler.removeCallbacks(settleRunnable)
        push(WidgetViews.build(context, look))
    }

    /** Always the whole widget: partial updates pile up in the launcher, which replays them all each time. */
    private fun push(views: RemoteViews) {
        val ids = widgetIds()
        if (ids.isEmpty()) return
        try {
            manager.updateAppWidget(ids, views)
        } catch (e: RuntimeException) {
            Log.w(TAG, "Couldn't update the widget", e)
        }
    }

    private fun widgetIds(): IntArray = manager.getAppWidgetIds(ComponentName(context, PlayerWidgetSmall::class.java))

    private fun hasWidgets(): Boolean = widgetIds().isNotEmpty()

    private suspend fun idleSong(): Song? {
        if (!idleSongKnown) {
            idleSong = savedSong()
            idleSongKnown = true
        }
        return idleSong
    }

    /** The song the saved queue would resume at (the same one the player restores). */
    private suspend fun savedSong(): Song? {
        val (saved, position) = queueStore.load() ?: return null
        val atIndex = position?.let { p -> saved.songs.getOrNull(p.index)?.takeIf { it.id == p.songId } }
        return atIndex
            ?: position?.let { p -> saved.songs.firstOrNull { it.id == p.songId } }
            ?: saved.songs.firstOrNull()
    }

    /**
     * The song's cover and accent. A new song waits a moment for its cover, so the two change
     * together; if it takes longer, the song shows with a placeholder and the cover fades in
     * when it arrives.
     */
    private suspend fun art(song: Song): WidgetArt {
        val id = song.coverArtId ?: return NO_COVER
        arts.get(id)?.let { return it }
        val failedAt = artFailedAt[id]
        if (failedAt != null && SystemClock.uptimeMillis() - failedAt < RETRY_COVER_MS) return NO_COVER
        val load = artLoads.getOrPut(id) {
            scope.async {
                val art = try {
                    loadArt(id)
                } catch (e: Exception) {
                    if (e is kotlinx.coroutines.CancellationException) throw e
                    null
                }
                artLoads.remove(id)
                if (art != null) arts.put(id, art) else artFailedAt[id] = SystemClock.uptimeMillis()
                art
            }.also { it.invokeOnCompletion { handler.post(updateRunnable) } }
        }
        return withTimeoutOrNull(WAIT_FOR_COVER_MS) { load.await() } ?: NO_COVER
    }

    private suspend fun loadArt(coverArtId: String): WidgetArt? {
        val request = ImageRequest.Builder(context)
            .data(SubsonicUrls.coverArt(coverArtId, CoverSize.LARGE))
            .size(coverPx)
            .allowHardware(false)
            .build()
        val result = context.imageLoader.execute(request) as? SuccessResult ?: return null
        val cover = result.image.toBitmap()
        val accent = withContext(Dispatchers.Default) {
            accentFrom(Bitmap.createScaledBitmap(cover, ACCENT_SAMPLE_PX, ACCENT_SAMPLE_PX, true)).toArgb()
        }
        return WidgetArt(cover, accent)
    }

    private companion object {
        const val TAG = "PlayerWidgets"
        /** Covers are loaded a little bigger than shown (56 dp), so they stay sharp. */
        const val COVER_DP = 96
        const val ACCENT_SAMPLE_PX = 48
        const val WAIT_FOR_COVER_MS = 1_500L
        const val RETRY_COVER_MS = 30_000L
        const val SPINNER_AFTER_MS = 400L
        /** Longer than every widget animation (the glint is the longest). */
        const val SETTLE_MS = 1_300L
        val NO_COVER = WidgetArt(null, ZColors.DefaultAccent.toArgb())
        val WATCHED_EVENTS = intArrayOf(
            Player.EVENT_MEDIA_ITEM_TRANSITION,
            Player.EVENT_TIMELINE_CHANGED,
            Player.EVENT_PLAY_WHEN_READY_CHANGED,
            Player.EVENT_IS_PLAYING_CHANGED,
            Player.EVENT_PLAYBACK_STATE_CHANGED,
            Player.EVENT_MEDIA_METADATA_CHANGED,
            Player.EVENT_PLAYER_ERROR,
        )
    }
}
