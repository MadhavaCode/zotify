package com.madhava.zotify.playback

import com.madhava.zotify.data.AppError
import com.madhava.zotify.data.AppErrorException
import com.madhava.zotify.data.MusicRepository
import com.madhava.zotify.data.Song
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

/** One place in the queue. [key] stays with it as it moves (the same song can be queued twice). */
class QueueItem(val key: Long, val song: Song)

/** A song waiting in the queue: [index] is where it sits in the queue, [key] stays with it. */
data class QueueEntry(val key: Long, val index: Int, val song: Song)

/** A song taken out of Up next, kept so it can be put back. */
class RemovedEntry(val item: QueueItem, val position: Int, val title: String)

/**
 * The play queue and the player in one (the phone splits them between Media3 and this class;
 * here [AudioEngine] only plays what it's given). Everything runs on the main thread.
 *
 * The same rules as the phone:
 * - Shuffle uses [SecureShuffleOrder]; the queue never ends (it goes round, each shuffled
 *   round in a fresh order).
 * - The library and genres are queued in batches and topped up as you listen; a list that
 *   runs out carries on with random songs.
 * - "Previous" goes back through the songs you actually heard.
 * - The queue and position are saved, and put back (paused) the next time Zotify starts.
 * - The queue is shared with your other devices through the server ([sync], see [QueueSync]).
 */
class PlaybackQueue(
    private val repository: MusicRepository,
    private val store: QueueStore,
    private val scope: CoroutineScope,
    private val engine: AudioEngine,
    /** The song's stream address with sign-in added, or null when signed out. */
    private val streamUrl: (songId: String) -> String?,
    /** What to tell you when a song can't be played (no connection, Tailscale off, …). */
    private val playbackError: (reason: String) -> AppError,
    private val sync: QueueSync,
) : QueueSyncHost, AudioEngine.Listener {

    private val _state = MutableStateFlow(PlayerState())
    val state: StateFlow<PlayerState> = _state.asStateFlow()

    private val _source = MutableStateFlow<QueueSource>(QueueSource.WholeList())
    val source: StateFlow<QueueSource> = _source.asStateFlow()

    /** A brand-new queue is being fetched (e.g. shuffling everything). */
    private val _starting = MutableStateFlow(false)
    val starting: StateFlow<Boolean> = _starting.asStateFlow()

    private val _errors = MutableSharedFlow<AppError>(extraBufferCapacity = 4)
    val errors: SharedFlow<AppError> = _errors.asSharedFlow()

    private val _notices = MutableSharedFlow<String>(extraBufferCapacity = 4)
    /** Things worth a short message that aren't errors. */
    val notices: SharedFlow<String> = _notices.asSharedFlow()

    private val _upNext = MutableStateFlow<List<QueueEntry>>(emptyList())
    /** The songs that will play after the current one, in the order they'll play (shuffle included). */
    val upNext: StateFlow<List<QueueEntry>> = _upNext.asStateFlow()

    /** Tells Navidrome what you listen to. */
    val scrobbler = Scrobbler(repository, scope)

    private val items = ArrayList<QueueItem>()
    private var currentIndex = -1
    private var shuffle = false
    /** With [shuffle] on: the play order, as queue indices. */
    private var order = IntArray(0)

    /**
     * The songs played before the current one, oldest first, for "previous". Kept apart from
     * the queue's order, which shuffle re-deals, so going back always retraces what you heard.
     */
    private val history = ArrayDeque<QueueItem>()

    /** You want music playing (it may still be loading). */
    private var playWhenReady = false
    /** The current song is loaded into the engine (a restored queue isn't, until play). */
    private var loaded = false
    /** Playback has started from the current position (false while loading or seeking). */
    private var ready = false
    private var buffering = false
    private var error: AppError? = null
    private var durationMs = 0L
    /** The position while nothing is loaded (and where loading starts). */
    private var restingPositionMs = 0L
    /** A seek that hasn't landed yet: the position to show meanwhile. */
    private var seekTargetMs: Long? = null
    private var wasPlaying = false

    private var startJob: Job? = null
    private var restoreJob: Job? = null
    private var fetchJob: Job? = null
    private var saveQueueJob: Job? = null
    private var positionJob: Job? = null
    private var playJob: Job? = null

    /** The queue changed and isn't saved yet (the position is then saved with it, see the phone's notes). */
    private var queueSavePending = false

    /** Something was played since Zotify started, so don't restore over it. */
    private var touched = false

    init {
        engine.listener = this
        sync.host = this
    }

    // Starting

    /** Puts back the saved queue (paused), then catches up with your other devices. */
    fun start() {
        restore()
        whenRestored { sync.start() }
    }

    /** Runs [action] once the saved queue is back (straight away if it already is). */
    fun whenRestored(action: () -> Unit) {
        val job = restoreJob
        if (job == null || !job.isActive) action() else scope.launch { job.join(); action() }
    }

    /** The window came forward: catch up with your other devices. */
    fun pullFromOtherDevices() = whenRestored { sync.pull() }

    // New queues

    /**
     * Plays a list that's queued in full (album, playlist, artist, search results) from
     * [startIndex]. [shuffle]: true or false sets shuffle; null keeps it as it is. With
     * shuffle on and a negative [startIndex], a random song goes first. [key] names the list
     * (see [QueueSource.WholeList]).
     */
    fun playList(songs: List<Song>, startIndex: Int, shuffle: Boolean? = null, key: String? = null) {
        if (songs.isEmpty()) return
        begin(QueueSource.WholeList(key))
        shuffle?.let { this.shuffle = it }
        val start = if (startIndex in songs.indices) startIndex else SecureShuffleOrder.randomIndex(songs.size)
        setItems(songs, start)
        startPlayback()
        continueAfterList()
    }

    /**
     * Plays from the library (or a [genre]) starting with [loaded][startIndex]. [loaded] is
     * what's on screen so far; the rest comes in batches. With shuffle on, the song you
     * picked plays first and random songs from everything follow it.
     */
    fun playLibrary(genre: String?, loaded: List<Song>, startIndex: Int, shuffle: Boolean? = null) {
        val song = loaded.getOrNull(startIndex) ?: return
        shuffle?.let { this.shuffle = it }
        if (this.shuffle) {
            begin(QueueSource.Library(genre))
            setItems(listOf(song), 0)
        } else {
            begin(QueueSource.Library(genre, nextOffset = loaded.size))
            setItems(loaded, startIndex)
        }
        startPlayback()
        topUpIfLow()
    }

    /** Shuffle everything (or a [genre]): a fresh queue of random songs, topped up as you listen. */
    fun shuffleLibrary(genre: String?) {
        begin(QueueSource.Library(genre))
        shuffle = true
        _starting.value = true
        publish()
        startJob = scope.launch {
            try {
                val songs = repository.randomSongs(BATCH_SIZE, genre)
                if (songs.isEmpty()) {
                    _errors.emit(AppError.Server(if (genre == null) "Your library is empty." else "No songs in $genre."))
                    return@launch
                }
                setItems(songs, 0)
                startPlayback()
            } catch (e: AppErrorException) {
                _errors.emit(e.error)
            } finally {
                _starting.value = false
                publish()
            }
        }
    }

    /**
     * Shuffle on or off. For the library, the songs after the current one are swapped for
     * random songs (on), or for the library in order starting at [inOrderFrom] (off).
     * The current song keeps playing either way.
     */
    fun setShuffle(enabled: Boolean, inOrderFrom: Int = 0) {
        if (enabled != shuffle) {
            shuffle = enabled
            // The current song keeps playing; every other song follows in a fresh random order.
            if (enabled) order = SecureShuffleOrder.create(items.size, currentIndex)
            queueChanged()
        }
        val source = _source.value as? QueueSource.Library ?: return
        if (items.isEmpty()) return
        touched = true
        fetchJob?.cancel()
        // Choosing shuffle yourself ends "random after a list": it's the library, your way now.
        val next = source.copy(nextOffset = if (enabled) 0 else inOrderFrom, endReached = false, random = false)
        _source.value = next
        fetchJob = scope.launch {
            try {
                val current = items.getOrNull(currentIndex)?.song?.id
                val songs = fetchBatch(next, enabled, exclude = setOfNotNull(current))
                if (songs.isEmpty()) return@launch
                keepOnlyCurrent()
                addItems(songs)
            } catch (e: AppErrorException) {
                // The songs already queued keep playing; more are tried at the next song.
                System.err.println("Couldn't fetch songs: ${e.error.title}")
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
        items.clear()
        order = IntArray(0)
        currentIndex = -1
        playWhenReady = false
        unload()
        scrobbler.songChanged(null, 0L)
        refreshUpNext()
        publish()
        scope.launch {
            saveQueueJob?.cancel()
            store.clear()
        }
    }

    // Playing

    /**
     * Play: if another of your devices has a newer queue, it's taken over first. With nothing
     * queued, shuffles the whole library.
     */
    fun play() {
        playJob?.cancel()
        playJob = scope.launch {
            sync.beforePlay()
            whenRestored {
                if (items.isEmpty()) shuffleLibrary(null) else resume()
            }
        }
    }

    fun pause() {
        cancelPendingPlay()
        if (!playWhenReady) return
        restingPositionMs = positionMs()
        playWhenReady = false
        engine.setPaused(true)
        playStateChanged()
    }

    fun togglePlayPause() {
        if (playWhenReady && error == null) pause() else play()
    }

    /** Next song in the queue (in play order); it plays (on the device that plays, see [QueueSync.otherDevicePlays]). */
    fun skipToNext() {
        val next = nextIndex(currentIndex, wrap = true)
        if (next < 0) return
        cancelPendingPlay()
        touched = true
        if (!playWhenReady && sync.otherDevicePlays()) {
            // The other device skips; this one stays quiet and follows.
            moveTo(next, addToHistory = true)
            unload(restAtMs = 0L)
            queueChanged()
            return
        }
        val wasPlaying = playWhenReady
        playWhenReady = true
        if (loaded && error == null && engine.nextKey == items[next].key) {
            // Already opened ahead of time: it starts at once (see onStarted).
            engine.setPaused(false)
            engine.playLinedUp()
            if (!wasPlaying) playStateChanged()
        } else {
            moveTo(next, addToHistory = true)
            load(startMs = 0L)
            queueChanged()
            if (!wasPlaying) playStateChanged()
        }
    }

    /**
     * "Previous": back to the song that played before this one, retracing exactly what you
     * heard, with shuffle on or off. Next then brings you back to where you were.
     * With nothing played before (a fresh queue), it goes to the song before in the list,
     * or with shuffle on, to the start of this song. [play] also starts playback (in-app
     * buttons); media keys keep play/pause as it is.
     */
    fun skipToPrevious(play: Boolean = false) {
        if (items.isEmpty() || currentIndex < 0) return
        // While another device plays, previous goes back there (this one stays quiet).
        @Suppress("NAME_SHADOWING")
        val play = play && !(!playWhenReady && sync.otherDevicePlays())
        cancelPendingPlay()
        touched = true
        val earlier = history.removeLastOrNull()
        val target = when {
            earlier != null -> placeBefore(earlier)
            !shuffle && currentIndex > 0 -> currentIndex - 1
            else -> null
        }
        val startPlaying = play && !playWhenReady
        if (play) playWhenReady = true
        if (target == null) {
            seekTo(0L)
            if (startPlaying) resume()
        } else {
            moveTo(target, addToHistory = false, wentBack = true)
            if (playWhenReady) load(startMs = 0L) else unload(restAtMs = 0L)
            queueChanged()
            if (startPlaying) playStateChanged()
        }
    }

    /** Jumps to [positionMs] in the current song. */
    fun seekTo(positionMs: Long) {
        if (currentIndex < 0) return
        val target = positionMs.coerceAtLeast(0L)
        if (loaded && error == null) {
            seekTargetMs = target
            ready = false
            engine.seekTo(target)
        } else {
            restingPositionMs = target
        }
        publish()
        savePosition()
        sync.changed(seek = true)
    }

    /** Where the current song is, in milliseconds. */
    fun positionMs(): Long {
        seekTargetMs?.let { return it }
        // While a song loads, mpv says 0: the position is where it'll start.
        if (!loaded || error != null || !ready) return restingPositionMs
        return engine.positionMs() ?: restingPositionMs
    }

    /** Length of the current song in milliseconds, or 0 if unknown. */
    fun durationMs(): Long = durationMs

    /** The song playing now, in full. */
    fun currentSong(): Song? = items.getOrNull(currentIndex)?.song

    /** The song "previous" would go back to, if there is one (lets the app get its colors ready). */
    fun previousSong(): Song? = history.lastOrNull()?.song

    private fun resume() {
        if (currentIndex < 0) return
        touched = true
        val wasPlaying = playWhenReady
        playWhenReady = true
        if (!loaded || error != null) load(startMs = restingPositionMs) else engine.setPaused(false)
        if (!wasPlaying) playStateChanged()
        // The device that plays keeps the queue going (one that only followed another didn't).
        topUpIfLow()
        continueAfterList()
    }

    private fun cancelPendingPlay() {
        playJob?.cancel()
        playJob = null
    }

    // Up next

    /** Plays the Up next song with [key] now (the ones before it are skipped). */
    fun playUpNext(key: Long) {
        val entry = _upNext.value.firstOrNull { it.key == key } ?: return
        cancelPendingPlay()
        touched = true
        val wasPlaying = playWhenReady
        playWhenReady = true
        moveTo(entry.index, addToHistory = true)
        load(startMs = 0L)
        queueChanged()
        if (!wasPlaying) playStateChanged()
    }

    /** Moves the Up next song at position [from] to position [to] (positions in [upNext]). */
    fun moveUpNext(from: Int, to: Int) {
        val list = _upNext.value
        if (from !in list.indices || to !in list.indices || from == to) return
        touched = true
        if (!shuffle) {
            // In order, Up next is simply the songs after the current one.
            moveItem(list[from].index, list[to].index)
        } else {
            val playOrder = order.toMutableList()
            val upcoming = playOrder.subList(playOrder.indexOf(currentIndex) + 1, playOrder.size)
            upcoming.add(to, upcoming.removeAt(from))
            order = playOrder.toIntArray()
        }
        queueChanged()
    }

    /** Takes the Up next song with [key] out of the queue. Returns what's needed to put it back. */
    fun removeUpNext(key: Long): RemovedEntry? {
        val list = _upNext.value
        val position = list.indexOfFirst { it.key == key }
        if (position < 0) return null
        val entry = list[position]
        touched = true
        val item = items[entry.index]
        removeAt(entry.index)
        queueChanged()
        topUpIfLow()
        continueAfterList()
        return RemovedEntry(item, position, entry.song.title)
    }

    /** Puts a removed song back where it was in Up next. */
    fun undoRemove(removed: RemovedEntry) {
        if (items.isEmpty()) return
        val position = removed.position.coerceIn(0, _upNext.value.size)
        if (!shuffle) {
            val index = (currentIndex + 1 + position).coerceAtMost(items.size)
            insertAt(index, removed.item)
        } else {
            items.add(removed.item)
            val added = items.size - 1
            val playOrder = order.toMutableList()
            val at = playOrder.indexOf(currentIndex) + 1 + position
            playOrder.add(at.coerceAtMost(playOrder.size), added)
            order = playOrder.toIntArray()
        }
        queueChanged()
    }

    // Shared playback (QueueSyncHost)

    override fun syncSnapshot(): QueueSnapshot? {
        if (items.isEmpty() || currentIndex !in items.indices) return null
        return QueueSnapshot(
            historyIds = history.map { it.song.id },
            itemIds = items.map { it.song.id },
            currentIndex = currentIndex,
            playOrder = if (shuffle) order.copyOf() else null,
            shuffle = shuffle,
            source = _source.value,
            positionMs = positionMs(),
            playing = playWhenReady,
        )
    }

    override fun syncSongs(): Collection<Song> = items.map { it.song } + history.map { it.song }

    override fun applyQueue(remote: RemoteQueue, keepPlaying: Boolean): Boolean {
        if (_starting.value || remote.items.isEmpty() || remote.currentIndex !in remote.items.indices) return false
        if (!keepPlaying && playWhenReady) return false
        val target = remote.items[remote.currentIndex]
        val current = items.getOrNull(currentIndex)
        // The song playing here stays the same item, so it isn't interrupted.
        val keep = keepPlaying && loaded && current != null && current.song.id == target.id
        touched = true
        startJob?.cancel()
        fetchJob?.cancel()
        _source.value = remote.source
        shuffle = remote.shuffle
        val newItems = remote.items.mapIndexed { index, song ->
            if (keep && index == remote.currentIndex) current!! else QueueItem(newKey(), song)
        }
        items.clear()
        items.addAll(newItems)
        currentIndex = remote.currentIndex
        val remoteOrder = remote.playOrder
        order = when {
            !shuffle -> IntArray(0)
            remoteOrder != null && remoteOrder.size == items.size -> remoteOrder.copyOf()
            else -> SecureShuffleOrder.create(items.size, currentIndex)
        }
        history.clear()
        remote.history.mapTo(history) { QueueItem(newKey(), it) }
        if (current?.song?.id != target.id) {
            durationMs = target.durationSeconds * 1000L
            scrobbler.songChanged(target.id, durationMs)
        }
        val position = remote.positionMs
        when {
            !keepPlaying -> unload(restAtMs = position ?: positionMs())
            keep -> if (position != null) {
                seekTargetMs = position
                ready = false
                engine.seekTo(position)
            }
            else -> load(startMs = position ?: 0L)
        }
        refreshUpNext()
        lineUpNext()
        scheduleQueueSave()
        publish()
        if (keepPlaying) {
            topUpIfLow()
            continueAfterList()
        }
        return true
    }

    override fun followPosition(positionMs: Long) {
        if (playWhenReady || currentIndex < 0) return
        if (loaded) unload(restAtMs = positionMs) else restingPositionMs = positionMs
        publish()
    }

    override fun pauseForOtherDevice() {
        cancelPendingPlay()
        if (!playWhenReady) return
        pause()
        // Following now: no audio is kept loaded (it would stream for nothing).
        unload(restAtMs = positionMs())
        publish()
        _notices.tryEmit("Paused: playing on another device")
    }

    // AudioEngine.Listener

    override fun onStarted(key: Long, followedOn: Boolean) {
        if (!followedOn) return
        // The song lined up after the current one has started (the last one ended, or next).
        val index = items.indexOfFirst { it.key == key }
        if (index < 0) {
            // It left the queue meanwhile: play what's current instead.
            if (currentIndex >= 0) load(startMs = 0L)
            return
        }
        moveTo(index, addToHistory = true)
        loaded = true
        ready = false
        // It starts from the top: until mpv reports, the position is 0, not where the song
        // before was last paused.
        seekTargetMs = null
        restingPositionMs = 0L
        queueChanged()
    }

    override fun onLoaded(durationMs: Long) {
        if (durationMs > 0) this.durationMs = durationMs
        publish()
    }

    override fun onFailed(key: Long, reason: String) {
        if (items.getOrNull(currentIndex)?.key != key) return
        restingPositionMs = positionMs()
        loaded = false
        ready = false
        error = playbackError(reason)
        engine.stop()
        publish()
    }

    override fun onIdle() {
        // The last song ended with nothing after it (the queue always goes round, so this is rare).
        loaded = false
        ready = false
        restingPositionMs = 0L
        if (playWhenReady) {
            playWhenReady = false
            playStateChanged()
        } else {
            publish()
        }
    }

    override fun onPausedChanged(paused: Boolean) = publish()

    override fun onBufferingChanged(buffering: Boolean) {
        this.buffering = buffering
        publish()
    }

    override fun onPositionJumped() {
        seekTargetMs = null
        ready = true
        publish()
    }

    // The queue itself

    /** Makes the song at [index] the current one. Moving on puts the song you left in [history]. */
    private fun moveTo(index: Int, addToHistory: Boolean, wentBack: Boolean = false) {
        val left = items.getOrNull(currentIndex)
        currentIndex = index
        if (addToHistory && left != null) {
            history.addLast(left)
            while (history.size > HISTORY_SIZE) history.removeFirst()
        }
        // The last song of a shuffled round started: deal a fresh random round to follow it,
        // so every round is a new order.
        if (!wentBack && shuffle && items.size > 1 && order.lastOrNull() == index) {
            order = SecureShuffleOrder.create(items.size, index)
        }
        val song = items[index].song
        durationMs = song.durationSeconds * 1000L
        scrobbler.songChanged(song.id, durationMs)
        topUpIfLow()
        continueAfterList()
    }

    /** Loads the current song into the engine, from [startMs]; it plays if [playWhenReady]. */
    private fun load(startMs: Long) {
        val item = items.getOrNull(currentIndex) ?: return
        val url = streamUrl(item.song.id)
        if (url == null) {
            error = AppError.SignedOut
            publish()
            return
        }
        error = null
        loaded = true
        ready = false
        seekTargetMs = null
        restingPositionMs = startMs
        if (!engine.load(item.key, url, startMs, playWhenReady)) {
            loaded = false
            error = AppError.Server("Zotify's audio player didn't start. Is mpv installed?")
            publish()
            return
        }
        lineUpNext()
        publish()
    }

    /** Nothing loaded: the current song waits at [restAtMs] until play. */
    private fun unload(restAtMs: Long = restingPositionMs) {
        if (loaded) engine.stop()
        loaded = false
        ready = false
        error = null
        seekTargetMs = null
        restingPositionMs = restAtMs
    }

    /** Opens the song that follows ahead of time, so it starts without a gap. */
    private fun lineUpNext() {
        if (!loaded) return
        val next = nextIndex(currentIndex, wrap = true)
        if (next < 0) {
            engine.clearLineUp()
            return
        }
        val item = items[next]
        if (engine.nextKey == item.key) return
        val url = streamUrl(item.song.id) ?: return
        engine.lineUp(item.key, url)
    }

    /** After the queue or its order changed: Up next, the lined-up song, saving and sharing. */
    private fun queueChanged() {
        refreshUpNext()
        lineUpNext()
        scheduleQueueSave()
        publish()
        sync.changed()
    }

    private fun playStateChanged() {
        publish()
        savePosition()
        sync.changed()
    }

    private fun setItems(songs: List<Song>, startIndex: Int) {
        items.clear()
        songs.mapTo(items) { QueueItem(newKey(), it) }
        currentIndex = startIndex
        order = if (shuffle) SecureShuffleOrder.create(items.size, startIndex) else IntArray(0)
        val song = items[startIndex].song
        durationMs = song.durationSeconds * 1000L
        scrobbler.songChanged(song.id, durationMs)
    }

    private fun addItems(songs: List<Song>) {
        if (songs.isEmpty()) return
        val from = items.size
        songs.mapTo(items) { QueueItem(newKey(), it) }
        if (shuffle) order = SecureShuffleOrder.withAdded(order, from, songs.size)
        queueChanged()
    }

    private fun insertAt(index: Int, item: QueueItem) {
        items.add(index, item)
        if (index <= currentIndex) currentIndex++
        if (shuffle) order = order.map { if (it >= index) it + 1 else it }.toIntArray() + index
    }

    private fun removeAt(index: Int) {
        items.removeAt(index)
        if (index < currentIndex) currentIndex--
        if (shuffle) order = order.filter { it != index }.map { if (it > index) it - 1 else it }.toIntArray()
    }

    private fun moveItem(from: Int, to: Int) {
        val current = items[currentIndex]
        items.add(to, items.removeAt(from))
        currentIndex = items.indexOf(current)
    }

    private fun keepOnlyCurrent() {
        val current = items.getOrNull(currentIndex) ?: return
        items.clear()
        items.add(current)
        currentIndex = 0
        order = if (shuffle) intArrayOf(0) else IntArray(0)
    }

    /** The queue's indices in play order. */
    private fun playOrder(): IntArray = if (shuffle) order else IntArray(items.size) { it }

    /** The index after [index] in play order; with [wrap], the first one after the last. -1 if none. */
    private fun nextIndex(index: Int, wrap: Boolean): Int {
        if (items.isEmpty()) return -1
        val playOrder = playOrder()
        val at = playOrder.indexOf(index)
        return when {
            at < 0 -> -1
            at + 1 < playOrder.size -> playOrder[at + 1]
            wrap -> playOrder[0]
            else -> -1
        }
    }

    /**
     * Makes [item] the song that comes right before the current one and returns its index, so
     * playing it and then pressing next returns to the current song. Usually it's already
     * there; otherwise it's moved (or added back, if it has left the queue). Null if [item] is
     * the current song.
     */
    private fun placeBefore(item: QueueItem): Int? {
        val current = items[currentIndex]
        if (item.song.id == current.song.id) return null
        val playOrder = playOrder()
        val at = playOrder.indexOf(currentIndex)
        val before = if (at > 0) playOrder[at - 1] else -1
        if (before >= 0 && items[before].song.id == item.song.id) return before

        val found = items.indexOfFirst { it.song.id == item.song.id }.takeIf { it >= 0 }
        if (!shuffle) {
            // In order: move it in front of the current song.
            return when {
                found == null -> {
                    insertAt(currentIndex, QueueItem(newKey(), item.song))
                    currentIndex - 1
                }
                else -> {
                    moveItem(found, if (found < currentIndex) currentIndex - 1 else currentIndex)
                    currentIndex - 1
                }
            }
        }
        // Shuffled: the queue stays as it is; only the play order changes, putting the
        // song just before the current one.
        val index = found ?: run {
            items.add(QueueItem(newKey(), item.song))
            items.size - 1
        }
        val newOrder = order.filter { it != index }.toMutableList()
        newOrder.add(newOrder.indexOf(currentIndex), index)
        order = newOrder.toIntArray()
        return index
    }

    /** Works out [upNext] again (after anything that changes the queue or its order). */
    private fun refreshUpNext() {
        if (items.isEmpty() || currentIndex < 0) {
            _upNext.value = emptyList()
            return
        }
        val playOrder = playOrder()
        val at = playOrder.indexOf(currentIndex)
        _upNext.value = (at + 1 until playOrder.size).map { place ->
            val index = playOrder[place]
            QueueEntry(items[index].key, index, items[index].song)
        }
    }

    /** A new queue is starting: stop anything still being fetched for the old one. */
    private fun begin(source: QueueSource) {
        touched = true
        startJob?.cancel()
        fetchJob?.cancel()
        _starting.value = false
        _source.value = source
        history.clear()
    }

    private fun startPlayback() {
        cancelPendingPlay()
        playWhenReady = true
        load(startMs = 0L)
        queueChanged()
        playStateChanged()
    }

    /** When only a few songs are left before the queue would loop, fetch more. */
    private fun topUpIfLow() {
        val source = _source.value as? QueueSource.Library ?: return
        if (source.endReached || fetchJob?.isActive == true || items.isEmpty()) return
        if (songsLeft() >= LOW_WATER) return
        val random = shuffle || source.random
        fetchJob = scope.launch {
            try {
                val queued = items.mapTo(HashSet(items.size * 2)) { it.song.id }
                val songs = fetchBatch(source, random, exclude = queued)
                if (songs.isEmpty()) {
                    // Everything is queued already: the queue just loops (reshuffled each round).
                    _source.value = (_source.value as? QueueSource.Library)?.copy(endReached = true) ?: return@launch
                    return@launch
                }
                // A very long session: drop what's been played so the queue stays light.
                if (random && items.size > MAX_QUEUE) keepOnlyCurrent()
                addItems(songs)
            } catch (e: AppErrorException) {
                System.err.println("Couldn't top up the queue: ${e.error.title}")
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
        if (_source.value !is QueueSource.WholeList) return
        if (fetchJob?.isActive == true || items.isEmpty()) return
        if (shuffle && items.size > 1) return
        if (songsLeft() >= LIST_END_WATER) return
        fetchJob = scope.launch {
            try {
                val queued = items.mapTo(HashSet(items.size * 2)) { it.song.id }
                val songs = repository.randomSongs(BATCH_SIZE).filter { it.id !in queued }.distinctBy { it.id }
                if (songs.isEmpty() || _source.value !is QueueSource.WholeList) return@launch
                _source.value = QueueSource.Library(genre = null, random = true)
                addItems(songs)
            } catch (e: AppErrorException) {
                // The list goes round again for now; this is tried again at the next song.
                System.err.println("Couldn't fetch songs to follow the list: ${e.error.title}")
            }
        }
    }

    /**
     * The next batch for [source], leaving out songs in [exclude]: random songs when
     * [random] is on, otherwise the next page in order. After the last page it wraps back
     * to the start, so songs before where you began get their turn too.
     */
    private suspend fun fetchBatch(source: QueueSource.Library, random: Boolean, exclude: Set<String>): List<Song> {
        if (random) {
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
    private fun songsLeft(): Int {
        val playOrder = playOrder()
        val at = playOrder.indexOf(currentIndex)
        return if (at < 0) 0 else minOf(LOW_WATER, playOrder.size - 1 - at)
    }

    // Saving

    /** Puts back the saved queue, paused, if nothing has been played yet. */
    private fun restore() {
        restoreJob = scope.launch {
            val (queue, position) = store.load() ?: return@launch
            if (touched || items.isNotEmpty() || queue.songs.isEmpty()) return@launch
            val found = position?.let { saved ->
                saved.index.takeIf { queue.songs.getOrNull(it)?.id == saved.songId }
                    ?: queue.songs.indexOfFirst { it.id == saved.songId }.takeIf { it >= 0 }
            }
            // The time belongs to the saved song: if that song isn't in the queue, start from the top.
            val index = found ?: 0
            _source.value = queue.source
            shuffle = queue.shuffle
            setItems(queue.songs, index)
            restingPositionMs = if (found != null) position?.positionMs ?: 0L else 0L
            // "Previous" still knows what played before (songs that have left the queue are skipped).
            val byId = items.associateBy { it.song.id }
            history.clear()
            position?.history?.mapNotNullTo(history) { byId[it] }
            refreshUpNext()
            publish()
            // Not loaded: nothing streams until you press play (which also tops the queue up).
        }
    }

    /**
     * Saves everything now: the queue too, if it changed and is still waiting to be saved.
     * Called when Zotify closes or the window goes away.
     */
    fun save() {
        if (queueSavePending) {
            saveQueueJob?.cancel()
            saveQueueJob = scope.launch { writeQueue() }
        } else {
            savePosition()
            sync.flush()
        }
    }

    /** Saves the queue and position now, waiting until they're written (Zotify is quitting). */
    suspend fun saveNow() {
        saveQueueJob?.cancel()
        if (queueSavePending) writeQueue() else savePosition()
    }

    /** Saves the queue a moment after it changes (changes often come in bursts). */
    private fun scheduleQueueSave() {
        queueSavePending = true
        saveQueueJob?.cancel()
        saveQueueJob = scope.launch {
            delay(800)
            writeQueue()
        }
    }

    /** Writes the queue, then the position in it, so the position on disk always matches the queue on disk. */
    private suspend fun writeQueue() {
        if (items.isEmpty()) {
            store.clear()
            queueSavePending = false
            return
        }
        val songs = items.map { it.song }
        val position = positionOf()
        store.saveQueue(SavedQueue(songs, shuffle, _source.value))
        position?.let { withContext(Dispatchers.IO) { store.savePosition(it) } }
        queueSavePending = false
        // Anything that moved while it was being written.
        savePosition()
        sync.changed()
    }

    /** Remembers where you are (unless the queue is about to be saved, which saves this with it). */
    private fun savePosition() {
        if (queueSavePending) return
        positionOf()?.let(store::savePosition)
    }

    private fun positionOf(): SavedPosition? {
        val item = items.getOrNull(currentIndex) ?: return null
        return SavedPosition(
            songId = item.song.id,
            index = currentIndex,
            positionMs = positionMs(),
            history = history.map { it.song.id },
        )
    }

    // What the screen shows

    private fun publish() {
        val item = items.getOrNull(currentIndex)
        val isPlaying = playWhenReady && loaded && ready && !buffering && error == null
        val next = nextIndex(currentIndex, wrap = true).takeIf { it >= 0 }?.let { items[it] }
        _state.value = PlayerState(
            nowPlaying = item?.song?.let { NowPlaying(it.id, it.title, it.artist, it.coverArtId) },
            playWhenReady = playWhenReady,
            isPlaying = isPlaying,
            isBuffering = playWhenReady && error == null && (!ready || buffering),
            hasNext = next != null,
            shuffle = shuffle,
            error = error,
            nextCoverArtId = next?.song?.coverArtId,
            previousCoverArtId = history.lastOrNull()?.song?.coverArtId,
            positionMs = positionMs(),
            positionAtMs = System.nanoTime() / 1_000_000,
            durationMs = durationMs,
        )
        if (isPlaying != wasPlaying) {
            wasPlaying = isPlaying
            scrobbler.playingChanged(isPlaying)
            if (isPlaying) startPositionSaver() else positionJob?.cancel()
        }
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

    private var lastKey = 0L

    private fun newKey(): Long = ++lastKey

    private companion object {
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
