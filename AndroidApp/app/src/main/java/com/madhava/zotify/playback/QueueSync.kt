package com.madhava.zotify.playback

// The desktop app's Rust port (DesktopNative/crates/zotify-core/src/sync/) speaks the same
// messages and notes: keep the two compatible.

import com.madhava.zotify.data.AppErrorException
import com.madhava.zotify.data.Credentials
import com.madhava.zotify.data.MusicRepository
import com.madhava.zotify.data.Song
import java.io.File
import java.security.MessageDigest
import java.util.UUID
import kotlin.math.abs
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive

/** The queue as this device has it, for [QueueSync]. Indices point into [itemIds]. */
class QueueSnapshot(
    /** Songs played before the current one, oldest first ("previous" goes back through them). */
    val historyIds: List<String>,
    /** The queue in its own (unshuffled) order. */
    val itemIds: List<String>,
    val currentIndex: Int,
    /** With shuffle on, the order songs play in; null plays [itemIds] in order. */
    val playOrder: IntArray?,
    val shuffle: Boolean,
    val source: QueueSource,
    val positionMs: Long,
    /** Playing, or about to (play was pressed). */
    val playing: Boolean,
)

/** A queue from another device, to be put in place here. */
class RemoteQueue(
    val history: List<Song>,
    val items: List<Song>,
    val currentIndex: Int,
    val playOrder: IntArray?,
    val shuffle: Boolean,
    val source: QueueSource,
    /** Where to be in the current song; null: stay where you are (the same song, playing here). */
    val positionMs: Long?,
)

/** What [QueueSync] needs from the device's queue. Called on the queue's own thread. */
interface QueueSyncHost {
    /** The queue now, or null if it's empty (or there's no player yet). */
    fun syncSnapshot(): QueueSnapshot?

    /** The songs in the queue and its history, to send to another device. */
    fun syncSongs(): Collection<Song>

    /**
     * Puts [remote] in place. [keepPlaying]: music plays here and carries on (the current song
     * isn't interrupted if it stays the same). Otherwise it's put in place paused, with no
     * audio loaded. Returns false (changing nothing) if it can't be now.
     */
    fun applyQueue(remote: RemoteQueue, keepPlaying: Boolean): Boolean

    /** Shows where another device is in the current song (this one is paused). */
    fun followPosition(positionMs: Long)

    /** Another of your devices started playing: pause here, and let go of the audio. */
    fun pauseForOtherDevice()
}

/**
 * One queue for all your devices (handoff): what you play, Up next, shuffle and the position
 * are the same everywhere; one device plays at a time.
 *
 * - **Live**: devices linked over Tailscale ([DeviceLink]) send each other every change at once.
 *   A device that isn't playing follows the one that is (its song and position), and any
 *   change made on it (Up next, next, a seek) goes to the device that plays. Pressing play
 *   takes the music over; the other device pauses.
 * - **Kept on the server** too, for devices that start later or can't link: the queue goes into
 *   the server's play queue (savePlayQueueByIndex: the songs played before, up to
 *   [HISTORY_SIZE], the current one, then the rest in play order), and a bookmark on the current
 *   song carries the rest as a note: [PREFIX] + JSON (a [Note]). Other bookmarks are untouched.
 * - Every change is a new revision ([Note.rev]): the newest wins, whichever way it arrives.
 * - Only online listening is shared; changes made with no connection stay on that device
 *   unless nothing newer happened elsewhere meanwhile.
 * - Players also tell the server their state ([MusicRepository.reportPlayback]); that never
 *   counts as a play (the Scrobbler does that).
 */
class QueueSync(
    private val repository: MusicRepository,
    /** This app's client name ("c" on every request): the name other devices see it by. */
    private val clientName: String,
    directory: File,
    /** Runs on the queue's own thread (the main thread). */
    private val scope: CoroutineScope,
    credentials: () -> Credentials?,
    /** Listens for your other devices (the laptop); otherwise connects to them (the phone). */
    private val listens: Boolean,
    private val log: (String) -> Unit,
) {
    var host: QueueSyncHost? = null

    private val stateFile = File(directory, "sync.json")
    private val json = Json { ignoreUnknownKeys = true; encodeDefaults = false }
    private var state: SyncState = load() ?: SyncState(device = UUID.randomUUID().toString()).also(::write)

    private val link = DeviceLink(scope, state.device, clientName, credentials, log)

    /** One server conversation at a time. */
    private val mutex = Mutex()

    /** The device's own queue is back and the server has been asked: changes are shared. */
    private var started = false
    /** Another device's state is being put in place: what that changes here isn't new. */
    private var applying = false
    /** Someone is looking (the app is open). */
    private var watched = false

    /** Where the shared song is: [anchorPos] at [anchorAt] (elapsed ms); it moves while someone plays. */
    private var anchorPos = 0L
    private var anchorAt = 0L
    /** The shared song's length (ms), for following it. */
    private var currentLengthMs = 0L

    /** When playing started here (wall clock), to tell which device started last. */
    private var playingSince = 0L
    private var wasPlaying = false

    /**
     * Restarted after stopping while it played (killed): a linked device may know how far it
     * got. Completed when one says, or given up after [RECOVER_MS].
     */
    private var recovering: CompletableDeferred<Unit>? = null

    /** When (elapsed ms) another device's state last came in (see [verifyNow]). */
    private var otherNoteAt = Long.MIN_VALUE / 2

    /** When (elapsed ms) the link to the device playing the shared song closed, since its last state. */
    private var playerLostAt: Long? = null

    /** The last time the server answered (elapsed ms). */
    private var confirmedAt = Long.MIN_VALUE / 2
    private var reported: Reported? = null

    /** This device's newest note that the server doesn't have yet. */
    private var outbox: Outgoing? = null
    private var writeJob: Job? = null
    private var writeAgain = false
    private var writeFailures = 0

    private var startJob: Job? = null
    private var verifyJob: Job? = null
    private var evaluateJob: Job? = null
    private var evaluateSeek = false
    private var loopJob: Job? = null

    /** A state from a linked device that came before this device was ready for it. */
    private var waitingLinkState: (() -> Unit)? = null

    init {
        state.known?.let { known ->
            anchorPos = known.pos
            anchorAt = elapsed() - (System.currentTimeMillis() - known.at).coerceAtLeast(0L)
        }
        link.onState = ::linkState
        link.onConnected = {
            sendToLink()
            // So a device that wasn't linked when something changed here catches up.
            if (state.libraryAt > 0L) link.sendLibrary(LibraryChange(state.libraryAt, likes = true, playlists = true))
        }
        link.onLibrary = ::libraryFromLink
        link.onDisconnected = { peer ->
            scope.launch {
                if (!wasPlaying && state.known?.note?.player == peer && playerLostAt == null) playerLostAt = elapsed()
            }
        }
        link.setPeers(state.links.values)
        if (listens) link.listen()
    }

    // What the device calls

    /**
     * The device's queue is back (the app started, or the player came back): catch up with
     * your other devices, then share changes made here.
     */
    fun start() {
        started = false
        startJob?.cancel()
        startJob = scope.launch {
            withTimeoutOrNull(START_PULL_MS) { pullNow() }
            started = true
            absorbRestore()
            waitingLinkState?.let {
                waitingLinkState = null
                it()
            }
            update()
            evaluate(seek = false)
        }
    }

    /**
     * Likes or playlists changed on another device: reload them ([LibraryChange.song]: a single
     * like or unlike, which can be shown at once).
     */
    var onLibraryChanged: ((LibraryChange) -> Unit)? = null

    /** Likes ([likes]) or playlists ([playlists]) were changed here and saved: tells linked devices. */
    fun libraryChanged(likes: Boolean = false, playlists: Boolean = false, song: String? = null, liked: Boolean = false) {
        val at = maxOf(System.currentTimeMillis(), state.libraryAt + 1)
        setState(state.copy(libraryAt = at))
        link.sendLibrary(LibraryChange(at, likes, playlists, song, liked))
    }

    private fun libraryFromLink(peer: String, change: LibraryChange) {
        if (peer == state.device || change.at <= (state.librarySeen[peer] ?: 0L)) return
        setState(state.copy(librarySeen = state.librarySeen + (peer to change.at)))
        onLibraryChanged?.invoke(change)
    }

    /**
     * Another device plays and this one follows it: next and previous here skip there (play
     * still moves the music here).
     */
    fun otherDevicePlays(): Boolean = followingPlayer()

    /** Coming to the front: catch up with your other devices. */
    fun pull() {
        scope.launch { pullNow() }
    }

    /** Whether someone is looking at this device (the app is open). */
    fun setWatched(watched: Boolean) {
        if (this.watched == watched) return
        this.watched = watched
        update()
        if (watched) {
            link.retryNow()
            followNow()
        }
    }

    /**
     * Something may have changed here (the queue, the song, play/pause, a [seek]): shares it if
     * it's new. Cheap when nothing changed. Changes made together are shared together.
     */
    fun changed(seek: Boolean = false) {
        if (!started || applying) return
        evaluateSeek = evaluateSeek || seek
        if (evaluateJob?.isActive == true) return
        // On the next turn of the main thread, so a skip and a play count as one change.
        evaluateJob = scope.launch(Dispatchers.Main) {
            val wasSeek = evaluateSeek
            evaluateSeek = false
            evaluate(wasSeek)
        }
    }

    /** Sends anything waiting now (the app is going to the background or closing). */
    fun flush() {
        if (!started || applying) return
        evaluate(seek = false)
    }

    /** Play was pressed: first catch up with your other devices (waits at most [timeoutMs]). */
    suspend fun beforePlay(timeoutMs: Long = 2_000) {
        // A live link keeps this device up to date; otherwise ask the server.
        if (!link.live && elapsed() - confirmedAt >= FRESH_MS) {
            withTimeoutOrNull(timeoutMs) { pullNow() }
        }
        followNow()
    }

    /** The player went away (the phone's player service stopped). */
    fun stopped() {
        startJob?.cancel()
        recovering = null
        started = false
        wasPlaying = false
        reportStopped()
        update()
    }

    /**
     * The app is quitting: sends what's still waiting and says playback stopped, waiting at
     * most [timeoutMs] for the server.
     */
    suspend fun finish(timeoutMs: Long = 2_000) {
        flush()
        startJob?.cancel()
        recovering = null
        started = false
        wasPlaying = false
        update()
        withTimeoutOrNull(timeoutMs) {
            writeJob?.join()
            if (outbox != null) mutex.withLock { writeNow() }
            reportStopped()?.join()
        }
        link.close()
    }

    /** Signed out: forget what was shared (this device's id stays). */
    fun reset() {
        reportStopped()
        startJob?.cancel()
        started = false
        wasPlaying = false
        outbox = null
        writeJob?.cancel()
        verifyJob?.cancel()
        waitingLinkState = null
        recovering = null
        playerLostAt = null
        setState(SyncState(device = state.device))
        // Linked devices proved they knew the old login, not necessarily the next one.
        link.disconnectAll()
        update()
    }

    // Deciding what's new here

    private fun evaluate(seek: Boolean) {
        if (!started || applying) return
        val snapshot = host?.syncSnapshot() ?: return
        if (snapshot.playing && !wasPlaying) playingSince = System.currentTimeMillis()
        val playingChanged = snapshot.playing != wasPlaying
        wasPlaying = snapshot.playing
        report(snapshot)
        recovering?.let { waiting ->
            // Restarted, finding out where it stopped: that comes first, unless it plays again.
            if (!snapshot.playing) {
                if (playingChanged) update()
                return
            }
            recovering = null
            waiting.complete(Unit)
        }
        if (differs(snapshot, seek)) publish(snapshot, seek)
        // After sending: pausing with the app closed ends the link, and "paused" goes out first.
        if (playingChanged) update()
    }

    /** Whether [snapshot] is something the other devices don't have yet. */
    private fun differs(snapshot: QueueSnapshot, seek: Boolean): Boolean {
        val known = state.known ?: return true
        // Another device's queue that couldn't be put in place here: only playing replaces it.
        if (!known.applied) return snapshot.playing
        if (keyOf(snapshot) != known.key) return true
        if (snapshot.playing != (known.note.player == state.device)) return true
        val expected = expectedPosition()
        if (snapshot.playing) {
            return elapsed() - anchorAt >= REFRESH_MS || abs(snapshot.positionMs - expected) > SEEK_SLACK_MS
        }
        return seek && abs(snapshot.positionMs - expected) > POSITION_SLACK_MS
    }

    /** Sends this device's state as the newest: to linked devices at once, and to the server. */
    private fun publish(snapshot: QueueSnapshot, seek: Boolean) {
        val knownState = state.known?.takeIf { it.applied }
        val known = knownState?.note
        val songId = snapshot.itemIds[snapshot.currentIndex]
        // Not playing here while another device plays: a change made here goes to that one.
        val otherPlayer = known?.takeIf { !snapshot.playing && it.player != null && it.player != state.device }
        // On the song the other device plays, that device's position stands (unless you moved it);
        // another song starts where it is here.
        val position = if (otherPlayer != null && !seek && knownState.songId == songId) expectedPosition() else snapshot.positionMs
        val layout = layoutOf(snapshot)
        val now = System.currentTimeMillis()
        val note = Note(
            rev = state.rev + 1,
            by = state.device,
            name = clientName,
            at = now,
            pos = position,
            player = if (snapshot.playing) state.device else otherPlayer?.player,
            playerName = if (snapshot.playing) clientName else otherPlayer?.playerName,
            since = if (snapshot.playing) playingSince else otherPlayer?.since ?: 0L,
            stamp = layout.stamp,
            shuffle = snapshot.shuffle,
            source = snapshot.source,
            list = layout.list,
            up = layout.upNext,
            links = linksToShare(),
        )
        anchorPos = position
        anchorAt = elapsed()
        playerLostAt = null
        setState(state.copy(rev = note.rev, known = Known(note, keyOf(snapshot), applied = true, pos = position, at = now, songId = songId)))
        outbox = Outgoing(note, layout)
        sendToLink()
        requestWrite()
        update()
    }

    /**
     * Right after the device's own queue came back: whatever restoring it changed (it can't
     * be quite the same) is not news. Only what's done from now on is shared.
     */
    private fun absorbRestore() {
        val snapshot = host?.syncSnapshot() ?: return
        val known = state.known
        if (known == null) {
            publish(snapshot, seek = false)
            return
        }
        if (!known.applied || snapshot.playing) return
        val wasPlayer = known.note.player == state.device
        val key = keyOf(snapshot)
        if (key == known.key && !wasPlayer) return
        if (wasPlayer) {
            // This device was playing when it stopped (killed, or the player went away): it isn't
            // any more. A linked device may know how far it got; ask it briefly, then say so.
            if (state.links.keys.none { it != state.device }) {
                publish(snapshot, seek = false)
                return
            }
            val waiting = CompletableDeferred<Unit>()
            recovering = waiting
            update()
            link.retryNow()
            scope.launch {
                withTimeoutOrNull(RECOVER_MS) { waiting.await() }
                if (recovering === waiting) recovering = null
                update()
                val now = host?.syncSnapshot() ?: return@launch
                // Still the note from before (no newer state came in), and not playing again.
                if (state.known?.note?.player == state.device && !now.playing && !wasPlaying) publish(now, seek = false)
            }
            return
        }
        if (layoutOf(snapshot).stamp != known.note.stamp) {
            // The queue saved here isn't the shared one it last had (closed before saving it):
            // take the shared one again, rather than show something the other devices don't.
            setState(state.copy(known = known.copy(applied = false)))
            val note = known.note
            scope.launch { receive(note, serverReceivedAt(note)) { serverQueue(note) } }
            return
        }
        setState(state.copy(known = known.copy(key = key)))
    }

    // Taking in another device's state

    /** A state from a linked device (songs null: some are missing, so the server's are used). */
    private fun linkState(peer: String, text: String, songs: List<Song>?, currentIndex: Int, ageMs: Long) {
        val note = parse(text) ?: return
        learnLinks(note)
        if (note.by != state.device) otherNoteAt = elapsed()
        // The note's position was true [ageMs] before it was sent (it may be an earlier note, sent again).
        val receivedAt = elapsed() - ageMs.coerceIn(0L, MAX_NOTE_AGE_MS)
        val take = {
            scope.launch {
                val waiting = recovering
                val known = state.known
                if (waiting != null && note == known?.note && note.player == state.device) {
                    // This device's own last state, as the other device last heard it play.
                    recoverPosition(note.pos + ageMs.coerceIn(0L, MAX_NOTE_AGE_MS))
                } else if (note == known?.note && known.applied && note.player == peer && peer != state.device) {
                    // The playing device, linked again, says where it is now.
                    anchorPos = note.pos
                    anchorAt = receivedAt
                    playerLostAt = null
                    followNow()
                } else {
                    receive(note, receivedAt) {
                        songs?.let { remoteOf(it, currentIndex, note) } ?: serverQueue(note)
                    }
                    scheduleVerify()
                }
                waiting?.complete(Unit)
            }
            Unit
        }
        if (!started) waitingLinkState = take else take()
    }

    /** After a restart: the song was at [positionMs] when this device stopped (a linked device's guess). */
    private fun recoverPosition(positionMs: Long) {
        val host = host ?: return
        val snapshot = host.syncSnapshot() ?: return
        if (snapshot.playing) return
        val songId = snapshot.itemIds.getOrNull(snapshot.currentIndex) ?: return
        if (songId != state.known?.songId) return
        val song = host.syncSongs().firstOrNull { it.id == songId } ?: return
        val position = clampToSong(positionMs, song)
        // Saved positions lag a little behind; only ever forward from them.
        if (position <= snapshot.positionMs) return
        log("Picking up where it stopped (${position / 1000} s)")
        applying { host.followPosition(position) }
    }

    /** Whether [note] is news here. */
    private fun wants(note: Note): Boolean {
        val known = state.known ?: return true
        return note.isNewerThan(known.note) || (note == known.note && !known.applied)
    }

    /**
     * Puts another device's [note] in place, if it's news ([receivedAt]: when its position was
     * true, elapsed ms). [queue] gets the songs.
     */
    private suspend fun receive(note: Note, receivedAt: Long, queue: suspend () -> RemoteQueue?) {
        if (!wants(note)) return
        if (note.by != state.device) otherNoteAt = elapsed()
        if (note.rev > state.rev) setState(state.copy(rev = note.rev))
        val remote = queue() ?: run {
            log("Couldn't get the queue for ${note.name}'s note")
            return
        }
        // Something newer may have arrived while the songs were fetched.
        if (!wants(note)) return
        val host = host ?: return
        val snapshot = host.syncSnapshot()
        val playingHere = snapshot?.playing == true && started
        val now = elapsed()
        val position = positionOf(note, remote, receivedAt, now)
        when {
            !playingHere -> place(note, remote, position, keepPlaying = false)
            note.player == state.device -> {
                // Changed on another device while it plays here: carry on with the change.
                val sameSong = snapshot!!.itemIds[snapshot.currentIndex] == remote.items[remote.currentIndex].id
                val seek = !sameSong || abs(position - snapshot.positionMs) > SEEK_SLACK_MS
                place(note, remote, if (seek) position else null, keepPlaying = true)
            }
            note.player != null && note.since >= playingSince -> {
                log("Playing on ${note.playerName}: pausing here")
                applying { host.pauseForOtherDevice() }
                wasPlaying = false
                reportStopped()
                place(note, remote, position, keepPlaying = false)
            }
            else -> {
                // Playing here, and since after that device's note: this device's state wins.
                if (snapshot != null) publish(snapshot, seek = false)
            }
        }
    }

    private fun place(note: Note, remote: RemoteQueue, position: Long?, keepPlaying: Boolean) {
        val host = host ?: return
        val placed = RemoteQueue(
            remote.history, remote.items, remote.currentIndex, remote.playOrder, remote.shuffle, remote.source, position,
        )
        val ok = applying { host.applyQueue(placed, keepPlaying) }
        val after = host.syncSnapshot()
        val wall = System.currentTimeMillis()
        if (!ok || after == null) {
            setState(state.copy(known = Known(note, key = "", applied = false, pos = note.pos, at = wall)))
            return
        }
        // [position] is where the song is now (worked out from [receivedAt]); null kept this device's.
        anchorPos = position ?: after.positionMs
        anchorAt = elapsed()
        playerLostAt = null
        currentLengthMs = remote.items[remote.currentIndex].durationSeconds * 1000L
        setState(
            state.copy(
                known = Known(note, keyOf(after), applied = true, pos = anchorPos, at = wall, songId = after.itemIds[after.currentIndex]),
            ),
        )
        log("Now in step with ${note.name}")
        update()
    }

    /** Where the [note]'s song is now: its position, moved on by the time since if it plays. */
    private fun positionOf(note: Note, remote: RemoteQueue, receivedAt: Long, now: Long): Long {
        val position = note.pos + if (note.player != null) now - receivedAt else 0L
        return clampToSong(position, remote.items[remote.currentIndex])
    }

    private fun clampToSong(position: Long, song: Song): Long {
        val lengthMs = song.durationSeconds * 1000L
        return if (lengthMs > END_MARGIN_MS) position.coerceIn(0L, lengthMs - END_MARGIN_MS) else position.coerceAtLeast(0L)
    }

    /**
     * Where the shared song is now (moving on while a device plays it). If the link to that
     * device closed, it stops moving on: at the moment it closed ([whenGone]) or a moment after.
     */
    private fun expectedPosition(whenGone: Boolean = false): Long {
        val note = state.known?.note ?: return anchorPos
        val player = note.player ?: return anchorPos
        var until = elapsed()
        if (player != state.device) {
            playerLostAt?.let { lost -> until = minOf(until, lost + if (whenGone) 0L else LINK_GONE_GRACE_MS) }
        }
        return anchorPos + (until - anchorAt).coerceAtLeast(0L)
    }

    /** Following another device that plays: show where it is now. */
    private fun followNow() {
        if (!followingPlayer()) return
        val host = host ?: return
        val snapshot = host.syncSnapshot() ?: return
        // Only on the song the other device plays (a song chosen here starts where it is).
        if (snapshot.itemIds.getOrNull(snapshot.currentIndex) != state.known?.songId) return
        val length = currentLengthMs
        val expected = expectedPosition()
        val position = if (length > END_MARGIN_MS) expected.coerceIn(0L, length - END_MARGIN_MS) else expected.coerceAtLeast(0L)
        if (abs(position - snapshot.positionMs) < 250) return
        applying { host.followPosition(position) }
    }

    /** This device isn't playing, and follows another device that is (and is still heard from). */
    private fun followingPlayer(): Boolean {
        if (!started || wasPlaying) return false
        val known = state.known?.takeIf { it.applied } ?: return false
        val player = known.note.player ?: return false
        if (player == state.device) return false
        if (link.isLive(player)) return true
        // The link to it closed since its last state (e.g. the app was killed): it isn't heard any
        // more, so stop moving on after a moment (it sends its state again if it comes back).
        playerLostAt?.let { lost -> return elapsed() - lost < LINK_GONE_GRACE_MS }
        if (link.isLive(player)) return true
        // Heard from lately (a player refreshes its note every minute).
        return System.currentTimeMillis() - known.note.at < REFRESH_MS + STALE_GRACE_MS
    }

    private inline fun <T> applying(block: () -> T): T {
        val before = applying
        applying = true
        try {
            return block()
        } finally {
            applying = before
        }
    }

    // The link

    /** Sends this device's current state to linked devices (when it's in place here). */
    private fun sendToLink() {
        if (!link.connected) return
        val known = state.known?.takeIf { it.applied } ?: return
        val host = host ?: return
        val snapshot = host.syncSnapshot() ?: return
        val layout = layoutOf(snapshot)
        if (layout.stamp != known.note.stamp) return
        val songs = HashMap<String, Song>()
        for (song in host.syncSongs()) songs[song.id] = song
        // A note naming this device as playing while it doesn't is from before it stopped
        // (restarted): it says where it is once it knows.
        val player = known.note.player
        if (player == state.device && !snapshot.playing) return
        // How far the song has moved on since the note's position (while a device plays it; one
        // it lost the link to: until then).
        val now = if (snapshot.playing) snapshot.positionMs else expectedPosition(whenGone = true)
        val age = if (player != null) (now - known.note.pos).coerceAtLeast(0L) else 0L
        link.send(json.encodeToString(Note.serializer(), known.note), layout.ids, layout.currentIndex, songs, age)
    }

    private fun learnLinks(note: Note) {
        val learned = note.links.filterKeys { it != state.device }
        if (learned.isEmpty() || state.links.entries.containsAll(learned.entries)) return
        setState(state.copy(links = state.links + learned))
        link.setPeers(state.links.values)
        link.retryNow()
    }

    private fun linksToShare(): Map<String, String> {
        val own = if (listens) link.address else null
        return if (own != null) state.links + (state.device to own) else state.links
    }

    // Background work

    /** Starts or stops the link and the regular checks, as playing and watching change. */
    private fun update() {
        if (!listens) link.setWanted(started && (watched || wasPlaying || recovering != null))
        val needed = started && (watched || wasPlaying)
        if (!needed) {
            loopJob?.cancel()
            loopJob = null
            return
        }
        if (loopJob?.isActive == true) return
        loopJob = scope.launch {
            var lastCheck = elapsed()
            var lastServer = elapsed()
            while (isActive) {
                delay(if (watched) TICK_MS else SLOW_TICK_MS)
                val now = elapsed()
                if (watched) followNow()
                if (wasPlaying && now - lastCheck >= CHECK_MS) {
                    lastCheck = now
                    evaluate(seek = false)
                }
                // Without a link, the server is how changes elsewhere are heard of.
                val serverEvery = if (wasPlaying) SERVER_CHECK_PLAYING_MS else SERVER_CHECK_WATCHED_MS
                if (!link.live && now - lastServer >= serverEvery && !mutex.isLocked) {
                    lastServer = now
                    pullNow()
                }
            }
        }
    }

    // The server

    /** Reads the newest note on the server and takes it in if it's news. */
    private suspend fun pullNow() = mutex.withLock {
        val marks = sidecars() ?: return@withLock
        confirmedAt = elapsed()
        val notes = marks.mapNotNull { it.note }
        for (note in notes) learnLinks(note)
        val newest = notes.maxWithOrNull(NOTE_ORDER)
        when {
            newest != null && wants(newest) -> receive(newest, serverReceivedAt(newest)) { serverQueue(newest) }
            newest == null && started -> host?.syncSnapshot()?.let { publish(it, seek = false) }
            outbox != null -> requestWrite()
        }
        announce(marks)
    }

    /** The laptop makes sure the newest note says where it listens, so the phone can link. */
    private suspend fun announce(marks: List<Mark>) {
        if (!listens) return
        val own = link.address ?: return
        val mark = marks.filter { it.note != null }.maxWithOrNull(compareBy(NOTE_ORDER) { it.note!! }) ?: return
        val note = mark.note!!
        if (note.links[state.device] == own || outbox != null) return
        val updated = note.copy(links = note.links + (state.device to own))
        send { repository.saveBookmark(mark.songId, note.pos, PREFIX + json.encodeToString(Note.serializer(), updated)) }
    }

    private fun requestWrite() {
        writeAgain = true
        if (writeJob?.isActive == true) return
        writeJob = scope.launch {
            while (writeAgain) {
                writeAgain = false
                val ok = mutex.withLock { writeNow() }
                if (!ok) {
                    // The server can't be reached: try again a little later (if it's still news then).
                    writeFailures++
                    delay(RETRY_MS[(writeFailures - 1).coerceAtMost(RETRY_MS.size - 1)])
                    writeAgain = outbox != null
                } else {
                    writeFailures = 0
                }
            }
        }
    }

    /** Puts [outbox] on the server unless something newer is there. False: the server can't be reached. */
    private suspend fun writeNow(): Boolean {
        val out = outbox ?: return true
        val marks = sidecars() ?: return false
        confirmedAt = elapsed()
        val newest = marks.mapNotNull { it.note }.maxWithOrNull(NOTE_ORDER)
        if (newest != null && newest == out.note) {
            if (outbox === out) outbox = null
            return true
        }
        if (newest != null && newest.isNewerThan(out.note)) {
            // Something newer is on the server: this note is out of date.
            if (outbox === out) outbox = null
            if (wants(newest)) receive(newest, serverReceivedAt(newest)) { serverQueue(newest) }
            return true
        }
        if (!put(out.note, out.layout, marks, newest)) return false
        if (outbox === out) outbox = null
        scheduleVerify()
        return true
    }

    /** Writes [note] (with its [layout]) as the server's state, replacing every other note. */
    private suspend fun put(note: Note, layout: Layout, marks: List<Mark>, newest: Note?, queueToo: Boolean = false): Boolean {
        val current = layout.ids[layout.currentIndex]
        return send {
            if (queueToo || newest?.stamp != note.stamp || marks.count { it.note != null } > 1) {
                repository.saveServerQueue(layout.ids, layout.currentIndex, note.pos)
            }
            repository.saveBookmark(current, note.pos, PREFIX + json.encodeToString(Note.serializer(), note))
            for (old in marks) if (old.songId != current) repository.deleteBookmark(old.songId)
        }
    }

    /** Checks the server a moment after changes, in case two devices wrote at once. */
    private fun scheduleVerify() {
        verifyJob?.cancel()
        verifyJob = scope.launch {
            delay(VERIFY_MS)
            mutex.withLock { verifyNow() }
        }
    }

    /**
     * Two devices writing at the same moment can leave the server with the older state (the
     * devices themselves agree, over the link). The newest state known here is put back then.
     */
    private suspend fun verifyNow() {
        if (outbox != null) return // A write is on its way anyway.
        val known = state.known?.takeIf { it.applied } ?: return
        val marks = sidecars() ?: return
        confirmedAt = elapsed()
        val newest = marks.mapNotNull { it.note }.maxWithOrNull(NOTE_ORDER)
        if (newest != null && newest.isNewerThan(known.note)) {
            if (wants(newest)) receive(newest, serverReceivedAt(newest)) { serverQueue(newest) }
            return
        }
        val notesMatch = newest != null && NOTE_ORDER.compare(newest, known.note) == 0 && newest.stamp == known.note.stamp &&
            marks.size == 1
        // Two devices writing at the same moment can also leave one's note with the other's
        // queue: checked when another device's state came in just now.
        val queueMismatch = notesMatch && elapsed() - otherNoteAt < RACE_WINDOW_MS &&
            fetch { repository.serverQueue() }?.let { stampOf(it.songs.map { song -> song.id }, it.currentIndex) != known.note.stamp } == true
        if (notesMatch && !queueMismatch) return
        val snapshot = host?.syncSnapshot() ?: return
        val layout = layoutOf(snapshot)
        if (layout.stamp != known.note.stamp) return // Changed here since: that's being sent.
        log("The server had an older state; putting the newest back")
        put(known.note, layout, marks, newest, queueToo = queueMismatch)
    }

    /** When a server note's position was true, in elapsed ms (from its time stamp). */
    private fun serverReceivedAt(note: Note): Long =
        elapsed() - (System.currentTimeMillis() - note.at).coerceIn(0L, MAX_NOTE_AGE_MS)

    /** The server's queue for [note]; tried again a few times if it's mid-change. */
    private suspend fun serverQueue(note: Note): RemoteQueue? {
        repeat(QUEUE_TRIES) { attempt ->
            val queue = fetch { repository.serverQueue() } ?: return null
            remoteOf(queue.songs, queue.currentIndex, note)?.let { return it }
            if (attempt < QUEUE_TRIES - 1) delay(QUEUE_RETRY_MS)
        }
        log("The server's queue doesn't match ${note.name}'s note")
        return null
    }

    // Reporting play state

    private fun report(snapshot: QueueSnapshot) {
        val songId = snapshot.itemIds.getOrNull(snapshot.currentIndex) ?: return
        val now = elapsed()
        val last = reported
        val expected = last?.let { if (it.playing) it.positionMs + (now - it.at) else it.positionMs }
        val same = last != null && last.songId == songId && last.playing == snapshot.playing &&
            expected != null && abs(snapshot.positionMs - expected) <= SEEK_SLACK_MS
        if (same) return
        // Paused on a song that never played here (e.g. one followed): nothing to tell.
        if (!snapshot.playing && last?.playing != true) return
        reported = Reported(songId, snapshot.playing, snapshot.positionMs, now)
        val stateName = if (snapshot.playing) "playing" else "paused"
        scope.launch { send { repository.reportPlayback(songId, snapshot.positionMs, stateName) } }
    }

    private fun reportStopped(): Job? {
        val last = reported ?: return null
        reported = null
        return scope.launch { send { repository.reportPlayback(last.songId, last.positionMs, "stopped") } }
    }

    /** Zotify's notes among your bookmarks (older formats with a null note), or null if the server can't be reached. */
    private suspend fun sidecars(): List<Mark>? = fetch { repository.bookmarks() }?.mapNotNull { mark ->
        when {
            mark.comment.startsWith(PREFIX) -> Mark(mark.songId, parse(mark.comment.substring(PREFIX.length)))
            mark.comment.startsWith(OLD_PREFIX) -> Mark(mark.songId, null)
            else -> null
        }
    }

    private fun parse(text: String): Note? = try {
        json.decodeFromString(Note.serializer(), text)
    } catch (e: Exception) {
        null
    }

    private suspend fun <T> fetch(block: suspend () -> T): T? = try {
        block()
    } catch (e: CancellationException) {
        throw e
    } catch (e: AppErrorException) {
        log("Shared playback: ${e.error.title}")
        null
    }

    private suspend fun send(block: suspend () -> Unit): Boolean = fetch(block) != null

    // Layout on the server

    /**
     * The ids for the server: history, the current song, Up next in play order, then the rest
     * of the queue (what plays after Up next comes round again). [Layout.list] says where each
     * queue item went, so a Zotify device can rebuild the queue exactly.
     */
    private fun layoutOf(snapshot: QueueSnapshot): Layout {
        val count = snapshot.itemIds.size
        val order = snapshot.playOrder?.takeIf { it.size == count } ?: IntArray(count) { it }
        val at = order.indexOf(snapshot.currentIndex).takeIf { it >= 0 } ?: 0
        val upNext = order.copyOfRange(at + 1, count)
        val rest = order.copyOfRange(0, at)
        val history = snapshot.historyIds.takeLast(HISTORY_SIZE)
        val room = MAX_SONGS - history.size
        val placed = intArrayOf(order[at]) + upNext + rest
        val fits = placed.size <= room
        val kept = if (fits) placed else placed.copyOf(room)
        val ids = history + kept.map { snapshot.itemIds[it] }
        val list = if (fits) {
            val where = IntArray(count)
            kept.forEachIndexed { place, item -> where[item] = history.size + place }
            where.toList()
        } else {
            null
        }
        return Layout(ids, history.size, minOf(upNext.size, kept.size - 1), list, stampOf(ids, history.size))
    }

    /** Rebuilds a queue from the [songs] in the server's layout and the note that came with them. */
    private fun remoteOf(songs: List<Song>, currentIndex: Int, note: Note): RemoteQueue? {
        if (currentIndex !in songs.indices) return null
        if (stampOf(songs.map { it.id }, currentIndex) != note.stamp) return null
        val history = songs.subList(0, currentIndex)
        val list = note.list
        val valid = list != null && list.isNotEmpty() && list.all { it in currentIndex until songs.size } &&
            list.toSet().size == list.size && list.size == songs.size - currentIndex
        if (list == null || !valid) {
            // Only the play order is known: the queue as it'll play, from the current song.
            val items = songs.subList(currentIndex, songs.size)
            val order = if (note.shuffle) IntArray(items.size) { it } else null
            return RemoteQueue(history, items, 0, order, note.shuffle, note.source ?: QueueSource.WholeList(), note.pos)
        }
        val items = list.map { songs[it] }
        val itemAt = IntArray(songs.size) { -1 }
        list.forEachIndexed { item, place -> itemAt[place] = item }
        val current = itemAt[currentIndex]
        val order = if (note.shuffle) {
            val upEnd = currentIndex + 1 + note.up
            val places = (upEnd until songs.size) + currentIndex + (currentIndex + 1 until upEnd)
            places.map { itemAt[it] }.toIntArray()
        } else {
            null
        }
        return RemoteQueue(history, items, current, order, note.shuffle, note.source ?: QueueSource.WholeList(), note.pos)
    }

    /** Everything that, changed, makes a different queue (the position and playing aside). */
    private fun keyOf(snapshot: QueueSnapshot): String = hash(
        buildString {
            snapshot.historyIds.takeLast(HISTORY_SIZE).joinTo(this, ",")
            append('|').append(snapshot.currentIndex).append('|')
            snapshot.itemIds.joinTo(this, ",")
            append('|')
            snapshot.playOrder?.joinTo(this, ",")
            append('|').append(snapshot.shuffle).append('|')
            append(json.encodeToString(QueueSource.serializer(), snapshot.source))
        },
    )

    private fun stampOf(ids: List<String>, currentIndex: Int) = hash(ids.joinToString(",") + "@" + currentIndex)

    private fun hash(text: String): String =
        MessageDigest.getInstance("SHA-256").digest(text.toByteArray()).take(12).joinToString("") { "%02x".format(it) }

    // Saved state

    private fun setState(new: SyncState) {
        if (new == state) return
        state = new
        write(new)
    }

    private fun write(new: SyncState) {
        try {
            val temp = File(stateFile.parentFile, stateFile.name + ".tmp")
            temp.writeText(json.encodeToString(SyncState.serializer(), new))
            temp.renameTo(stateFile)
        } catch (e: Exception) {
            log("Couldn't save the shared-playback state: $e")
        }
    }

    private fun load(): SyncState? {
        val text = try {
            stateFile.readText()
        } catch (e: Exception) {
            return null
        }
        return try {
            json.decodeFromString(SyncState.serializer(), text)
        } catch (e: Exception) {
            // An older format: keep this device's id, start the rest afresh.
            runCatching { json.parseToJsonElement(text).jsonObject["device"]?.jsonPrimitive?.content }
                .getOrNull()?.let { SyncState(device = it) }
        }
    }

    private fun elapsed() = System.nanoTime() / 1_000_000

    private class Layout(val ids: List<String>, val currentIndex: Int, val upNext: Int, val list: List<Int>?, val stamp: String)

    private class Mark(val songId: String, val note: Note?)

    private class Outgoing(val note: Note, val layout: Layout)

    private class Reported(val songId: String, val playing: Boolean, val positionMs: Long, val at: Long)

    /** The shared state, as one device saved it (on the server, a note on the current song). */
    @Serializable
    private data class Note(
        /** Each change is the next revision; the highest wins (then the latest, then [by]). */
        val rev: Long,
        /** The device that made this revision (a random id per install) and its client name. */
        val by: String,
        val name: String,
        /** When it was made (ms since 1970). */
        val at: Long,
        /** Where in the current song, at [at]. */
        val pos: Long,
        /** The device playing it, if one is, and since when (its clock). */
        val player: String? = null,
        val playerName: String? = null,
        val since: Long = 0L,
        /** Which queue on the server this belongs to (a hash of its ids and current index). */
        val stamp: String,
        val shuffle: Boolean = false,
        val source: QueueSource? = null,
        /** For each queue item, in the queue's own order, its place in the server's list. */
        val list: List<Int>? = null,
        /** How many songs after the current one are Up next (the rest come round after). */
        val up: Int = 0,
        /** Where devices listen for links (device id → "address:port"). */
        val links: Map<String, String> = emptyMap(),
    ) {
        fun isNewerThan(other: Note?): Boolean = other == null || NOTE_ORDER.compare(this, other) > 0
    }

    /** The newest shared state this device knows of, and how it stands here. */
    @Serializable
    private data class Known(
        val note: Note,
        /** This device's queue key once [note] was in place. */
        val key: String,
        /** False if [note] is still to be put in place here. */
        val applied: Boolean,
        /** The position (ms) at [at] (wall clock). */
        val pos: Long,
        val at: Long,
        /** The current song once [note] was in place here. */
        val songId: String = "",
    )

    @Serializable
    private data class SyncState(
        val device: String,
        /** The highest revision seen. */
        val rev: Long = 0L,
        val known: Known? = null,
        /** Other devices' link addresses (device id → "address:port"). */
        val links: Map<String, String> = emptyMap(),
        /** When likes or playlists were last changed here (wall clock). */
        val libraryAt: Long = 0L,
        /** The newest such change heard of from each other device (its own clock). */
        val librarySeen: Map<String, Long> = emptyMap(),
    )

    private companion object {
        const val PREFIX = "zotify-queue/2 "
        const val OLD_PREFIX = "zotify-queue/1 "
        const val HISTORY_SIZE = 100
        const val MAX_SONGS = 1500
        const val TICK_MS = 1_000L
        const val SLOW_TICK_MS = 5_000L
        const val CHECK_MS = 5_000L
        const val SERVER_CHECK_PLAYING_MS = 10_000L
        const val SERVER_CHECK_WATCHED_MS = 2_000L
        const val VERIFY_MS = 1_500L
        const val REFRESH_MS = 60_000L
        const val STALE_GRACE_MS = 30_000L
        const val LINK_GONE_GRACE_MS = 3_000L
        const val RECOVER_MS = 2_000L
        const val RACE_WINDOW_MS = 10_000L
        const val FRESH_MS = 3_000L
        const val START_PULL_MS = 4_000L
        const val POSITION_SLACK_MS = 1_500L
        const val SEEK_SLACK_MS = 3_000L
        const val END_MARGIN_MS = 2_000L
        const val MAX_NOTE_AGE_MS = 24 * 60 * 60_000L
        const val QUEUE_TRIES = 4
        const val QUEUE_RETRY_MS = 300L
        val RETRY_MS = longArrayOf(2_000L, 5_000L, 15_000L, 30_000L)

        val NOTE_ORDER: Comparator<Note> = compareBy<Note>({ it.rev }, { it.at }, { it.by })
    }
}
