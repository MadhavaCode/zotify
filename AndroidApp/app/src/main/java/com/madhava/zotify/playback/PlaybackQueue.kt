package com.madhava.zotify.playback

import android.util.Log
import androidx.annotation.OptIn
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.Timeline
import androidx.media3.common.util.UnstableApi
import androidx.media3.exoplayer.ExoPlayer
import com.madhava.zotify.data.AppError
import com.madhava.zotify.data.AppErrorException
import com.madhava.zotify.data.MusicRepository
import com.madhava.zotify.data.Song
import com.madhava.zotify.data.isNoConnection
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

/** Where the queue's songs come from, so more can be added as you listen. */
@Serializable
sealed interface QueueSource {
    /**
     * A list that's in the queue in full: an album, playlist, artist or search results.
     * [key] says which one (e.g. "playlist:<id>"), so its page can show when it's playing.
     */
    @Serializable
    @SerialName("list")
    data class WholeList(val key: String? = null) : QueueSource

    /**
     * The whole library ([genre] null) or one genre. Too big to queue at once (it can be tens
     * of thousands of songs), so songs are added in batches as you listen: random songs
     * while shuffle is on, otherwise the next page in order from [nextOffset].
     * [endReached]: the last fetch found nothing new.
     * [random]: random songs even with shuffle off. That's how music carries on after a list
     * (an album, playlist, …) has run out, like autoplay.
     */
    @Serializable
    @SerialName("library")
    data class Library(
        val genre: String? = null,
        val nextOffset: Int = 0,
        val endReached: Boolean = false,
        val random: Boolean = false,
    ) : QueueSource
}

/** A song waiting in the queue: [index] is where it sits in the player, [key] stays with it. */
data class QueueEntry(val key: Long, val index: Int, val song: Song)

/** A song taken out of Up next, kept so it can be put back. */
class RemovedEntry(val item: MediaItem, val position: Int, val title: String)

/**
 * Builds and feeds the play queue. Lives as long as the app; [PlaybackService] attaches
 * its player while it runs. Everything here runs on the main thread, like the player.
 *
 * - Shuffle uses [SecureShuffleOrder]; the queue never ends (repeat all).
 * - The library and genres are queued in batches and topped up as you listen.
 * - The queue and position are saved, and put back the next time the player starts.
 * - With no connection, songs that aren't downloaded are skipped (see [skipToDownloaded]).
 * - The queue is shared with your other devices through the server ([sync], see [QueueSync]).
 */
@OptIn(UnstableApi::class)
class PlaybackQueue(
    private val repository: MusicRepository,
    private val store: QueueStore,
    private val scope: CoroutineScope,
    /** Whether a song is downloaded to the phone in full (it plays with no connection). */
    private val isDownloaded: (songId: String) -> Boolean,
    private val sync: QueueSync,
) : QueueSyncHost {
    private var player: ExoPlayer? = null

    private val _source = MutableStateFlow<QueueSource>(QueueSource.WholeList())
    val source: StateFlow<QueueSource> = _source.asStateFlow()

    /** A brand-new queue is being fetched (e.g. shuffling everything). */
    private val _starting = MutableStateFlow(false)
    val starting: StateFlow<Boolean> = _starting.asStateFlow()

    private val _errors = MutableSharedFlow<AppError>(extraBufferCapacity = 4)
    val errors: SharedFlow<AppError> = _errors.asSharedFlow()

    private val _notices = MutableSharedFlow<String>(extraBufferCapacity = 4)
    /** Things worth a short message that aren't errors (songs skipped with no connection). */
    val notices: SharedFlow<String> = _notices.asSharedFlow()

    private val _upNext = MutableStateFlow<List<QueueEntry>>(emptyList())
    /** The songs that will play after the current one, in the order they'll play (shuffle included). */
    val upNext: StateFlow<List<QueueEntry>> = _upNext.asStateFlow()

    private var startJob: Job? = null
    private var restoreJob: Job? = null
    private var fetchJob: Job? = null
    private var saveQueueJob: Job? = null
    private var positionJob: Job? = null

    /**
     * The queue changed and isn't saved yet. Meanwhile the position isn't saved on its own:
     * it's written together with the queue, so the two files always belong together (a
     * position for a queue that never got saved would put back the wrong song).
     */
    private var queueSavePending = false

    /** Something was played since the player started, so don't restore over it. */
    private var touched = false

    /**
     * The songs played before the current one, oldest first, for "previous". Kept apart from
     * the queue's order, which shuffle re-deals, so going back always retraces what you heard.
     */
    private val history = ArrayDeque<MediaItem>()

    /** The song playing now (the one that goes into [history] when the next one starts). */
    private var current: MediaItem? = null

    /** "Previous" is moving to this song, so it's not a new song for [history]. */
    private var backTarget: String? = null

    /** Skipping to this downloaded song (no connection), so the song skipped isn't [history]. */
    private var skipTarget: String? = null

    /** Play was pressed and waits for [QueueSync.beforePlay]. */
    private var playJob: Job? = null

    init {
        sync.host = this
    }

    /** Skips since something last played, so a queue that can't play at all doesn't go round forever. */
    private var skipsInARow = 0

    private val listener = object : Player.Listener {
        override fun onShuffleModeEnabledChanged(shuffleModeEnabled: Boolean) {
            // The current song keeps playing; every other song follows in a fresh random order.
            if (shuffleModeEnabled) player?.let(::reshuffleFromCurrent)
            scheduleQueueSave()
            refreshUpNext()
            sync.changed()
        }

        override fun onMediaItemTransition(mediaItem: MediaItem?, reason: Int) {
            val player = player ?: return
            val wentBack = backTarget != null && backTarget == mediaItem?.mediaId
            backTarget = null
            val skipped = skipTarget != null && skipTarget == mediaItem?.mediaId
            skipTarget = null
            val left = current
            current = mediaItem
            // Moving on (the song ended, or next) puts the song you left in the history.
            // A new queue, going back, or skipping a song that couldn't play doesn't.
            if (!wentBack && !skipped && left != null && mediaItem != null &&
                (reason == Player.MEDIA_ITEM_TRANSITION_REASON_AUTO || reason == Player.MEDIA_ITEM_TRANSITION_REASON_SEEK)
            ) {
                history.addLast(left)
                while (history.size > HISTORY_SIZE) history.removeFirst()
            }
            // The last song of a shuffled round started: deal a fresh random round to follow
            // it, so every round is a new order.
            val last = player.currentTimeline.getLastWindowIndex(/* shuffleModeEnabled = */ true)
            if (!wentBack && player.shuffleModeEnabled && player.mediaItemCount > 1 && player.currentMediaItemIndex == last) {
                reshuffleFromCurrent(player)
            }
            topUpIfLow()
            continueAfterList()
            savePosition()
            refreshUpNext()
            sync.changed()
        }

        override fun onPlayWhenReadyChanged(playWhenReady: Boolean, reason: Int) {
            sync.changed()
        }

        override fun onPositionDiscontinuity(
            oldPosition: Player.PositionInfo,
            newPosition: Player.PositionInfo,
            reason: Int,
        ) {
            if (reason == Player.DISCONTINUITY_REASON_SEEK) sync.changed(seek = true)
        }

        override fun onTimelineChanged(timeline: Timeline, reason: Int) {
            if (reason == Player.TIMELINE_CHANGE_REASON_PLAYLIST_CHANGED) {
                scheduleQueueSave()
                // Shared at once (Up next edits), not only once saved.
                sync.changed()
            }
            refreshUpNext()
        }

        override fun onIsPlayingChanged(isPlaying: Boolean) {
            if (isPlaying) {
                skipsInARow = 0
                // The device that plays keeps the queue going (one that only followed another didn't).
                topUpIfLow()
                continueAfterList()
            }
            savePosition()
            if (isPlaying) startPositionSaver() else positionJob?.cancel()
        }

        override fun onPlayerError(error: PlaybackException) {
            val player = player ?: return
            if (error.toPlayerError().isNoConnection) skipToDownloaded(player)
        }
    }

    /**
     * The song that should play now can't be reached (no connection, Tailscale off) and isn't
     * downloaded: plays the next downloaded song in the queue instead (in play order, shuffle
     * included), and says why. With nothing downloaded in the queue, the error stays on show.
     */
    private fun skipToDownloaded(player: ExoPlayer) {
        val failed = player.currentMediaItem ?: return
        // A downloaded song plays from the phone, so its error isn't the connection's.
        if (isDownloaded(failed.mediaId)) return
        val count = player.mediaItemCount
        if (skipsInARow >= count) return
        val timeline = player.currentTimeline
        val from = player.currentMediaItemIndex
        var index = from
        var passed = 0
        var target = C.INDEX_UNSET
        while (passed < count) {
            index = timeline.getNextWindowIndex(index, Player.REPEAT_MODE_ALL, player.shuffleModeEnabled)
            if (index == C.INDEX_UNSET || index == from) break
            if (isDownloaded(player.getMediaItemAt(index).mediaId)) {
                target = index
                break
            }
            passed++
        }
        if (target == C.INDEX_UNSET) return
        skipsInARow++
        skipTarget = player.getMediaItemAt(target).mediaId
        // Keeps playWhenReady as it was: playing carries on, paused stays paused.
        player.seekTo(target, 0L)
        player.prepare()
        val skipped = passed + 1
        _notices.tryEmit(
            if (skipped == 1) "No connection: skipped a song that isn't downloaded"
            else "No connection: skipped $skipped songs that aren't downloaded",
        )
    }

    /** Called by the service when its player is ready. */
    fun attach(player: ExoPlayer) {
        this.player = player
        touched = false
        history.clear()
        current = null
        backTarget = null
        player.repeatMode = Player.REPEAT_MODE_ALL
        player.setShuffleOrder(SecureShuffleOrder.create(0))
        player.addListener(listener)
        restore(player)
        refreshUpNext()
        // Then catch up with your other devices (a newer queue from one of them is taken over).
        whenRestored { sync.start() }
    }

    /** Signed in again (after signing out): share from now on, after catching up. */
    fun signedIn() {
        if (player == null) return
        whenRestored { sync.start() }
    }

    /** The app came to the front: catch up with your other devices. */
    fun pullFromOtherDevices() {
        if (player == null) return
        whenRestored { sync.pull() }
    }

    /**
     * Play was pressed (in the app, notification, lock screen, headphones or widget): if another
     * of your devices has a newer queue, it's taken over first, then [play] runs.
     */
    fun playAfterSync(play: () -> Unit) {
        playJob?.cancel()
        playJob = scope.launch {
            sync.beforePlay()
            play()
        }
    }

    /** Pause was pressed: a play still waiting for [playAfterSync] is dropped. */
    fun cancelPendingPlay() {
        playJob?.cancel()
        playJob = null
    }

    /** The saved queue is still being read back after the service started. */
    val isRestoring: Boolean get() = restoreJob?.isActive == true

    /** Runs [action] once the saved queue is back (straight away if it already is). */
    fun whenRestored(action: () -> Unit) {
        val job = restoreJob
        if (job == null || !job.isActive) action() else scope.launch { job.join(); action() }
    }

    /** Called by the service before its player is released. */
    fun detach() {
        save()
        sync.stopped()
        cancelPendingPlay()
        player?.removeListener(listener)
        player = null
        _upNext.value = emptyList()
        startJob?.cancel()
        fetchJob?.cancel()
        positionJob?.cancel()
        _starting.value = false
    }

    /**
     * Plays a list that's queued in full (album, playlist, artist, search results) from
     * [startIndex]. [shuffle]: true or false sets shuffle; null keeps it as it is. With
     * shuffle on and a negative [startIndex], a random song goes first. [key] names the list
     * (see [QueueSource.WholeList]).
     */
    fun playList(songs: List<Song>, startIndex: Int, shuffle: Boolean? = null, key: String? = null) {
        val player = player ?: return
        if (songs.isEmpty()) return
        begin(QueueSource.WholeList(key))
        shuffle?.let { player.shuffleModeEnabled = it }
        val start = if (startIndex in songs.indices) startIndex else SecureShuffleOrder.randomIndex(songs.size)
        player.setMediaItems(songs.map { it.toMediaItem() }, start, 0L)
        startPlayback(player)
        continueAfterList()
    }

    /**
     * Plays from the library (or a [genre]) starting with [loaded][startIndex]. [loaded] is
     * what's on screen so far; the rest comes in batches. With shuffle on, the song you
     * picked plays first and random songs from everything follow it.
     */
    fun playLibrary(genre: String?, loaded: List<Song>, startIndex: Int, shuffle: Boolean? = null) {
        val player = player ?: return
        val song = loaded.getOrNull(startIndex) ?: return
        shuffle?.let { player.shuffleModeEnabled = it }
        if (player.shuffleModeEnabled) {
            begin(QueueSource.Library(genre))
            player.setMediaItems(listOf(song.toMediaItem()), 0, 0L)
        } else {
            begin(QueueSource.Library(genre, nextOffset = loaded.size))
            player.setMediaItems(loaded.map { it.toMediaItem() }, startIndex, 0L)
        }
        startPlayback(player)
        topUpIfLow()
    }

    /** Shuffle everything (or a [genre]): a fresh queue of random songs, topped up as you listen. */
    fun shuffleLibrary(genre: String?) {
        val player = player ?: return
        begin(QueueSource.Library(genre))
        player.shuffleModeEnabled = true
        _starting.value = true
        startJob = scope.launch {
            try {
                val songs = repository.randomSongs(BATCH_SIZE, genre)
                if (songs.isEmpty()) {
                    _errors.emit(AppError.Server(if (genre == null) "Your library is empty." else "No songs in $genre."))
                    return@launch
                }
                player.setMediaItems(songs.map { it.toMediaItem() }, 0, 0L)
                startPlayback(player)
            } catch (e: AppErrorException) {
                _errors.emit(e.error)
            } finally {
                _starting.value = false
            }
        }
    }

    /**
     * Shuffle on or off. For the library, the songs after the current one are swapped for
     * random songs (on), or for the library in order starting at [inOrderFrom] (off).
     * The current song keeps playing either way.
     */
    fun setShuffle(enabled: Boolean, inOrderFrom: Int = 0) {
        val player = player ?: return
        player.shuffleModeEnabled = enabled
        val source = _source.value as? QueueSource.Library ?: return
        if (player.mediaItemCount == 0) return
        touched = true
        fetchJob?.cancel()
        // Choosing shuffle yourself ends "random after a list": it's the library, your way now.
        val next = source.copy(nextOffset = if (enabled) 0 else inOrderFrom, endReached = false, random = false)
        _source.value = next
        fetchJob = scope.launch {
            try {
                val songs = fetchBatch(next, enabled, exclude = setOfNotNull(player.currentMediaItem?.mediaId))
                if (songs.isEmpty()) return@launch
                keepOnlyCurrent(player)
                player.addMediaItems(songs.map { it.toMediaItem() })
            } catch (e: AppErrorException) {
                // The songs already queued keep playing; more are tried at the next song.
                Log.w(TAG, "Couldn't fetch songs: ${e.error.title}")
            }
        }
    }

    /** Stops playback, empties the queue and forgets the saved one (signing out). */
    fun clear() {
        sync.reset()
        cancelPendingPlay()
        startJob?.cancel()
        fetchJob?.cancel()
        saveQueueJob?.cancel()
        queueSavePending = false
        positionJob?.cancel()
        _starting.value = false
        _source.value = QueueSource.WholeList()
        history.clear()
        current = null
        backTarget = null
        player?.run {
            stop()
            clearMediaItems()
        }
        // After the listeners above have had their turn, so nothing writes the queue back.
        scope.launch {
            saveQueueJob?.cancel()
            store.clear()
        }
    }

    /**
     * Saves everything now: the queue too, if it changed and is still waiting to be saved.
     * Called when the app is swiped away and when the player is about to be released.
     */
    fun save() {
        val player = player ?: return
        if (queueSavePending) {
            saveQueueJob?.cancel()
            // Main.immediate: this reads the player before returning, while it's still alive.
            saveQueueJob = scope.launch { writeQueue(player) }
        } else {
            savePosition()
            sync.flush()
        }
    }

    /** Remembers where you are (unless the queue is about to be saved, which saves this with it). */
    private fun savePosition() {
        if (queueSavePending) return
        positionOf(player ?: return)?.let(store::savePosition)
    }

    private fun positionOf(player: Player): SavedPosition? {
        val item = player.currentMediaItem ?: return null
        return SavedPosition(
            songId = item.mediaId,
            index = player.currentMediaItemIndex,
            positionMs = player.currentPosition.coerceAtLeast(0),
            history = history.map { it.mediaId },
        )
    }

    /** Plays the Up next song with [key] now (the ones before it are skipped). */
    fun playUpNext(key: Long) {
        val player = player ?: return
        val entry = _upNext.value.firstOrNull { it.key == key } ?: return
        touched = true
        player.seekTo(entry.index, 0L)
        if (player.playerError != null || player.playbackState == Player.STATE_IDLE) player.prepare()
        player.play()
    }

    /** Moves the Up next song at position [from] to position [to] (positions in [upNext]). */
    fun moveUpNext(from: Int, to: Int) {
        val player = player ?: return
        val list = _upNext.value
        if (from !in list.indices || to !in list.indices || from == to) return
        touched = true
        if (!player.shuffleModeEnabled) {
            // In order, Up next is simply the songs after the current one.
            player.moveMediaItem(list[from].index, list[to].index)
        } else {
            val order = playOrder(player).toMutableList()
            val upcoming = order.subList(order.indexOf(player.currentMediaItemIndex) + 1, order.size)
            upcoming.add(to, upcoming.removeAt(from))
            player.setShuffleOrder(SecureShuffleOrder.of(order.toIntArray()))
        }
    }

    /** Takes the Up next song with [key] out of the queue. Returns what's needed to put it back. */
    fun removeUpNext(key: Long): RemovedEntry? {
        val player = player ?: return null
        val list = _upNext.value
        val position = list.indexOfFirst { it.key == key }
        if (position < 0) return null
        val entry = list[position]
        touched = true
        val item = player.getMediaItemAt(entry.index)
        player.removeMediaItem(entry.index)
        topUpIfLow()
        continueAfterList()
        return RemovedEntry(item, position, entry.song.title)
    }

    /** Puts a removed song back where it was in Up next. */
    fun undoRemove(removed: RemovedEntry) {
        val player = player ?: return
        if (player.mediaItemCount == 0) return
        val position = removed.position.coerceIn(0, _upNext.value.size)
        if (!player.shuffleModeEnabled) {
            val index = (player.currentMediaItemIndex + 1 + position).coerceAtMost(player.mediaItemCount)
            player.addMediaItem(index, removed.item)
        } else {
            player.addMediaItem(removed.item)
            val added = player.mediaItemCount - 1
            val order = playOrder(player).filter { it != added }.toMutableList()
            val at = order.indexOf(player.currentMediaItemIndex) + 1 + position
            order.add(at.coerceAtMost(order.size), added)
            player.setShuffleOrder(SecureShuffleOrder.of(order.toIntArray()))
        }
    }

    /** Works out [upNext] again from the player (after anything that changes the queue or its order). */
    private fun refreshUpNext() {
        val player = player
        val timeline = player?.currentTimeline
        val current = player?.currentMediaItemIndex ?: C.INDEX_UNSET
        if (player == null || timeline == null || timeline.isEmpty || current == C.INDEX_UNSET) {
            _upNext.value = emptyList()
            return
        }
        val shuffle = player.shuffleModeEnabled
        val entries = ArrayList<QueueEntry>()
        var index = timeline.getNextWindowIndex(current, Player.REPEAT_MODE_OFF, shuffle)
        while (index != C.INDEX_UNSET) {
            val item = player.getMediaItemAt(index)
            entries += QueueEntry(item.queueKey, index, item.toSong())
            index = timeline.getNextWindowIndex(index, Player.REPEAT_MODE_OFF, shuffle)
        }
        _upNext.value = entries
    }

    /** The song "previous" would go back to, if there is one (lets the app get its colors ready). */
    fun previousSong(): MediaItem? = history.lastOrNull()

    /** Another device plays and this one follows it (paused here); see [QueueSync.otherDevicePlays]. */
    fun otherDevicePlays(): Boolean = player?.isPlaying != true && sync.otherDevicePlays()

    /**
     * Jumps to [positionMs] in the current song (the in-app seek bar). Straight to the player,
     * not through the media session: while this phone follows another device its song isn't
     * loaded, and the session offers no seeking for a song that never loaded, so it would drop
     * the seek. The player takes it either way and reports it ([onPositionDiscontinuity]), and
     * a follower's seek then happens on the device that plays.
     */
    fun seekTo(positionMs: Long) {
        val player = player ?: return
        if (player.mediaItemCount == 0 || player.currentMediaItemIndex == C.INDEX_UNSET) return
        player.seekTo(positionMs.coerceAtLeast(0L))
    }

    /**
     * "Previous": back to the song that played before this one, retracing exactly what you
     * heard, with shuffle on or off. Next then brings you back to where you were.
     * With nothing played before (a fresh queue), it goes to the song before in the list,
     * or with shuffle on, to the start of this song. [play] also starts playback (in-app
     * buttons); the lock screen, notification and headphones keep play/pause as it is.
     */
    fun skipToPrevious(play: Boolean = false) {
        val player = player ?: return
        // While another device plays, previous goes back there (this one stays quiet).
        @Suppress("NAME_SHADOWING")
        val play = play && !otherDevicePlays()
        val currentIndex = player.currentMediaItemIndex
        if (player.mediaItemCount == 0 || currentIndex == C.INDEX_UNSET) return
        touched = true
        val earlier = history.removeLastOrNull()
        val target = when {
            earlier != null -> placeBefore(player, earlier, currentIndex)
            !player.shuffleModeEnabled && currentIndex > 0 -> currentIndex - 1
            else -> null
        }
        if (target == null) {
            player.seekTo(0L)
        } else {
            backTarget = player.getMediaItemAt(target).mediaId
            player.seekTo(target, 0L)
        }
        if (play) {
            if (player.playerError != null || player.playbackState == Player.STATE_IDLE) player.prepare()
            player.play()
        }
    }

    /**
     * Makes [item] the song that comes right before the current one (at [currentIndex]) and
     * returns its index, so playing it and then pressing next returns to the current song.
     * Usually it's already there; otherwise it's moved (or added back, if it has left the
     * queue). Returns null if [item] is the current song.
     */
    private fun placeBefore(player: ExoPlayer, item: MediaItem, currentIndex: Int): Int? {
        if (item.mediaId == player.getMediaItemAt(currentIndex).mediaId) return null
        val shuffle = player.shuffleModeEnabled
        val before = player.currentTimeline.getPreviousWindowIndex(currentIndex, player.repeatMode, shuffle)
        if (before != C.INDEX_UNSET && player.getMediaItemAt(before).mediaId == item.mediaId) return before

        val found = (0 until player.mediaItemCount).firstOrNull { player.getMediaItemAt(it).mediaId == item.mediaId }
        if (!shuffle) {
            // In order: move it in front of the current song.
            return when {
                found == null -> {
                    player.addMediaItem(currentIndex, item)
                    currentIndex
                }
                found < currentIndex -> {
                    player.moveMediaItem(found, currentIndex - 1)
                    currentIndex - 1
                }
                else -> {
                    player.moveMediaItem(found, currentIndex)
                    currentIndex
                }
            }
        }
        // Shuffled: the queue stays as it is; only the play order changes, putting the
        // song just before the current one.
        val index = found ?: run {
            player.addMediaItem(item)
            player.mediaItemCount - 1
        }
        val order = playOrder(player).filter { it != index }.toMutableList()
        order.add(order.indexOf(player.currentMediaItemIndex), index)
        player.setShuffleOrder(SecureShuffleOrder.of(order.toIntArray()))
        return index
    }

    /** The queue's indices in shuffled play order. */
    private fun playOrder(player: Player): IntArray {
        val timeline = player.currentTimeline
        val order = IntArray(timeline.windowCount)
        var index = timeline.getFirstWindowIndex(/* shuffleModeEnabled = */ true)
        var position = 0
        while (index != C.INDEX_UNSET && position < order.size) {
            order[position++] = index
            index = timeline.getNextWindowIndex(index, Player.REPEAT_MODE_OFF, /* shuffleModeEnabled = */ true)
        }
        return order
    }

    /** A new queue is starting: stop anything still being fetched for the old one. */
    private fun begin(source: QueueSource) {
        touched = true
        startJob?.cancel()
        fetchJob?.cancel()
        _starting.value = false
        _source.value = source
        history.clear()
        backTarget = null
    }

    private fun startPlayback(player: ExoPlayer) {
        player.prepare()
        player.play()
    }

    /** When only a few songs are left before the queue would loop, fetch more. */
    private fun topUpIfLow() {
        val player = player ?: return
        val source = _source.value as? QueueSource.Library ?: return
        if (source.endReached || fetchJob?.isActive == true || player.mediaItemCount == 0) return
        if (songsLeft(player) >= LOW_WATER) return
        val shuffle = player.shuffleModeEnabled || source.random
        fetchJob = scope.launch {
            try {
                val queued = HashSet<String>(player.mediaItemCount * 2)
                for (i in 0 until player.mediaItemCount) queued += player.getMediaItemAt(i).mediaId
                val songs = fetchBatch(source, shuffle, exclude = queued)
                if (songs.isEmpty()) {
                    // Everything is queued already: the queue just loops (reshuffled each round).
                    _source.value = (_source.value as? QueueSource.Library)?.copy(endReached = true) ?: return@launch
                    return@launch
                }
                // A very long session: drop what's been played so the queue stays light.
                if (shuffle && player.mediaItemCount > MAX_QUEUE) keepOnlyCurrent(player)
                player.addMediaItems(songs.map { it.toMediaItem() })
            } catch (e: AppErrorException) {
                Log.w(TAG, "Couldn't top up the queue: ${e.error.title}")
            }
        }
    }

    /**
     * A list (album, playlist, liked songs, search results) is about to run out: carry on
     * with random songs from the whole library rather than starting the list over. (A
     * one-song album would otherwise just repeat.) A shuffled list of several songs keeps
     * going round instead, in a fresh order each time.
     */
    private fun continueAfterList() {
        val player = player ?: return
        if (_source.value !is QueueSource.WholeList) return
        if (fetchJob?.isActive == true || player.mediaItemCount == 0) return
        if (player.shuffleModeEnabled && player.mediaItemCount > 1) return
        if (songsLeft(player) >= LIST_END_WATER) return
        fetchJob = scope.launch {
            try {
                val queued = HashSet<String>(player.mediaItemCount * 2)
                for (i in 0 until player.mediaItemCount) queued += player.getMediaItemAt(i).mediaId
                val songs = repository.randomSongs(BATCH_SIZE).filter { it.id !in queued }.distinctBy { it.id }
                if (songs.isEmpty() || _source.value !is QueueSource.WholeList) return@launch
                _source.value = QueueSource.Library(genre = null, random = true)
                player.addMediaItems(songs.map { it.toMediaItem() })
            } catch (e: AppErrorException) {
                // The list goes round again for now; this is tried again at the next song.
                Log.w(TAG, "Couldn't fetch songs to follow the list: ${e.error.title}")
            }
        }
    }

    /**
     * The next batch for [source], leaving out songs in [exclude]: random songs when
     * [shuffle] is on, otherwise the next page in order. After the last page it wraps back
     * to the start, so songs before where you began get their turn too.
     */
    private suspend fun fetchBatch(source: QueueSource.Library, shuffle: Boolean, exclude: Set<String>): List<Song> {
        if (shuffle) {
            return repository.randomSongs(BATCH_SIZE, source.genre).filter { it.id !in exclude }.distinctBy { it.id }
        }
        val page = source.genre?.let { repository.songsByGenre(it, source.nextOffset, PAGE_SIZE) }
            ?: repository.songs("", source.nextOffset, PAGE_SIZE)
        val lastPage = page.size < PAGE_SIZE
        (_source.value as? QueueSource.Library)?.let { current ->
            _source.value = current.copy(nextOffset = if (lastPage) 0 else source.nextOffset + page.size)
        }
        return page.filter { it.id !in exclude }.distinctBy { it.id }
    }

    /** How many songs will play before the queue loops (counts up to [LOW_WATER]). */
    private fun songsLeft(player: Player): Int {
        val timeline = player.currentTimeline
        val shuffle = player.shuffleModeEnabled
        var index = player.currentMediaItemIndex
        var count = 0
        while (count < LOW_WATER) {
            index = timeline.getNextWindowIndex(index, Player.REPEAT_MODE_OFF, shuffle)
            if (index == C.INDEX_UNSET) break
            count++
        }
        return count
    }

    private fun keepOnlyCurrent(player: Player) {
        val current = player.currentMediaItemIndex
        if (current + 1 < player.mediaItemCount) player.removeMediaItems(current + 1, player.mediaItemCount)
        if (current > 0) player.removeMediaItems(0, current)
    }

    /** A new random order where the current song is first and everything else follows it. */
    private fun reshuffleFromCurrent(player: ExoPlayer) {
        player.setShuffleOrder(SecureShuffleOrder.create(player.mediaItemCount, player.currentMediaItemIndex))
    }

    /** Puts back the saved queue, paused, if nothing has been played yet. */
    private fun restore(player: ExoPlayer) {
        restoreJob = scope.launch {
            val (queue, position) = store.load() ?: return@launch
            if (touched || this@PlaybackQueue.player !== player || player.mediaItemCount > 0) return@launch
            if (queue.songs.isEmpty()) return@launch
            val found = position?.let { saved ->
                saved.index.takeIf { queue.songs.getOrNull(it)?.id == saved.songId }
                    ?: queue.songs.indexOfFirst { it.id == saved.songId }.takeIf { it >= 0 }
            }
            // The time belongs to the saved song: if that song isn't in the queue, start from the top.
            val index = found ?: 0
            val startMs = if (found != null) position?.positionMs ?: 0L else 0L
            _source.value = queue.source
            player.shuffleModeEnabled = queue.shuffle
            val items = queue.songs.map { it.toMediaItem() }
            player.setMediaItems(items, index, startMs)
            // "Previous" still knows what played before (songs that have left the queue are skipped).
            val byId = items.associateBy { it.mediaId }
            history.clear()
            position?.history?.mapNotNullTo(history) { byId[it] }
            savePosition()
            // Not prepared: nothing streams until you press play (which also tops the queue up).
        }
    }

    /** Saves the queue a moment after it changes (changes often come in bursts). */
    private fun scheduleQueueSave() {
        val player = player ?: return
        queueSavePending = true
        saveQueueJob?.cancel()
        saveQueueJob = scope.launch {
            delay(800)
            writeQueue(player)
        }
    }

    /** Writes the queue, then the position in it, so the position on disk always matches the queue on disk. */
    private suspend fun writeQueue(player: Player) {
        if (player.mediaItemCount == 0) {
            store.clear()
            queueSavePending = false
            return
        }
        // Collect the items here (the player lives on this thread); turning them into
        // songs to save happens in the background, so the screen never waits for it.
        val items = List(player.mediaItemCount) { player.getMediaItemAt(it) }
        val shuffle = player.shuffleModeEnabled
        val source = _source.value
        val position = positionOf(player)
        val songs = withContext(Dispatchers.Default) { items.map { it.toSong() } }
        store.saveQueue(SavedQueue(songs, shuffle, source))
        position?.let(store::savePosition)
        queueSavePending = false
        // Anything that moved while it was being written.
        savePosition()
        sync.changed()
    }

    // Shared playback (QueueSyncHost)

    override fun syncSnapshot(): QueueSnapshot? {
        val player = player ?: return null
        val count = player.mediaItemCount
        val index = player.currentMediaItemIndex
        if (count == 0 || index !in 0 until count) return null
        val shuffle = player.shuffleModeEnabled
        return QueueSnapshot(
            historyIds = history.map { it.mediaId },
            itemIds = List(count) { player.getMediaItemAt(it).mediaId },
            currentIndex = index,
            playOrder = if (shuffle) playOrder(player) else null,
            shuffle = shuffle,
            source = _source.value,
            positionMs = player.currentPosition.coerceAtLeast(0L),
            playing = player.playWhenReady,
        )
    }

    override fun syncSongs(): Collection<Song> {
        val player = player ?: return emptyList()
        return List(player.mediaItemCount) { player.getMediaItemAt(it).toSong() } + history.map { it.toSong() }
    }

    override fun applyQueue(remote: RemoteQueue, keepPlaying: Boolean): Boolean {
        val player = player ?: return false
        if (_starting.value || remote.items.isEmpty() || remote.currentIndex !in remote.items.indices) return false
        if (!keepPlaying && player.playWhenReady) return false
        touched = true
        startJob?.cancel()
        fetchJob?.cancel()
        backTarget = null
        skipTarget = null
        _source.value = remote.source
        val ids = remote.items.map { it.id }
        val target = remote.currentIndex
        val count = player.mediaItemCount
        val sameItems = count == ids.size && (0 until count).all { player.getMediaItemAt(it).mediaId == ids[it] }
        val position = remote.positionMs
        when {
            sameItems -> when {
                target != player.currentMediaItemIndex -> player.seekTo(target, position ?: 0L)
                position != null -> player.seekTo(position)
            }
            keepPlaying && position == null && player.currentMediaItem?.mediaId == ids[target] -> {
                // The song playing here carries on: everything around it is replaced.
                val current = player.currentMediaItemIndex
                if (current + 1 < count) player.removeMediaItems(current + 1, count)
                if (current > 0) player.removeMediaItems(0, current)
                player.addMediaItems(0, remote.items.subList(0, target).map { it.toMediaItem() })
                player.addMediaItems(remote.items.subList(target + 1, ids.size).map { it.toMediaItem() })
            }
            else -> {
                player.setMediaItems(remote.items.map { it.toMediaItem() }, target, position ?: 0L)
                if (keepPlaying) player.prepare()
            }
        }
        // Shuffle first (turning it on deals a new order), then the other device's own order.
        if (player.shuffleModeEnabled != remote.shuffle) player.shuffleModeEnabled = remote.shuffle
        val order = remote.playOrder
        if (remote.shuffle && order != null && order.size == player.mediaItemCount && !order.contentEquals(playOrder(player))) {
            player.setShuffleOrder(SecureShuffleOrder.of(order))
        }
        history.clear()
        remote.history.mapTo(history) { it.toMediaItem() }
        current = player.currentMediaItem
        if (keepPlaying) {
            topUpIfLow()
            continueAfterList()
        } else {
            // Following another device: nothing is fetched or loaded here (it would stream for nothing).
            fetchJob?.cancel()
            if (player.playbackState != Player.STATE_IDLE) player.stop()
        }
        refreshUpNext()
        savePosition()
        return true
    }

    override fun followPosition(positionMs: Long) {
        val player = player ?: return
        if (player.playWhenReady || player.mediaItemCount == 0) return
        player.seekTo(positionMs)
    }

    override fun pauseForOtherDevice() {
        val player = player ?: return
        cancelPendingPlay()
        if (!player.playWhenReady) return
        player.pause()
        // Following now: no audio is kept loaded (it would stream for nothing).
        player.stop()
        _notices.tryEmit("Paused: playing on another device")
    }

    private fun startPositionSaver() {
        positionJob?.cancel()
        positionJob = scope.launch {
            while (isActive) {
                // Often enough that a killed app comes back close to where it was.
                delay(5_000)
                savePosition()
            }
        }
    }

    private companion object {
        const val TAG = "PlaybackQueue"
        /** Random songs per batch (the server's maximum). */
        const val BATCH_SIZE = 500
        /** Songs per batch when playing in order. */
        const val PAGE_SIZE = 100
        /** Fetch more when fewer than this many songs are left. */
        const val LOW_WATER = 10
        /** Line up what follows a list when fewer than this many of its songs are left. */
        const val LIST_END_WATER = 2
        /** Past this size, played songs are dropped before more are added. */
        const val MAX_QUEUE = 1500
        /** How many songs "previous" can go back through. */
        const val HISTORY_SIZE = 100
    }
}
