package com.madhava.zotify

import com.madhava.zotify.data.Credentials
import com.madhava.zotify.data.MusicRepository
import com.madhava.zotify.data.SessionStore
import com.madhava.zotify.data.Song
import com.madhava.zotify.data.SubsonicApi
import com.madhava.zotify.data.SubsonicInterceptor
import com.madhava.zotify.data.SubsonicUrls
import com.madhava.zotify.playback.QueueSnapshot
import com.madhava.zotify.playback.QueueSource
import com.madhava.zotify.playback.QueueSync
import com.madhava.zotify.playback.QueueSyncHost
import com.madhava.zotify.playback.RemoteQueue
import com.madhava.zotify.playback.SecureShuffleOrder
import java.io.File
import java.nio.file.Files
import java.util.concurrent.TimeUnit
import kotlin.system.exitProcess
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext
import kotlinx.serialization.builtins.ListSerializer
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.boolean
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.int
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.long
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import retrofit2.Retrofit
import retrofit2.converter.kotlinx.serialization.asConverterFactory

/**
 * Shared playback, tested end to end without the apps: two pretend devices (a "laptop" that
 * listens and a "phone" that connects) with their own [QueueSync] each, the real link between
 * them and your real server. Run: ./gradlew syncTest (the desktop app must be closed: the
 * laptop's link port is taken otherwise). Exits 0 if everything passed.
 */
fun main() {
    val result = runCatching { SyncTest().runAll() }
    result.exceptionOrNull()?.printStackTrace()
    exitProcess(if (result.getOrDefault(false)) 0 else 1)
}

private fun elapsed() = System.nanoTime() / 1_000_000

/** What a pretend device shows: everything two devices must agree on, and more. */
data class Look(
    val currentId: String?,
    val current: Int,
    val upNext: List<String>,
    val history: List<String>,
    val shuffle: Boolean,
    val source: JsonElement,
    val playing: Boolean,
    val position: Long,
    val loads: Int,
    val live: Boolean,
    val otherPlays: Boolean,
)

/** A library change heard from another device. */
data class Heard(val likes: Boolean, val playlists: Boolean, val song: String?, val liked: Boolean)

private val songListJson = Json { ignoreUnknownKeys = true; encodeDefaults = false }

/**
 * A pretend device, in Kotlin ([LocalDevice]) or Rust ([RemoteDevice], the desktop app's
 * QueueSync in a process of its own). Called on the main thread.
 */
abstract class FakeDevice(val label: String) {
    abstract fun look(): Look
    abstract fun itemList(): List<Song>
    abstract fun start()
    abstract fun setWatched(watched: Boolean)
    abstract fun pull()
    abstract fun reset()
    abstract fun libraryChanged(likes: Boolean = false, playlists: Boolean = false, song: String? = null, liked: Boolean = false)
    abstract fun hear(on: Boolean)
    abstract fun heard(): List<Heard>
    abstract fun clearHeard()
    abstract fun playList(songs: List<Song>, index: Int, shuffle: Boolean = false)
    abstract fun restoreQueue(songs: List<Song>, index: Int, positionMs: Long, historySongs: List<Song> = emptyList())
    abstract fun launchPlay()
    abstract fun pause()
    abstract fun next()
    abstract fun seek(ms: Long)
    abstract fun moveUpNext(from: Int, to: Int)
    abstract fun removeUpNext(position: Int)
    abstract fun turnShuffle(on: Boolean)
    abstract fun linkClose()
    abstract fun disconnectAll()
    /** Gone with no goodbye (killed): the link closes, nothing more is sent or saved. */
    abstract fun kill()
    abstract suspend fun close()

    val isPlaying: Boolean get() = look().playing
    val loadCount: Int get() = look().loads
    fun position(): Long = look().position
    fun currentId(): String? = look().currentId
    fun currentIndex(): Int = look().current
    fun upNextFull(): List<String> = look().upNext
    fun linkLive(): Boolean = look().live
    fun otherDevicePlays(): Boolean = look().otherPlays

    fun view(): String {
        val l = look()
        return buildString {
            append("song=").append(l.currentId)
            append(" next=").append(l.upNext.take(6).joinToString(",") { it.take(5) })
            append("…(").append(l.upNext.size).append(")")
            append(" hist=").append(l.history.takeLast(4).joinToString(",") { it.take(5) }).append("(").append(l.history.size).append(")")
            append(" shuffle=").append(l.shuffle)
            append(" source=").append(l.source)
        }
    }
}

/** The Kotlin pretend device: a queue and a position, with the same rules as the apps. */
class LocalDevice(
    label: String,
    clientName: String,
    listens: Boolean,
    dir: File,
    repository: MusicRepository,
    credentials: () -> Credentials?,
) : FakeDevice(label), QueueSyncHost {
    val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    val sync = QueueSync(repository, clientName, dir, scope, credentials, listens) { println("    [$label] $it") }

    var items = ArrayList<Song>()
    var current = -1
    var shuffle = false
    var order = IntArray(0)
    val history = ArrayList<Song>()
    var source: QueueSource = QueueSource.WholeList()
    var playing = false
    private var posBase = 0L
    private var posAt = 0L

    /** Times audio (re)started here: playing on without a restart keeps this the same. */
    var loads = 0
    var applies = 0
    var pausedForOther = 0

    init {
        sync.host = this
    }

    private fun localPosition(): Long = posBase + if (playing) elapsed() - posAt else 0L

    private fun setPosition(ms: Long) {
        posBase = ms
        posAt = elapsed()
    }

    private fun localCurrentId(): String? = items.getOrNull(current)?.id

    private fun playOrder(): IntArray = if (shuffle) order else IntArray(items.size) { it }

    private fun upNextIds(): List<String> {
        val playOrder = playOrder()
        val at = playOrder.indexOf(current)
        if (at < 0) return emptyList()
        return (at + 1 until playOrder.size).map { items[playOrder[it]].id }
    }

    private val heardChanges = java.util.concurrent.CopyOnWriteArrayList<Heard>()

    override fun look() = Look(
        currentId = localCurrentId(),
        current = current,
        upNext = upNextIds(),
        history = history.map { it.id },
        shuffle = shuffle,
        source = songListJson.encodeToJsonElement(QueueSource.serializer(), source),
        playing = playing,
        position = posBase + if (playing) elapsed() - posAt else 0L,
        loads = loads,
        live = link().live,
        otherPlays = sync.otherDevicePlays(),
    )

    override fun itemList(): List<Song> = ArrayList(items)
    override fun setWatched(watched: Boolean) = sync.setWatched(watched)
    override fun pull() = sync.pull()
    override fun reset() = sync.reset()
    override fun libraryChanged(likes: Boolean, playlists: Boolean, song: String?, liked: Boolean) =
        sync.libraryChanged(likes = likes, playlists = playlists, song = song, liked = liked)
    override fun hear(on: Boolean) {
        sync.onLibraryChanged = if (on) { change -> heardChanges += Heard(change.likes, change.playlists, change.song, change.liked) } else null
    }
    override fun heard(): List<Heard> = ArrayList(heardChanges)
    override fun clearHeard() = heardChanges.clear()
    override fun launchPlay() {
        scope.launch { play() }
    }
    private fun link(): com.madhava.zotify.playback.DeviceLink {
        val field = QueueSync::class.java.getDeclaredField("link").apply { isAccessible = true }
        return field.get(sync) as com.madhava.zotify.playback.DeviceLink
    }
    override fun linkClose() = link().close()
    override fun disconnectAll() = link().disconnectAll()
    override fun kill() {
        link().close()
        scope.cancel()
    }

    // What you do on the device

    override fun start() {
        sync.start()
    }

    override fun playList(songs: List<Song>, index: Int, shuffle: Boolean) {
        items = ArrayList(songs)
        current = index
        this.shuffle = shuffle
        order = if (shuffle) SecureShuffleOrder.create(songs.size, index) else IntArray(0)
        history.clear()
        source = QueueSource.WholeList("test")
        playing = true
        setPosition(0L)
        loads++
        sync.changed()
    }

    /** Loads a queue as if restored from disk at start (paused). */
    override fun restoreQueue(songs: List<Song>, index: Int, positionMs: Long, historySongs: List<Song>) {
        items = ArrayList(songs)
        current = index
        shuffle = false
        order = IntArray(0)
        history.clear()
        history.addAll(historySongs)
        source = QueueSource.WholeList("test")
        playing = false
        setPosition(positionMs)
    }

    suspend fun play() {
        sync.beforePlay()
        if (current < 0) return
        val at = localPosition()
        playing = true
        setPosition(at)
        loads++
        sync.changed()
    }

    override fun pause() {
        setPosition(localPosition())
        playing = false
        sync.changed()
    }

    /** Next in play order (keeps playing or paused as it was, like the phone's next). */
    override fun next() {
        val playOrder = playOrder()
        val at = playOrder.indexOf(current)
        val to = playOrder[(at + 1) % playOrder.size]
        history.add(items[current])
        while (history.size > 100) history.removeAt(0)
        current = to
        setPosition(0L)
        if (playing) loads++
        sync.changed()
    }

    override fun seek(ms: Long) {
        setPosition(ms)
        sync.changed(seek = true)
    }

    /** Moves Up next's [from] to [to] (positions in Up next, kept in range). */
    override fun moveUpNext(from: Int, to: Int) {
        val size = upNextIds().size
        if (size < 2) return
        val a = from.coerceIn(0, size - 1)
        val b = to.coerceIn(0, size - 1)
        if (a == b) return
        if (!shuffle) {
            // In order, Up next is the songs after the current one (then round from the top).
            val places = upNextPlaces()
            val moved = items[places[a]]
            val rotated = places.map { items[it] }.toMutableList()
            rotated.add(b, rotated.removeAt(a))
            check(rotated.contains(moved))
            for ((i, place) in places.withIndex()) items[place] = rotated[i]
        } else {
            val list = order.toMutableList()
            val upcoming = list.subList(list.indexOf(current) + 1, list.size)
            upcoming.add(b, upcoming.removeAt(a))
            order = list.toIntArray()
        }
        sync.changed()
    }

    override fun removeUpNext(position: Int) {
        val places = upNextPlaces()
        if (places.isEmpty()) return
        val index = places[position.coerceIn(0, places.size - 1)]
        items.removeAt(index)
        if (index < current) current--
        if (shuffle) order = order.filter { it != index }.map { if (it > index) it - 1 else it }.toIntArray()
        sync.changed()
    }

    /** Queue indices of Up next, in play order. */
    private fun upNextPlaces(): List<Int> {
        val playOrder = playOrder()
        val at = playOrder.indexOf(current)
        return (at + 1 until playOrder.size).map { playOrder[it] }
    }

    override fun turnShuffle(on: Boolean) {
        shuffle = on
        order = if (on) SecureShuffleOrder.create(items.size, current) else IntArray(0)
        sync.changed()
    }

    // QueueSyncHost

    override fun syncSnapshot(): QueueSnapshot? {
        if (items.isEmpty() || current !in items.indices) return null
        return QueueSnapshot(
            historyIds = history.map { it.id },
            itemIds = items.map { it.id },
            currentIndex = current,
            playOrder = if (shuffle) order.copyOf() else null,
            shuffle = shuffle,
            source = source,
            positionMs = localPosition(),
            playing = playing,
        )
    }

    override fun syncSongs(): Collection<Song> = items + history

    override fun applyQueue(remote: RemoteQueue, keepPlaying: Boolean): Boolean {
        if (remote.items.isEmpty()) return false
        if (!keepPlaying && playing) return false
        val target = remote.items[remote.currentIndex]
        val sameSong = localCurrentId() == target.id
        items = ArrayList(remote.items)
        current = remote.currentIndex
        shuffle = remote.shuffle
        order = remote.playOrder?.copyOf() ?: if (shuffle) SecureShuffleOrder.create(items.size, current) else IntArray(0)
        history.clear()
        history.addAll(remote.history)
        source = remote.source
        val position = remote.positionMs
        if (!keepPlaying) {
            playing = false
            setPosition(position ?: localPosition())
        } else if (!sameSong) {
            setPosition(position ?: 0L)
            loads++
        } else if (position != null) {
            setPosition(position)
        }
        applies++
        return true
    }

    override fun followPosition(positionMs: Long) {
        if (!playing) setPosition(positionMs)
    }

    override fun pauseForOtherDevice() {
        if (!playing) return
        setPosition(localPosition())
        playing = false
        pausedForOther++
    }

    override suspend fun close() {
        sync.finish(3_000)
        scope.cancel()
    }
}

/**
 * A Rust pretend device: DesktopNative's sync_device example in a process of its own (the
 * desktop app's QueueSync and link), driven over stdin, one JSON answer per command.
 */
class RemoteDevice(
    label: String,
    clientName: String,
    listens: Boolean,
    dir: File,
    wrongPassword: Boolean = false,
    noServer: Boolean = false,
) : FakeDevice(label) {
    private val process: Process
    private val input: java.io.BufferedWriter
    private val output: java.io.BufferedReader

    init {
        val binary = System.getenv("ZOTIFY_SYNC_DEVICE") ?: error("ZOTIFY_SYNC_DEVICE: path of DesktopNative's sync_device")
        val command = mutableListOf(binary, label, clientName, if (listens) "listen" else "dial", dir.absolutePath)
        if (wrongPassword) command += "--wrong-password"
        if (noServer) command += "--no-server"
        process = ProcessBuilder(command).redirectError(ProcessBuilder.Redirect.INHERIT).start()
        input = process.outputStream.bufferedWriter()
        output = process.inputStream.bufferedReader()
        val ready = output.readLine() ?: error("$label: the Rust device didn't start")
        check(ready.contains("ready")) { "$label: $ready" }
    }

    @Synchronized
    private fun ask(vararg fields: String): JsonElement {
        input.write(fields.joinToString("\t"))
        input.write("\n")
        input.flush()
        val line = output.readLine() ?: error("$label: the Rust device ended")
        return Json.parseToJsonElement(line)
    }

    private fun songs(list: List<Song>) = songListJson.encodeToString(ListSerializer(Song.serializer()), list)

    override fun look(): Look {
        val o = ask("state").jsonObject
        return Look(
            currentId = o["currentId"]?.jsonPrimitive?.contentOrNull,
            current = o["current"]!!.jsonPrimitive.int,
            upNext = o["upNext"]!!.jsonArray.map { it.jsonPrimitive.content },
            history = o["history"]!!.jsonArray.map { it.jsonPrimitive.content },
            shuffle = o["shuffle"]!!.jsonPrimitive.boolean,
            source = o["source"]!!,
            playing = o["playing"]!!.jsonPrimitive.boolean,
            position = o["position"]!!.jsonPrimitive.long,
            loads = o["loads"]!!.jsonPrimitive.int,
            live = o["live"]!!.jsonPrimitive.boolean,
            otherPlays = o["otherPlays"]!!.jsonPrimitive.boolean,
        )
    }

    override fun itemList(): List<Song> = songListJson.decodeFromJsonElement(ListSerializer(Song.serializer()), ask("items"))
    override fun start() { ask("start") }
    override fun setWatched(watched: Boolean) { ask("watched", watched.toString()) }
    override fun pull() { ask("pull") }
    override fun reset() { ask("reset") }
    override fun libraryChanged(likes: Boolean, playlists: Boolean, song: String?, liked: Boolean) {
        ask("library", likes.toString(), playlists.toString(), song ?: "-", liked.toString())
    }
    override fun hear(on: Boolean) { ask("listen", on.toString()) }
    override fun heard(): List<Heard> = ask("heard").jsonArray.map {
        val o = it.jsonObject
        Heard(o["likes"]!!.jsonPrimitive.boolean, o["playlists"]!!.jsonPrimitive.boolean, o["song"]?.jsonPrimitive?.contentOrNull, o["liked"]!!.jsonPrimitive.boolean)
    }
    override fun clearHeard() { ask("clearheard") }
    override fun playList(songs: List<Song>, index: Int, shuffle: Boolean) { ask("list", songs(songs), index.toString(), shuffle.toString()) }
    override fun restoreQueue(songs: List<Song>, index: Int, positionMs: Long, historySongs: List<Song>) {
        ask("restore", songs(songs), index.toString(), positionMs.toString(), songs(historySongs))
    }
    override fun launchPlay() { ask("play") }
    override fun pause() { ask("pause") }
    override fun next() { ask("next") }
    override fun seek(ms: Long) { ask("seek", ms.toString()) }
    override fun moveUpNext(from: Int, to: Int) { ask("move", from.toString(), to.toString()) }
    override fun removeUpNext(position: Int) { ask("remove", position.toString()) }
    override fun turnShuffle(on: Boolean) { ask("shuffle", on.toString()) }
    override fun linkClose() { ask("linkclose") }
    override fun disconnectAll() { ask("disconnectall") }
    override fun kill() {
        ask("kill")
        process.waitFor(5, TimeUnit.SECONDS)
        process.destroyForcibly()
    }
    override suspend fun close() {
        withContext(Dispatchers.IO) {
            ask("close")
            input.close()
            process.waitFor(5, TimeUnit.SECONDS)
            process.destroyForcibly()
        }
    }
}

class SyncTest {
    private val io = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val session = SessionStore(io)
    private val credentials = { session.currentCredentials() }
    private val repository: MusicRepository
    private var failures = 0
    private var checks = 0
    private val latencies = LinkedHashMap<String, MutableList<Long>>()

    init {
        val client = OkHttpClient.Builder()
            .addInterceptor(SubsonicInterceptor(session))
            .connectTimeout(15, TimeUnit.SECONDS)
            .readTimeout(45, TimeUnit.SECONDS)
            .build()
        val json = Json { ignoreUnknownKeys = true; explicitNulls = false; coerceInputValues = true }
        repository = MusicRepository(
            Retrofit.Builder()
                .baseUrl(SubsonicUrls.BASE)
                .client(client)
                .addConverterFactory(json.asConverterFactory("application/json".toMediaType()))
                .build()
                .create(SubsonicApi::class.java),
        )
    }

    private val root: File = Files.createTempDirectory("zotify-synctest").toFile()

    private fun dir(name: String) = File(root, name).also { it.mkdirs() }

    /** Which implementation plays each part: ZOTIFY_SYNCTEST_LAPTOP / _PHONE = kotlin (default) or rust. */
    private val laptopKind = System.getenv("ZOTIFY_SYNCTEST_LAPTOP") ?: "kotlin"
    private val phoneKind = System.getenv("ZOTIFY_SYNCTEST_PHONE") ?: "kotlin"

    private fun device(
        kind: String,
        label: String,
        clientName: String,
        listens: Boolean,
        dir: File,
        wrongPassword: Boolean = false,
        noServer: Boolean = false,
    ): FakeDevice = if (kind == "rust") {
        RemoteDevice(label, clientName, listens, dir, wrongPassword, noServer)
    } else {
        val creds: () -> Credentials? = if (wrongPassword) {
            { session.currentCredentials()?.copy(password = "not-the-password") }
        } else {
            credentials
        }
        LocalDevice(label, clientName, listens, dir, if (noServer) brokenRepository() else repository, creds)
    }

    private fun laptop(dir: File = dir("laptop")) = device(laptopKind, "laptop", "zotify-linux", true, dir)
    private fun phone(dir: File = dir("phone")) = device(phoneKind, "phone", "zotify", false, dir)

    private suspend fun <T> main(block: suspend () -> T): T = withContext(Dispatchers.Main) { block() }

    private fun check(name: String, ok: Boolean, detail: () -> String = { "" }) {
        checks++
        if (ok) {
            println("  ok    $name")
        } else {
            failures++
            println("  FAIL  $name ${detail()}")
        }
    }

    /** Waits until [condition] holds (checked on the main thread); returns the time it took, or null. */
    private suspend fun waitFor(timeoutMs: Long = 8_000, condition: () -> Boolean): Long? {
        val start = elapsed()
        while (elapsed() - start < timeoutMs) {
            if (main { condition() }) return elapsed() - start
            delay(3)
        }
        return null
    }

    private suspend fun sameView(a: FakeDevice, b: FakeDevice): Boolean = main {
        val x = a.look()
        val y = b.look()
        x.currentId == y.currentId && x.upNext == y.upNext && x.history == y.history && x.shuffle == y.shuffle && x.source == y.source
    }

    private suspend fun expectSame(name: String, a: FakeDevice, b: FakeDevice, timeoutMs: Long = 8_000, latencyKey: String? = null) {
        val start = elapsed()
        var took: Long? = null
        while (elapsed() - start < timeoutMs) {
            if (sameView(a, b)) {
                took = elapsed() - start
                break
            }
            delay(3)
        }
        if (took != null && latencyKey != null) latencies.getOrPut(latencyKey) { ArrayList() } += took
        check("$name${took?.let { " ($it ms)" } ?: ""}", took != null) { "\n        ${a.label}: ${a.view()}\n        ${b.label}: ${b.view()}" }
    }

    private suspend fun expectPosition(name: String, device: FakeDevice, expected: Long, slack: Long = 1_500) {
        val position = main { device.position() }
        check("$name (at ${position / 1000.0} s, expected ${expected / 1000.0} s)", kotlin.math.abs(position - expected) <= slack)
    }

    fun runAll(): Boolean = runBlocking {
        main { session.currentCredentials() } ?: error("Sign in to the desktop app first")
        val library = repository.randomSongs(500)
        check("library has songs", library.size >= 60)
        val listA = library.subList(0, 20)
        val listB = library.subList(20, 45)
        val listC = library.subList(45, 60)

        // 1. A fresh pair: the laptop has a queue, the phone nothing; they link and agree.
        println("laptop: $laptopKind, phone: $phoneKind")
        println("\n1. Fresh start, linking")
        val laptop = laptop()
        main { laptop.start(); laptop.setWatched(true) }
        delay(1_500)
        main { laptop.playList(listA, 3); laptop.seek(42_000); laptop.pause() }
        delay(1_000)
        val phone = phone()
        main { phone.start(); phone.setWatched(true) }
        expectSame("phone takes the laptop's queue", laptop, phone, 10_000)
        expectPosition("phone at the laptop's position", phone, 42_000)

        // The link comes up (the phone learns the laptop's address from the server's note).
        check("phone links to the laptop", waitForLink(phone))

        // 2. Live: the laptop plays, the phone follows.
        println("\n2. Laptop plays, phone follows live")
        main { laptop.playList(listB, 0) }
        expectSame("new list on the phone", laptop, phone, 3_000, "link: new list")
        main { laptop.next() }
        expectSame("laptop next shows on the phone", laptop, phone, 3_000, "link: next")
        delay(3_000)
        expectPosition("phone follows the playing position", phone, main { laptop.position() }, 1_200)
        main { laptop.moveUpNext(0, 4) }
        expectSame("laptop reorder shows on the phone", laptop, phone, 3_000, "link: reorder")
        main { laptop.removeUpNext(1) }
        expectSame("laptop remove shows on the phone", laptop, phone, 3_000, "link: remove")
        main { laptop.seek(90_000) }
        delay(300)
        expectPosition("laptop seek shows on the phone", phone, main { laptop.position() }, 800)

        // 3. Changes made on the phone go to the laptop, which keeps playing.
        println("\n3. Phone edits while the laptop plays")
        val loadsBefore = main { laptop.loadCount }
        main { phone.moveUpNext(2, 0) }
        expectSame("phone reorder reaches the laptop", laptop, phone, 3_000, "link: phone reorder")
        check("laptop kept playing, song not restarted", main { laptop.isPlaying && laptop.loadCount == loadsBefore })
        main { phone.next() }
        expectSame("phone next makes the laptop skip", laptop, phone, 3_000, "link: phone next")
        check("laptop plays the new song", main { laptop.isPlaying && laptop.loadCount == loadsBefore + 1 })
        check("phone stays paused", main { !phone.isPlaying })
        main { phone.seek(60_000) }
        delay(400)
        expectPosition("phone seek moves the laptop", laptop, 60_400, 900)

        // 4. Takeover both ways.
        println("\n4. Takeover")
        val t0 = elapsed()
        main { launchPlay(phone) }
        val paused = waitFor(3_000) { !laptop.isPlaying }
        check("laptop pauses when the phone plays${paused?.let { " (${elapsed() - t0} ms)" } ?: ""}", paused != null)
        paused?.let { latencies.getOrPut("link: takeover") { ArrayList() } += elapsed() - t0 }
        check("phone plays", main { phone.isPlaying })
        expectSame("same queue after takeover", laptop, phone, 3_000)
        expectPosition("phone continued from the laptop's position", phone, main { laptop.position() }, 1_200)
        main { phone.next() }
        expectSame("phone next shows on the laptop", laptop, phone, 3_000, "link: next")
        delay(2_000)
        expectPosition("laptop follows the phone's position", laptop, main { phone.position() }, 1_200)
        val t1 = elapsed()
        main { launchPlay(laptop) }
        val paused2 = waitFor(3_000) { !phone.isPlaying }
        check("phone pauses when the laptop plays${paused2?.let { " (${elapsed() - t1} ms)" } ?: ""}", paused2 != null)
        // Next on the follower plays the next song here, from its start (the apps' next plays).
        delay(2_000)
        main {
            phone.next()
            launchPlay(phone)
        }
        val paused3 = waitFor(3_000) { !laptop.isPlaying && phone.isPlaying }
        check("phone next+play takes over", paused3 != null)
        delay(300)
        expectPosition("the next song starts from the top, not where the laptop was", phone, 300, 400)
        expectSame("same queue", laptop, phone, 2_000)
        main { launchPlay(laptop) }
        waitFor(3_000) { laptop.isPlaying && !phone.isPlaying }
        main { laptop.pause() }
        delay(500)
        check("both paused", main { !laptop.isPlaying && !phone.isPlaying })
        expectPosition("phone shows the laptop's paused position (exact)", phone, main { laptop.position() }, 30)

        // 5. Both paused: edits either way.
        println("\n5. Both paused, edits both ways")
        main { phone.moveUpNext(0, 3) }
        expectSame("phone edit on the laptop", laptop, phone, 3_000, "link: paused edit")
        main { laptop.turnShuffle(true) }
        expectSame("laptop shuffle on (same order) on the phone", laptop, phone, 3_000, "link: shuffle")
        main { phone.next(); phone.next() }
        expectSame("two quick nexts on the phone", laptop, phone, 3_000)
        main { laptop.turnShuffle(false) }
        expectSame("shuffle off", laptop, phone, 3_000)

        // 6. Simultaneous changes settle on one state.
        println("\n6. Changes at the same moment")
        main {
            laptop.moveUpNext(0, 2)
            phone.removeUpNext(3)
        }
        expectSame("both settle on the same queue", laptop, phone, 5_000)
        delay(1_500)
        expectSame("and stay settled", laptop, phone, 1_000)
        delay(2_000)
        checkServerMatches("server has the settled state", laptop)
        for (round in 1..5) {
            main {
                laptop.moveUpNext(round % 4, 0)
                phone.moveUpNext(0, (round + 2) % 5)
            }
            expectSame("same-moment round $round settles", laptop, phone, 5_000)
        }
        delay(3_000)
        checkServerMatches("server has the settled state after 5 rounds", laptop)

        // 7. Phone app closed (not watched, not playing): no link; it catches up when opened.
        println("\n7. Phone in the background, then opened")
        main { phone.setWatched(false) }
        val down = waitFor(5_000) { !phoneLinked(phone) }
        check("link closes when the phone isn't open or playing", down != null)
        main { laptop.playList(listC, 2); }
        main { laptop.next() }
        delay(1_500)
        val t2 = elapsed()
        main { phone.setWatched(true); phone.pull() }
        expectSame("phone catches up when opened", laptop, phone, 5_000, "open: catch up")
        check("phone relinks", waitForLink(phone))
        println("    (opened → in step: ${elapsed() - t2} ms)")
        // Opened a while after the laptop's last change, while it plays: the phone must be where
        // the laptop is now, not where it was at that change.
        main { launchPlay(laptop) }
        waitFor(3_000) { laptop.isPlaying }
        delay(500)
        main { phone.setWatched(false) }
        waitFor(5_000) { !phoneLinked(phone) }
        delay(4_000)
        main { phone.setWatched(true); phone.pull() }
        delay(1_000)
        expectPosition("opened later: at the laptop's position now (to a 1 s tick)", phone, main { laptop.position() }, 1_100)
        delay(1_500)
        expectPosition("and stays with it (to a 1 s tick)", phone, main { laptop.position() }, 1_100)
        main { laptop.pause() }
        delay(500)

        // 8. A device that can't link (here: a wrong link key) hears of changes through the server.
        println("\n8. No link: through the server")
        val unlinked = device(phoneKind, "unlinked", "zotify-test", false, dir("unlinked"), wrongPassword = true)
        main { unlinked.start(); unlinked.setWatched(true) }
        expectSame("unlinked device takes the queue", laptop, unlinked, 8_000)
        delay(2_000)
        check("it never links", !phoneLinked(unlinked))
        for (i in 1..3) {
            main { laptop.next() }
            expectSame("laptop next reaches it through the server ($i)", laptop, unlinked, 6_000, "server: next")
        }
        main { unlinked.setWatched(false) }
        unlinked.close()

        // 9. The core bug: a device that restarts with an old queue must not overwrite newer state.
        println("\n9. Restart with an old saved queue")
        main { laptop.pause() }
        delay(500)
        main { phone.setWatched(false) }
        phone.close()
        main { laptop.playList(listA, 5); laptop.next(); laptop.pause() }
        delay(1_500)
        val phone2 = phone(dir("phone"))
        main { phone2.restoreQueue(listB, 1, 5_000) } // what it had saved before
        main { phone2.start(); phone2.setWatched(true) }
        expectSame("restarted phone takes the newer queue", laptop, phone2, 6_000)
        delay(2_000)
        expectSame("laptop wasn't overwritten by the old one", laptop, phone2, 1_000)
        checkServerMatches("server keeps the newer queue", laptop)

        println("\n9b. Closed right after a change, before its queue was saved")
        val phoneB = phone(dir("phoneB"))
        main { phoneB.start(); phoneB.setWatched(true) }
        expectSame("in step", laptop, phoneB, 6_000)
        val savedItems = main { phoneB.itemList() }
        val savedCurrent = main { phoneB.currentIndex() }
        main { phoneB.moveUpNext(0, 3); phoneB.next() }
        expectSame("its change reaches the laptop", laptop, phoneB, 3_000)
        delay(2_500)
        main { phoneB.kill() }
        val phoneB2 = phone(dir("phoneB"))
        main { phoneB2.restoreQueue(savedItems, savedCurrent, 0) } // the queue file from before the change
        main { phoneB2.start(); phoneB2.setWatched(true) }
        expectSame("restarted: back on the shared queue, not its stale save", laptop, phoneB2, 6_000)
        delay(1_500)
        expectSame("and the laptop kept it", laptop, phoneB2, 1_000)
        main { phoneB2.setWatched(false) }
        phoneB2.close()

        // 10. The laptop restarts while the phone plays.
        println("\n10. Laptop restarts while the phone plays")
        check("phone relinks after restart", waitForLink(phone2))
        main { launchPlay(phone2) }
        waitFor(3_000) { phone2.isPlaying }
        laptop.close()
        delay(500)
        main { phone2.next() }
        delay(1_000)
        val laptop2 = laptop(dir("laptop"))
        main { laptop2.restoreQueue(listC, 0, 1_000) }
        main { laptop2.start(); laptop2.setWatched(true) }
        expectSame("restarted laptop takes the phone's queue", phone2, laptop2, 8_000)
        check("phone still plays", main { phone2.isPlaying })
        check("phone relinks to the new laptop", waitForLink(phone2, 20_000))
        main { phone2.next() }
        expectSame("live again after the restart", phone2, laptop2, 3_000, "link: next")
        delay(2_000)
        expectPosition("laptop follows the phone again", laptop2, main { phone2.position() }, 1_200)

        // 11. Quitting while playing: the other side shows it paused where it stopped.
        println("\n11. Quit while playing")
        val stoppedAt = main { phone2.pause(); phone2.position() }
        delay(300)
        expectPosition("laptop shows the phone's paused position", laptop2, stoppedAt, 400)
        main { launchPlay(laptop2) }
        waitFor(2_000) { laptop2.isPlaying }
        delay(1_500)
        val quitAt = main { laptop2.pause(); laptop2.position() }
        laptop2.close()
        delay(800)
        expectPosition("phone has where the laptop stopped", phone2, quitAt, 500)

        later(phone2, listB, listC)

        println("\nLatency (ms):")
        for ((key, values) in latencies) println("  $key: ${values.joinToString()}  (median ${values.sorted()[values.size / 2]})")
        println("\n$checks checks, $failures failed")
        io.cancel()
        root.deleteRecursively()
        failures == 0
    }

    /** Sections 12 on (one method would be too big for the JVM). */
    private suspend fun later(phone2: FakeDevice, listB: List<Song>, listC: List<Song>) {
        // 12. A big queue (1,500 songs) goes across quickly.
        println("\n12. Big queue")
        val laptop3 = laptop(dir("laptop"))
        main { laptop3.start(); laptop3.setWatched(true) }
        waitForLink(phone2, 20_000)
        val big = (repository.randomSongs(500) + repository.randomSongs(500) + repository.randomSongs(500)).distinctBy { it.id }
        main { laptop3.playList(big, 0, shuffle = true); laptop3.pause() }
        expectSame("${big.size}-song shuffled queue on the phone", laptop3, phone2, 5_000, "link: big queue")
        main { laptop3.next() }
        expectSame("next in the big queue", laptop3, phone2, 3_000, "link: next (big)")

        // 14. Many quick changes.
        println("\n14. Ten nexts in a row")
        main { repeat(10) { laptop3.next() } }
        expectSame("ten quick nexts settle on the phone", laptop3, phone2, 3_000)

        println("\n15. Stress: 20 rounds of edits from both sides")
        val random = java.util.Random(7)
        for (round in 1..20) {
            val device = if (random.nextBoolean()) laptop3 else phone2
            main {
                when (random.nextInt(4)) {
                    0 -> device.next()
                    1 -> device.moveUpNext(random.nextInt(8), random.nextInt(8))
                    2 -> device.removeUpNext(random.nextInt(5))
                    else -> device.seek(random.nextInt(100_000).toLong())
                }
            }
            delay(random.nextInt(60).toLong())
        }
        expectSame("both settle after the stress", laptop3, phone2, 5_000)
        delay(3_500)
        expectSame("still the same", laptop3, phone2, 500)
        checkServerMatches("server has it too", laptop3)

        println("\n16. Link drops mid-session")
        laptop3.disconnectAll()
        main { laptop3.next() }
        expectSame("a change while the link is down still arrives", laptop3, phone2, 5_000)
        check("the link comes back", waitForLink(phone2, 10_000))
        main { laptop3.moveUpNext(0, 3) }
        expectSame("live again", laptop3, phone2, 3_000, "link: reorder")

        println("\n17. Phone plays in a pocket (app closed), laptop follows")
        main { launchPlay(phone2) }
        waitFor(3_000) { phone2.isPlaying && !laptop3.isPlaying }
        main { phone2.setWatched(false) }
        delay(1_500)
        check("link stays up while the phone plays", phoneLinked(phone2))
        main { phone2.next() }
        expectSame("pocket next shows on the laptop", phone2, laptop3, 3_000, "link: next")
        delay(2_000)
        expectPosition("laptop follows the pocket phone's position", laptop3, main { phone2.position() }, 1_200)
        main { phone2.pause() }
        delay(500)
        check("laptop shows paused", main { !laptop3.isPlaying })
        expectPosition("at the phone's paused position (exact)", laptop3, main { phone2.position() }, 30)
        val dropped = waitFor(5_000) { !phoneLinked(phone2) }
        check("link closes once the phone is paused and closed", dropped != null)
        main { phone2.setWatched(true) }
        check("and relinks when opened", waitForLink(phone2))

        println("\n18. Play pressed on both at the same moment")
        repeat(3) { round ->
            main {
                launchPlay(phone2)
                launchPlay(laptop3)
            }
            delay(2_500)
            val playing = main { listOf(phone2.isPlaying, laptop3.isPlaying).count { it } }
            check("round ${round + 1}: exactly one plays (${if (main { phone2.isPlaying }) "phone" else "laptop"})", playing == 1)
            expectSame("round ${round + 1}: same queue", phone2, laptop3, 2_000)
            main { phone2.pause(); laptop3.pause() }
            delay(500)
        }

        println("\n19. Phone can't reach the server, but can reach the laptop")
        main { phone2.setWatched(false) }
        phone2.close()
        main { laptop3.playList(listB, 4); laptop3.pause() }
        delay(1_500)
        val offline = device(phoneKind, "offline-phone", "zotify", false, dir("phone"), noServer = true)
        main { offline.restoreQueue(listC, 0, 0) }
        main { offline.start(); offline.setWatched(true) }
        check("it links using the address it remembers", waitForLink(offline, 15_000))
        expectSame("and gets the laptop's queue over the link", laptop3, offline, 5_000)
        main { offline.moveUpNext(0, 2) }
        expectSame("its edit reaches the laptop", laptop3, offline, 3_000)
        delay(2_500)
        checkServerMatches("the laptop saves it to the server", laptop3)
        main { offline.setWatched(false) }
        offline.close()

        println("\n20. Takeover with no link (server only)")
        val other = device(phoneKind, "other", "zotify-test", false, dir("other"), wrongPassword = true)
        main { other.start() }
        delay(2_000)
        expectSame("other device in step", laptop3, other, 6_000)
        main { launchPlay(laptop3) }
        waitFor(3_000) { laptop3.isPlaying }
        delay(1_000)
        val t3 = elapsed()
        main { launchPlay(other) }
        val pausedLaptop = waitFor(15_000) { !laptop3.isPlaying }
        check("laptop pauses within the server check (${elapsed() - t3} ms)", pausedLaptop != null)
        main { other.pause() }
        other.close()

        println("\n22. Link drops while the phone plays (network change)")
        val phone6 = phone(dir("phone6"))
        main { phone6.start(); phone6.setWatched(true) }
        check("phone links", waitForLink(phone6, 15_000))
        expectSame("in step", laptop3, phone6, 5_000)
        main { launchPlay(phone6) }
        waitFor(3_000) { phone6.isPlaying && !laptop3.isPlaying }
        delay(1_500)
        main { laptop3.disconnectAll() }
        delay(6_000)
        check("phone relinked", waitForLink(phone6, 15_000))
        delay(1_500)
        expectPosition("laptop back with the phone's position after the drop", laptop3, main { phone6.position() }, 1_100)
        check("and follows it again", main { laptop3.otherDevicePlays() })
        main { phone6.pause() }
        delay(500)
        phone6.close()

        println("\n21. The playing phone is killed (no goodbye), then restarted")
        val phone4 = phone(dir("phone"))
        main { phone4.start(); phone4.setWatched(true) }
        check("phone links", waitForLink(phone4, 15_000))
        expectSame("in step", laptop3, phone4, 5_000)
        main { launchPlay(phone4) }
        waitFor(3_000) { phone4.isPlaying && !laptop3.isPlaying }
        delay(2_000)
        check("laptop follows it", main { laptop3.otherDevicePlays() })
        val keptItems = main { phone4.itemList() }
        val keptCurrent = main { phone4.currentIndex() }
        val killedAt = main { phone4.position().also { phone4.kill() } }
        delay(4_000)
        val a1 = main { laptop3.position() }
        delay(3_000)
        val a2 = main { laptop3.position() }
        check("laptop stops moving on once the link is gone (${a1 / 1000.0} s → ${a2 / 1000.0} s)", kotlin.math.abs(a2 - a1) < 300)
        check("and stops treating it as playing", main { !laptop3.otherDevicePlays() })
        val phone5 = phone(dir("phone"))
        // Its saved position lags (saved every few seconds while playing).
        main { phone5.restoreQueue(keptItems, keptCurrent, (killedAt - 4_000).coerceAtLeast(0)) }
        main { phone5.start(); phone5.setWatched(true) }
        check("restarted phone links", waitForLink(phone5, 15_000))
        expectSame("restarted phone: same queue", laptop3, phone5, 5_000)
        delay(2_500)
        expectPosition("restarted phone picks up where it was killed, not its old save", phone5, killedAt, 700)
        expectPosition("and the laptop shows the same", laptop3, main { phone5.position() }, 100)
        check("nobody plays", main { !laptop3.isPlaying && !phone5.isPlaying && !laptop3.otherDevicePlays() && !phone5.otherDevicePlays() })
        main { launchPlay(laptop3) }
        waitFor(3_000) { laptop3.isPlaying }
        delay(1_000)
        check("laptop plays again and the phone follows it", main { phone5.otherDevicePlays() })
        main { laptop3.pause() }
        delay(500)
        phone5.close()

        println("\n23. Likes and playlists")
        val phone7 = phone(dir("phone7"))
        main { phone7.hear(true) }
        main { phone7.start(); phone7.setWatched(true) }
        check("phone links", waitForLink(phone7, 15_000))
        delay(500)
        main { phone7.clearHeard() }
        val t7 = elapsed()
        main { laptop3.libraryChanged(likes = true, song = "song-1", liked = true) }
        val got = waitFor(2_000) { phone7.heard().isNotEmpty() }
        val first = main { phone7.heard().firstOrNull() }
        check("a like reaches the phone (${elapsed() - t7} ms)", got != null && first?.song == "song-1" && first.liked && first.likes)
        main { phone7.clearHeard() }
        main { laptop3.libraryChanged(playlists = true) }
        check("a playlist change reaches the phone", waitFor(2_000) { phone7.heard().any { it.playlists && !it.likes } } != null)
        main { laptop3.hear(true) }
        main { phone7.libraryChanged(likes = true, song = "song-2", liked = false) }
        check("an unlike reaches the laptop", waitFor(2_000) { laptop3.heard().any { it.song == "song-2" && !it.liked } } != null)
        // Not linked when it changed: told on relinking, once.
        main { phone7.setWatched(false) }
        waitFor(5_000) { !phoneLinked(phone7) }
        main { phone7.clearHeard() }
        main { laptop3.libraryChanged(playlists = true) }
        delay(500)
        check("nothing while not linked", main { phone7.heard().isEmpty() })
        main { phone7.setWatched(true) }
        check("relinks", waitForLink(phone7))
        check("caught up on relinking", waitFor(2_000) { phone7.heard().any { it.playlists } } != null)
        delay(500)
        val count = main { phone7.heard().size }
        main { phone7.setWatched(false) }
        waitFor(5_000) { !phoneLinked(phone7) }
        main { phone7.setWatched(true) }
        waitForLink(phone7)
        delay(1_000)
        check("but not again when nothing changed", main { phone7.heard().size } == count)
        main { laptop3.hear(false) }
        main { phone7.setWatched(false) }
        phone7.close()

        // 13. Signing out forgets what was shared.
        println("\n13. Reset (sign out)")
        val phone3 = phone(dir("phone"))
        main { phone3.start(); phone3.setWatched(true) }
        check("phone links", waitForLink(phone3, 15_000))
        main { phone3.reset() }
        check("reset closes the link", waitFor(5_000) { !phoneLinked(phone3) } != null)
        delay(3_000)
        check("and it stays closed (signed out)", !phoneLinked(phone3))
        phone3.close()
        laptop3.close()
    }

    private fun launchPlay(device: FakeDevice) {
        device.launchPlay()
    }

    private suspend fun waitForLink(device: FakeDevice, timeoutMs: Long = 12_000): Boolean =
        waitFor(timeoutMs) { phoneLinked(device) } != null

    private fun phoneLinked(device: FakeDevice): Boolean = device.linkLive()

    /** A repository whose every call fails as if there were no connection. */
    private fun brokenRepository(): MusicRepository {
        val client = OkHttpClient.Builder()
            .addInterceptor { throw java.io.IOException("No connection (test)") }
            .build()
        return MusicRepository(
            Retrofit.Builder()
                .baseUrl(SubsonicUrls.BASE)
                .client(client)
                .addConverterFactory(Json { ignoreUnknownKeys = true }.asConverterFactory("application/json".toMediaType()))
                .build()
                .create(SubsonicApi::class.java),
        )
    }

    /** The server's queue (via its note) rebuilds to what [device] has. */
    private suspend fun checkServerMatches(name: String, device: FakeDevice) {
        delay(1_500)
        val probe = LocalDevice("probe", "zotify-probe", false, dir("probe-${System.nanoTime()}"), repository, credentials)
        main { probe.start() }
        val ok = waitFor(8_000) { probe.currentId() != null && probe.currentId() == device.currentId() && probe.upNextFull() == device.upNextFull() }
        check(name, ok != null) { "\n        server: ${probe.view()}\n        ${device.label}: ${device.view()}" }
        probe.close()
    }
}
