package com.madhava.zotify.downloads

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.Uri
import android.util.Log
import androidx.annotation.OptIn
import androidx.compose.runtime.State
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.media3.common.util.UnstableApi
import androidx.media3.database.DatabaseProvider
import androidx.media3.datasource.DataSource
import androidx.media3.datasource.cache.Cache
import androidx.media3.datasource.cache.ContentMetadata
import androidx.media3.exoplayer.offline.Download
import androidx.media3.exoplayer.offline.DownloadManager
import androidx.media3.exoplayer.offline.DownloadRequest
import androidx.media3.exoplayer.offline.DownloadService
import androidx.media3.exoplayer.scheduler.Requirements
import com.madhava.zotify.data.AppError
import com.madhava.zotify.data.SessionState
import com.madhava.zotify.data.SessionStore
import com.madhava.zotify.data.Song
import com.madhava.zotify.data.SubsonicInterceptor
import com.madhava.zotify.data.SubsonicUrls
import com.madhava.zotify.playback.songCacheKey
import java.io.IOException
import java.util.concurrent.Executors
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import okhttp3.OkHttpClient

/** Where one song's download stands. */
enum class DownloadStatus { None, Queued, Downloading, Done, Failed }

/**
 * One song's download, for the screens: [status] changes rarely (read it anywhere), [progress]
 * (0 to 1) changes often while it downloads (read it while drawing, so only the drawing redoes).
 */
@Stable
class DownloadMark {
    var status by mutableStateOf(DownloadStatus.None)
        internal set
    var progress by mutableFloatStateOf(0f)
        internal set
}

/** Why waiting downloads aren't moving. */
enum class DownloadWait { None, Connection, Tailscale, SignedOut }

/** Downloads at a glance. */
data class DownloadSummary(
    /** Songs on the phone, how long they play for, and how much room they take. */
    val songCount: Int = 0,
    val durationSeconds: Int = 0,
    val bytes: Long = 0,
    /** Songs still to come (waiting or downloading). */
    val active: Int = 0,
    /** Songs that couldn't be downloaded (tried again when the connection comes back). */
    val failed: Int = 0,
    val waiting: DownloadWait = DownloadWait.None,
    /** The phone is out of room: why downloads failed. */
    val storageFull: Boolean = false,
)

/** What came of asking for downloads. */
sealed interface DownloadResult {
    /** Added to Downloads; [count] songs are on their way (0: they were all on the phone already). */
    data class Started(val count: Int) : DownloadResult

    /** It's all in Downloads already. */
    data object AlreadyDownloaded : DownloadResult

    /** Not enough room on the phone for them. */
    data object NoSpace : DownloadResult

    /** Downloads are still being read from disk (the first moment after the app starts). */
    data object NotReady : DownloadResult
}

/**
 * What's kept with each download, inside Media3's record: the song itself, and when and in
 * what order it was asked for. (Which albums and playlists it belongs to is in the library.)
 */
@Serializable
private class DownloadInfo(val song: Song, val batch: Long, val order: Int)

/** The [Downloads] the screens use. */
val LocalDownloads = staticCompositionLocalOf<Downloads?> { null }

/**
 * Songs kept on the phone, to play with no connection and without waking the server.
 *
 * Two records, each saved so it can't be left half-written:
 * - **The audio**: Media3's DownloadManager downloads each song once, into its own store in the
 *   app's private files (never the cache folder, which Android may empty), and keeps its list
 *   in a database. Nothing is ever evicted; a song counts as downloaded only once every byte
 *   is there; a download cut off by a restart carries on where it stopped.
 * - **Why each song is there** ([DownloadLibrary]): on its own, or as part of a downloaded
 *   album or playlist. A song's audio is deleted only once nothing needs it any more, and only
 *   after the library saying so is safely on disk.
 *
 * When the app starts the two are compared: songs the library needs but that are missing (or
 * incomplete) are fetched again; audio nothing needs is deleted. Covers are kept as files too
 * ([CoverStore]). Everything here runs on the main thread.
 */
@OptIn(UnstableApi::class)
class Downloads(
    private val context: Context,
    databaseProvider: DatabaseProvider,
    private val cache: Cache,
    upstream: DataSource.Factory,
    private val covers: CoverStore,
    private val httpClient: OkHttpClient,
    private val session: SessionStore,
    private val store: DownloadLibraryStore,
) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val json = Json { ignoreUnknownKeys = true }
    private val connectivity = context.getSystemService(ConnectivityManager::class.java)

    val manager = DownloadManager(
        context,
        databaseProvider,
        cache,
        upstream,
        Executors.newFixedThreadPool(PARALLEL_DOWNLOADS),
    ).apply {
        maxParallelDownloads = PARALLEL_DOWNLOADS
        // Any connection: each download is something you asked for.
        requirements = Requirements(Requirements.NETWORK)
    }

    /** Media3's downloads, by song id. */
    private val entries = HashMap<String, Entry>()
    private val marks = HashMap<String, DownloadMark>()

    /**
     * Songs nothing needs any more. They look gone at once; their audio is deleted once the
     * library is saved without them. Media3's updates about them are ignored meanwhile.
     */
    private val removing = HashSet<String>()

    /** Records that can't be read (damaged): removed when loaded. */
    private val unreadable = ArrayList<String>()

    private var loadStarted = false
    private var loaded = false
    private val changedWhileLoading = LinkedHashMap<String, Download?>()

    private var gate = DownloadWait.None
    private var tickJob: Job? = null
    private var coverJob: Job? = null

    /** The songs counted for the progress bar, since downloads last went quiet. */
    private val round = LinkedHashSet<String>()

    private val _ready = MutableStateFlow(false)
    /** The downloads have been read from disk (before that, everything looks empty). */
    val ready: StateFlow<Boolean> = _ready.asStateFlow()

    private val _library = MutableStateFlow(DownloadLibrary())
    /** The albums, playlists and songs in Downloads. */
    val library: StateFlow<DownloadLibrary> = _library.asStateFlow()

    private val _summary = MutableStateFlow(DownloadSummary())
    val summary: StateFlow<DownloadSummary> = _summary.asStateFlow()

    private val _roundProgress = mutableFloatStateOf(0f)
    /** How far the current downloads have got, 0 to 1. Read it while drawing. */
    val roundProgress: State<Float> = _roundProgress

    /** The library, to be written to disk (only the latest matters). */
    private val saves = Channel<DownloadLibrary>(Channel.CONFLATED)

    private class Entry(val song: Song, val download: Download)

    private val listener = object : DownloadManager.Listener {
        override fun onInitialized(downloadManager: DownloadManager) = load()

        override fun onDownloadChanged(downloadManager: DownloadManager, download: Download, finalException: Exception?) {
            finalException?.let { Log.w(TAG, "Download ${download.request.id} failed: ${it.message}") }
            changed(download.request.id, download)
        }

        override fun onDownloadRemoved(downloadManager: DownloadManager, download: Download) {
            changed(download.request.id, null)
        }

        override fun onDownloadsPausedChanged(downloadManager: DownloadManager, downloadsPaused: Boolean) = publish()

        override fun onRequirementsStateChanged(downloadManager: DownloadManager, requirements: Requirements, notMetRequirements: Int) {
            publish()
        }

        override fun onWaitingForRequirementsChanged(downloadManager: DownloadManager, waitingForRequirements: Boolean) = publish()
    }

    /** Called once, when the app starts. */
    fun start() {
        manager.addListener(listener)
        if (manager.isInitialized) load()
        watchConnection()
        scope.launch { session.state.collect { updateGate() } }
        // One writer, in order; each save is followed by deleting what it no longer has.
        scope.launch(Dispatchers.IO) {
            for (library in saves) {
                try {
                    store.write(library)
                } catch (e: IOException) {
                    Log.e(TAG, "Couldn't save the downloads library", e)
                    continue
                }
                withContext(Dispatchers.Main) { deleteUnneeded(saved = library) }
            }
        }
    }

    /** The app came to the front: anything that failed while it was away gets another go. */
    fun onAppVisible() {
        if (!loaded) return
        updateGate()
        retryFailed()
        syncCovers()
        keepServiceRunning()
    }

    /**
     * The downloads service resumes all downloads when it first starts; this puts back the wait
     * for a connection, Tailscale or a login if there is one.
     */
    fun onServiceCreated() {
        if (loaded) updateGate()
    }

    /** The mark for [songId], made the first time it's asked for. */
    fun mark(songId: String): DownloadMark = marks.getOrPut(songId) {
        DownloadMark().also { it.status = status(songId) }
    }

    /** Where [songId]'s download stands (including one asked for a moment ago that the manager hasn't confirmed yet). */
    fun status(songId: String): DownloadStatus {
        if (songId in removing) return DownloadStatus.None
        return entries[songId]?.let { statusOf(it.download) } ?: marks[songId]?.status ?: DownloadStatus.None
    }

    /** Whether [songId] is on the phone in full (it plays with no connection). */
    fun isDownloaded(songId: String): Boolean =
        songId !in removing && entries[songId]?.download?.state == Download.STATE_COMPLETED

    /** Downloads [songs] each on its own (Downloads lists them under Songs). */
    fun downloadSongs(songs: List<Song>): DownloadResult {
        if (!loaded) return DownloadResult.NotReady
        val wanted = songs.distinctBy { it.id }
        val library = _library.value
        val newSingles = wanted.filterNot { library.hasSingle(it.id) }
        wanted.forEach { keep(it.id) }
        val toFetch = wanted.filter(::needsFetching)
        if (newSingles.isEmpty() && toFetch.isEmpty()) return DownloadResult.AlreadyDownloaded
        if (!hasRoomFor(toFetch)) {
            // Songs on their way out carry on out.
            releaseUnneeded(wanted.map { it.id })
            return DownloadResult.NoSpace
        }
        val now = System.currentTimeMillis()
        update(library.copy(singles = newSingles.map { DownloadedSong(it, now) } + library.singles))
        fetch(toFetch)
        return DownloadResult.Started(toFetch.size)
    }

    /**
     * Downloads an album or playlist as a whole: one item in Downloads, holding exactly [songs]
     * (asked again later, it follows the list as it is then, getting what's new).
     */
    fun downloadCollection(collection: DownloadCollection, songs: List<Song>): DownloadResult {
        if (!loaded) return DownloadResult.NotReady
        val list = songs.distinctBy { it.id }
        if (list.isEmpty()) return DownloadResult.AlreadyDownloaded
        list.forEach { keep(it.id) }
        val toFetch = list.filter(::needsFetching)
        if (!hasRoomFor(toFetch)) {
            releaseUnneeded(list.map { it.id })
            return DownloadResult.NoSpace
        }

        val library = _library.value
        val old = library.group(collection.key)
        if (old != null && collection.coverArtId != null && old.coverVersion != collection.coverVersion) {
            // A playlist's cover changed: fetch it again.
            scope.launch(Dispatchers.IO) { covers.forget(collection.coverArtId) }
        }
        val group = DownloadGroup(
            key = collection.key,
            kind = collection.kind,
            title = collection.title,
            subtitle = collection.subtitle,
            coverArtId = collection.coverArtId,
            coverVersion = collection.coverVersion,
            addedAt = old?.addedAt ?: System.currentTimeMillis(),
            songs = list,
        )
        // A new one goes to the top; one downloaded before keeps its place.
        val groups = if (old == null) listOf(group) + library.groups else library.groups.map { if (it.key == group.key) group else it }
        update(library.copy(groups = groups))
        // Songs taken out of the playlist since leave with it (unless something else has them).
        old?.songs?.map { it.id }?.let(::releaseUnneeded)
        fetch(toFetch)
        return DownloadResult.Started(toFetch.size)
    }

    /** Takes a whole album or playlist out of Downloads. */
    fun removeCollection(key: String) {
        if (!loaded) return
        val library = _library.value
        val group = library.group(key) ?: return
        update(library.copy(groups = library.groups - group))
        releaseUnneeded(group.songs.map { it.id })
    }

    /**
     * Takes one song out of one item in Downloads: a downloaded album or playlist ([key]), or the
     * songs downloaded on their own ([SONGS_KEY]). It stays on the phone if something else has it.
     * Returns whether that album or playlist is now empty and gone.
     */
    fun removeFrom(key: String, songId: String): Boolean {
        if (!loaded) return false
        val library = _library.value
        var groupGone = false
        val next = if (key == SONGS_KEY) {
            library.copy(singles = library.singles.filterNot { it.song.id == songId })
        } else {
            val group = library.group(key) ?: return false
            val songs = group.songs.filterNot { it.id == songId }
            groupGone = songs.isEmpty()
            library.copy(groups = if (groupGone) library.groups - group else library.groups.map { if (it.key == key) group.copy(songs = songs) else it })
        }
        update(next)
        releaseUnneeded(listOf(songId))
        return groupGone
    }

    /** Takes a song off the phone completely: out of Downloads, and out of every downloaded album and playlist. */
    fun removeEverywhere(songId: String) {
        if (!loaded) return
        val library = _library.value
        if (!library.owns(songId) && status(songId) == DownloadStatus.None) return
        update(
            library.copy(
                singles = library.singles.filterNot { it.song.id == songId },
                groups = library.groups.mapNotNull { group ->
                    val songs = group.songs.filterNot { it.id == songId }
                    if (songs.isEmpty()) null else if (songs.size == group.songs.size) group else group.copy(songs = songs)
                },
            ),
        )
        releaseUnneeded(listOf(songId))
    }

    /** Tries again songs in Downloads that aren't on the phone (failed, or missing). */
    fun retry(songs: List<Song>) {
        if (!loaded) return
        val owned = _library.value
        fetch(songs.distinctBy { it.id }.filter { owned.owns(it.id) && needsFetching(it) })
    }

    /** Tries the songs that couldn't be downloaded again. */
    fun retryFailed() {
        if (!loaded || gate != DownloadWait.None) return
        val failed = entries.values.filter { it.download.state == Download.STATE_FAILED && it.download.request.id !in removing }
        if (failed.isEmpty()) return
        failed.forEach {
            round += it.download.request.id
            manager.addDownload(it.download.request)
        }
        keepServiceRunning(force = true)
    }

    /** [songId] is wanted again: if it was on its way out, it stays. */
    private fun keep(songId: String) {
        if (removing.remove(songId)) {
            marks[songId]?.status = status(songId)
        }
    }

    private fun needsFetching(song: Song): Boolean {
        val status = status(song.id)
        return status == DownloadStatus.None || status == DownloadStatus.Failed
    }

    /** Starts downloading [songs] (all in one batch, in this order). */
    private fun fetch(songs: List<Song>) {
        if (songs.isEmpty()) {
            publish()
            return
        }
        val batch = System.currentTimeMillis()
        songs.forEachIndexed { order, song ->
            val failed = entries[song.id]?.takeIf { it.download.state == Download.STATE_FAILED }
            val request = failed?.download?.request ?: request(song, batch, order)
            // Shows at once; the manager confirms a moment later.
            mark(song.id).apply {
                status = DownloadStatus.Queued
                progress = 0f
            }
            round += song.id
            manager.addDownload(request)
        }
        publish()
        keepServiceRunning(force = true)
    }

    /** Of [songIds], the ones nothing in Downloads has any more leave (once that's saved). */
    private fun releaseUnneeded(songIds: Collection<String>) {
        val library = _library.value
        var any = false
        for (id in songIds.toSet()) {
            if (library.owns(id) || id in removing) continue
            if (entries[id] == null && (marks[id]?.status ?: DownloadStatus.None) == DownloadStatus.None) continue
            any = true
            removing += id
            round -= id
            marks[id]?.apply {
                status = DownloadStatus.None
                progress = 0f
            }
        }
        if (any) publish()
    }

    /** After [saved] is on disk: deletes the audio of songs it doesn't have (and the library still doesn't). */
    private fun deleteUnneeded(saved: DownloadLibrary) {
        val current = _library.value
        for (id in removing.toList()) {
            if (saved.owns(id) || current.owns(id)) continue
            // Forgotten now; "removing" holds back the manager's own updates until it's done.
            entries.remove(id)
            manager.removeDownload(id)
        }
        syncCoversSoon()
    }

    private fun update(library: DownloadLibrary) {
        // Never before the saved library is read: an empty one must not be written over it.
        if (!loaded) return
        _library.value = library
        saves.trySend(library)
        publish()
    }

    private fun request(song: Song, batch: Long, order: Int): DownloadRequest =
        DownloadRequest.Builder(song.id, Uri.parse(SubsonicUrls.stream(song.id)))
            // The same name the player uses for the song, so playing it finds it here.
            .setCustomCacheKey(songCacheKey(song.id))
            .setData(json.encodeToString(DownloadInfo.serializer(), DownloadInfo(song, batch, order)).toByteArray(Charsets.UTF_8))
            .build()

    /** Room for [songs] (MP3s are at most 320 kbps), keeping some free for the phone itself. */
    private fun hasRoomFor(songs: List<Song>): Boolean {
        if (songs.isEmpty()) return true
        val needed = songs.sumOf { maxOf(it.durationSeconds, 60) * MAX_BYTES_PER_SECOND }
        return context.filesDir.usableSpace - needed >= KEEP_FREE_BYTES
    }

    /** Reads the downloads and the library from disk (off the main thread), then puts them in step. */
    private fun load() {
        if (loadStarted) return
        loadStarted = true
        scope.launch {
            val (stored, savedLibrary) = withContext(Dispatchers.IO) {
                val list = ArrayList<Download>()
                manager.downloadIndex.getDownloads().use { cursor ->
                    while (cursor.moveToNext()) list += cursor.download
                }
                list to store.read()
            }
            stored.forEach(::put)
            // Changes that came in while reading are newer than what was read.
            changedWhileLoading.forEach { (id, download) -> if (download == null) forget(id) else put(download) }
            changedWhileLoading.clear()

            val library = savedLibrary ?: rebuildLibrary()
            _library.value = library
            if (savedLibrary == null) saves.trySend(library)
            loaded = true
            // Every mark made before now shows what's really there.
            marks.forEach { (id, mark) -> mark.status = status(id) }
            _ready.value = true
            publish()
            updateGate()
            repair(library)
        }
    }

    /**
     * No saved library (downloads made before albums and playlists were kept as such, or the
     * file couldn't be read): every download there is becomes a song of its own, newest first.
     * Nothing is deleted because of it.
     */
    private fun rebuildLibrary(): DownloadLibrary {
        val singles = entries.values
            .map { it.song to (it.download.request.data.let(::batchOf)) }
            .sortedWith(compareByDescending<Pair<Song, Pair<Long, Int>>> { it.second.first }.thenBy { it.second.second })
            .map { (song, batch) -> DownloadedSong(song, batch.first) }
        Log.i(TAG, "Rebuilt the downloads library from ${singles.size} downloads")
        return DownloadLibrary(singles = singles)
    }

    private fun batchOf(data: ByteArray): Pair<Long, Int> = runCatching {
        json.decodeFromString(DownloadInfo.serializer(), String(data, Charsets.UTF_8)).let { it.batch to it.order }
    }.getOrDefault(0L to 0)

    private fun changed(id: String, download: Download?) {
        if (!loaded) {
            changedWhileLoading[id] = download
            return
        }
        when {
            id in removing -> {
                // On its way out: only its end matters.
                if (download == null) {
                    removing -= id
                    entries.remove(id)
                }
                return
            }
            download == null -> forget(id)
            download.state == Download.STATE_REMOVING && marks[id]?.status == DownloadStatus.Queued ->
                // Removed and then asked for again straight away: the manager reports the removal
                // finishing, then the new download. The mark already says it's coming.
                return
            else -> put(download)
        }
        publish()
    }

    private fun put(download: Download) {
        val id = download.request.id
        if (download.state == Download.STATE_REMOVING) {
            forget(id)
            return
        }
        val info = decode(download)
        if (info == null) {
            if (id !in unreadable) unreadable += id
            return
        }
        entries[id] = Entry(info.song, download)
        marks[id]?.let { mark ->
            mark.status = statusOf(download)
            if (download.state == Download.STATE_COMPLETED) mark.progress = 1f
        }
        if (statusOf(download).let { it == DownloadStatus.Queued || it == DownloadStatus.Downloading }) round += id
    }

    private fun forget(id: String) {
        entries.remove(id)
        round -= id
        marks[id]?.apply {
            status = DownloadStatus.None
            progress = 0f
        }
    }

    private fun decode(download: Download): DownloadInfo? = runCatching {
        json.decodeFromString(DownloadInfo.serializer(), String(download.request.data, Charsets.UTF_8))
    }.getOrNull()

    private var publishPending = false

    /**
     * Works out the summary again, once for a burst of changes (adding a whole album reports
     * every song): the marks have changed already, so nothing waits on this.
     */
    private fun publish() {
        if (!loaded || publishPending) return
        publishPending = true
        scope.launch(Dispatchers.Main) {
            publishPending = false
            publishNow()
        }
    }

    /** ...and keeps the progress ticking while anything downloads. */
    private fun publishNow() {
        val library = _library.value
        // Only what Downloads has counts (audio on its way out doesn't).
        val wanted = entries.values.filter { it.download.request.id !in removing && library.owns(it.download.request.id) }
        val done = wanted.filter { it.download.state == Download.STATE_COMPLETED }
        val active = wanted.count { statusOf(it.download).let { s -> s == DownloadStatus.Queued || s == DownloadStatus.Downloading } }
        val failed = wanted.count { it.download.state == Download.STATE_FAILED }
        if (active == 0) round.clear()
        _summary.value = DownloadSummary(
            songCount = done.size,
            durationSeconds = done.sumOf { (library.songsById[it.download.request.id] ?: it.song).durationSeconds },
            bytes = done.sumOf { maxOf(it.download.bytesDownloaded, 0L) },
            active = active,
            failed = failed,
            waiting = when {
                active == 0 -> DownloadWait.None
                gate != DownloadWait.None -> gate
                manager.notMetRequirements != 0 -> DownloadWait.Connection
                else -> DownloadWait.None
            },
            storageFull = failed > 0 && context.filesDir.usableSpace < KEEP_FREE_BYTES,
        )
        tick()
        val downloading = entries.values.any { it.download.state == Download.STATE_DOWNLOADING }
        if (downloading && tickJob?.isActive != true) {
            tickJob = scope.launch {
                while (isActive) {
                    delay(TICK_MS)
                    tick()
                }
            }
        } else if (!downloading) {
            tickJob?.cancel()
        }
        syncCoversSoon()
    }

    /** Fresh progress for the songs downloading now (the manager doesn't report it by itself). */
    private fun tick() {
        val current = manager.currentDownloads
        val progress = HashMap<String, Float>(current.size)
        for (download in current) {
            val id = download.request.id
            if (id in removing) continue
            val percent = download.percentDownloaded
            if (download.state == Download.STATE_DOWNLOADING && percent >= 0f) {
                val value = (percent / 100f).coerceIn(0f, 1f)
                progress[id] = value
                marks[id]?.progress = value
            }
        }
        _roundProgress.floatValue = if (round.isEmpty()) {
            0f
        } else {
            round.sumOf { id ->
                if (entries[id]?.download?.state == Download.STATE_COMPLETED) 1.0 else (progress[id] ?: 0f).toDouble()
            }.toFloat() / round.size
        }
    }

    /**
     * After loading, puts the audio in step with the library: deletes audio nothing needs,
     * fetches songs that are needed but missing or incomplete (a file gone missing), removes
     * unreadable records, retries failures, and fetches missing covers.
     */
    private fun repair(library: DownloadLibrary) {
        unreadable.forEach(manager::removeDownload)
        unreadable.clear()
        // Audio nothing needs (the app stopped between saving the library and deleting it).
        entries.keys.filterNot(library::owns).forEach { id ->
            entries.remove(id)
            manager.removeDownload(id)
            removing += id
        }
        // Needed but not there at all (the app stopped before the download was recorded).
        val missing = library.ownedIds.filter { it !in entries }.mapNotNull { library.songsById[it] }
        if (missing.isNotEmpty()) Log.w(TAG, "${missing.size} songs in Downloads have no audio; fetching them again")
        fetch(missing)
        val completed = entries.values.map { it.download }.filter { it.state == Download.STATE_COMPLETED }
        scope.launch {
            val broken = withContext(Dispatchers.IO) { completed.filterNot(::isWhole) }
            for (download in broken) {
                val id = download.request.id
                // Still downloaded and still wanted?
                if (entries[id]?.download?.state != Download.STATE_COMPLETED || id in removing) continue
                Log.w(TAG, "Downloaded song $id is incomplete on disk; fetching it again")
                round += id
                manager.addDownload(download.request)
            }
            retryFailed()
            syncCovers()
            keepServiceRunning(force = broken.isNotEmpty())
        }
    }

    /** Whether every byte of [download]'s audio is in the store. */
    private fun isWhole(download: Download): Boolean {
        val key = download.request.customCacheKey ?: download.request.id
        val length = download.contentLength.takeIf { it > 0 }
            ?: ContentMetadata.getContentLength(cache.getContentMetadata(key)).takeIf { it > 0 }
            ?: return false
        return cache.getCachedBytes(key, 0, length) >= length
    }

    /** The downloads service keeps downloads going with the app closed; started while there's something to do. */
    private fun keepServiceRunning(force: Boolean = false) {
        val pending = force || entries.values.any { statusOf(it.download).let { s -> s == DownloadStatus.Queued || s == DownloadStatus.Downloading } }
        if (!pending || gate != DownloadWait.None) return
        try {
            DownloadService.start(context, DownloadsService::class.java)
        } catch (e: IllegalStateException) {
            // In the background Android won't start it; the downloads carry on while the app runs.
            Log.w(TAG, "Couldn't start the downloads service: ${e.message}")
        }
    }

    /**
     * Downloads wait (rather than fail) while the server can't be reached: no connection,
     * Tailscale off for a Tailscale address, or signed out.
     */
    private fun updateGate() {
        val state = session.state.value
        val next = when {
            state is SessionState.Loading -> return
            state !is SessionState.LoggedIn -> DownloadWait.SignedOut
            else -> {
                val host = runCatching { state.credentials.server.host }.getOrNull()
                when (host?.let { SubsonicInterceptor.networkProblem(connectivity, it) }) {
                    AppError.TailscaleOff -> DownloadWait.Tailscale
                    AppError.Offline -> DownloadWait.Connection
                    else -> DownloadWait.None
                }
            }
        }
        val opened = gate != DownloadWait.None && next == DownloadWait.None
        gate = next
        if (next == DownloadWait.None) manager.resumeDownloads() else manager.pauseDownloads()
        publish()
        if (opened) {
            retryFailed()
            syncCovers()
            keepServiceRunning()
        }
    }

    private fun watchConnection() {
        connectivity.registerDefaultNetworkCallback(object : ConnectivityManager.NetworkCallback() {
            override fun onAvailable(network: Network) = onConnectionChanged()
            override fun onLost(network: Network) = onConnectionChanged()
            override fun onCapabilitiesChanged(network: Network, capabilities: NetworkCapabilities) = onConnectionChanged()
        })
    }

    private fun onConnectionChanged() {
        scope.launch { if (loaded) updateGate() }
    }

    private var coversDirty = false

    /** The covers follow the downloads, a moment after a burst of changes. */
    private fun syncCoversSoon() {
        if (coversDirty) return
        coversDirty = true
        scope.launch {
            delay(COVER_SYNC_DELAY_MS)
            coversDirty = false
            syncCovers()
        }
    }

    private fun syncCovers() {
        if (!loaded) return
        val library = _library.value
        val wanted = HashSet<String>()
        library.songsById.values.forEach { song -> song.coverArtId?.let(wanted::add) }
        library.groups.forEach { group -> group.coverArtId?.let(wanted::add) }
        coverJob?.cancel()
        coverJob = scope.launch(Dispatchers.IO) {
            covers.sync(wanted, httpClient)
        }
    }

    private fun statusOf(download: Download): DownloadStatus = when (download.state) {
        Download.STATE_COMPLETED -> DownloadStatus.Done
        Download.STATE_DOWNLOADING -> DownloadStatus.Downloading
        Download.STATE_QUEUED, Download.STATE_RESTARTING, Download.STATE_STOPPED -> DownloadStatus.Queued
        Download.STATE_FAILED -> DownloadStatus.Failed
        else -> DownloadStatus.None
    }

    companion object {
        /** The songs downloaded on their own, as an item of Downloads (see [removeFrom]). */
        const val SONGS_KEY = "songs"

        private const val TAG = "Downloads"
        /** Gentle on the server's old hardware. */
        private const val PARALLEL_DOWNLOADS = 2
        /** 320 kbps, the most an MP3 uses. */
        private const val MAX_BYTES_PER_SECOND = 40_000L
        /** Never fill the phone right up. */
        private const val KEEP_FREE_BYTES = 300L * 1024 * 1024
        private const val TICK_MS = 250L
        private const val COVER_SYNC_DELAY_MS = 1_000L
    }
}
