package com.madhava.zotify.playback

// The desktop app's Rust port (DesktopNative/crates/zotify-core/src/sync/) speaks the same
// messages and notes: keep the two compatible.

import com.madhava.zotify.data.Credentials
import com.madhava.zotify.data.Song
import java.io.InputStream
import java.io.OutputStream
import java.net.Inet4Address
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.NetworkInterface
import java.net.ServerSocket
import java.net.Socket
import java.security.MessageDigest
import java.security.SecureRandom
import java.util.concurrent.CopyOnWriteArrayList
import javax.crypto.Mac
import javax.crypto.spec.SecretKeySpec
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json

/** Likes and/or playlists changed (saved on the server) at [at] on one device; [song]: a single like ([liked]) or unlike. */
class LibraryChange(
    val at: Long,
    val likes: Boolean,
    val playlists: Boolean,
    val song: String? = null,
    val liked: Boolean = false,
)

/**
 * A direct connection between your devices over Tailscale, so a change on one shows on the
 * other at once (the server only answers; it can't tell a device that something changed).
 *
 * - The laptop listens ([listen]) on its Tailscale address; the phone connects while it's open
 *   or playing ([setWanted], to the addresses in [setPeers]). Then either side sends its queue
 *   whenever it changes ([send]); [onState] gets the other side's.
 * - Each side proves it knows your login (an HMAC over random challenges, keyed from the server,
 *   username and password) before anything else is read; nothing else gets in. Tailscale
 *   encrypts the traffic.
 * - One JSON message per line. A song's details travel once per connection: each message
 *   carries only the songs that weren't in the one before.
 */
class DeviceLink(
    /** Callbacks run here (the queue's own thread). */
    private val scope: CoroutineScope,
    private val device: String,
    private val name: String,
    private val credentials: () -> Credentials?,
    private val log: (String) -> Unit,
) {
    /** Another device's queue: its note (opaque here), the server layout and its songs (null if some are missing). */
    var onState: ((peer: String, note: String, songs: List<Song>?, currentIndex: Int, ageMs: Long) -> Unit)? = null

    /** A device connected (send it where things are). */
    var onConnected: ((peer: String) -> Unit)? = null

    private val io = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val json = Json { ignoreUnknownKeys = true; encodeDefaults = false; classDiscriminator = "t" }
    private val connections = CopyOnWriteArrayList<Connection>()
    private val random = SecureRandom()

    /** Whether a device is connected right now. */
    val connected: Boolean get() = connections.any { it.peer != null }

    /** Whether a device is connected and was heard from lately (both sides ping every [PING_MS]). */
    val live: Boolean get() = connections.any { it.peer != null && it.fresh }

    /** Whether [peer] is connected and was heard from lately. */
    fun isLive(peer: String): Boolean = connections.any { it.peer == peer && it.fresh }

    /** Likes or playlists changed on a linked device. */
    var onLibrary: ((peer: String, change: LibraryChange) -> Unit)? = null

    /** Tells linked devices that likes or playlists changed here (already saved on the server). */
    fun sendLibrary(change: LibraryChange) {
        val frame = Frame.Library(change.at, change.likes, change.playlists, change.song, change.liked)
        for (connection in connections) connection.sendFrame(frame)
    }

    /** The link to a device closed (and no other link to it is open). */
    var onDisconnected: ((peer: String) -> Unit)? = null

    // Listening (the laptop)

    @Volatile private var listenAddress: String? = null
    @Volatile private var serverSocket: ServerSocket? = null
    private var listenJob: Job? = null

    /** Where this device listens ("100.x.y.z:port"), or null. */
    val address: String? get() = listenAddress

    /** Listens on this device's Tailscale address (found again if Tailscale wasn't up yet). */
    fun listen(port: Int = PORT) {
        if (listenJob?.isActive == true) return
        listenJob = io.launch {
            while (isActive) {
                val host = tailscaleAddress()
                if (host == null) {
                    delay(RETRY_LISTEN_MS)
                    continue
                }
                val server = try {
                    ServerSocket().apply {
                        reuseAddress = true
                        bind(InetSocketAddress(host, port))
                    }
                } catch (e: Exception) {
                    log("Couldn't listen on ${host.hostAddress}:$port: $e")
                    delay(RETRY_LISTEN_MS)
                    continue
                }
                serverSocket = server
                listenAddress = "${host.hostAddress}:$port"
                try {
                    while (isActive) {
                        val socket = server.accept()
                        io.launch { Connection(socket, dialer = false).run() }
                    }
                } catch (e: Exception) {
                    if (e is CancellationException) throw e
                } finally {
                    listenAddress = null
                    serverSocket = null
                    runCatching { server.close() }
                }
            }
        }
    }

    // Connecting (the phone)

    @Volatile private var wanted = false
    @Volatile private var peers: Set<String> = emptySet()
    private val wake = Channel<Unit>(Channel.CONFLATED)
    private var dialJob: Job? = null

    /** The addresses of devices that listen. */
    fun setPeers(addresses: Collection<String>) {
        val new = addresses.toSet()
        if (new == peers) return
        peers = new
        wake.trySend(Unit)
    }

    /** Connect (while the app is open or playing) or not. */
    fun setWanted(wanted: Boolean) {
        if (this.wanted == wanted) return
        this.wanted = wanted
        if (!wanted) {
            // Not needed any more: what's waiting (e.g. "paused") still goes out first.
            for (connection in connections) if (connection.dialer) connection.finish()
            return
        }
        wake.trySend(Unit)
        if (dialJob?.isActive == true) return
        dialJob = io.launch { dialLoop() }
    }

    /** Try at once (e.g. the other device just showed up on the server). */
    fun retryNow() {
        wake.trySend(Unit)
    }

    private suspend fun dialLoop() {
        var backoff = FIRST_RETRY_MS
        while (wanted) {
            val targets = peers
            if (targets.isEmpty() || credentials() == null) {
                wake.receive()
                continue
            }
            var reached = false
            for (target in targets) {
                if (!wanted) break
                val socket = connect(target) ?: continue
                // Linked until it closes; a link that never got going counts as not reached.
                if (Connection(socket, dialer = true).run()) {
                    reached = true
                    backoff = FIRST_RETRY_MS
                }
            }
            if (!reached && wanted) {
                withTimeoutOrNull(backoff) { wake.receive() }
                backoff = (backoff * 2).coerceAtMost(MAX_RETRY_MS)
            }
        }
    }

    private fun connect(target: String): Socket? {
        val host = target.substringBeforeLast(':')
        val port = target.substringAfterLast(':').toIntOrNull() ?: return null
        val socket = Socket()
        return try {
            socket.tcpNoDelay = true
            socket.connect(InetSocketAddress(host, port), CONNECT_TIMEOUT_MS)
            socket
        } catch (e: Exception) {
            runCatching { socket.close() }
            null
        }
    }

    // Sending

    /**
     * Sends this device's queue to every connected device: its [note], the server layout [ids]
     * with its [currentIndex], and the songs for those ids ([songs], by id).
     */
    fun send(note: String, ids: List<String>, currentIndex: Int, songs: Map<String, Song>, ageMs: Long) {
        for (connection in connections) connection.sendState(note, ids, currentIndex, songs, ageMs)
    }

    /** Closes every connection (listening goes on). */
    fun disconnectAll() {
        for (connection in connections) connection.close()
    }

    /** Closes every connection and stops listening (quitting). */
    fun close() {
        wanted = false
        listenJob?.cancel()
        listenJob = null
        runCatching { serverSocket?.close() }
        for (connection in connections) connection.close()
    }

    // One connection

    private inner class Connection(private val socket: Socket, val dialer: Boolean) {
        /** The other device, once it has proved who it is. */
        @Volatile var peer: String? = null
        @Volatile private var heardAt = System.nanoTime()
        val fresh: Boolean get() = System.nanoTime() - heardAt < LIVE_NS
        private val outbox = Channel<Frame>(Channel.UNLIMITED)
        /** The ids of the last state sent: the other side has those songs. */
        private var sentIds: Set<String> = emptySet()
        /** The songs of the last state received. */
        private var receivedSongs: Map<String, Song> = emptyMap()

        /** Runs the connection until it closes. Returns whether the other side proved who it is. */
        suspend fun run(): Boolean {
            val key = credentials()?.let(::keyOf)
            if (key == null) {
                close()
                return false
            }
            connections += this
            try {
                socket.tcpNoDelay = true
                socket.soTimeout = READ_TIMEOUT_MS
                val input = socket.getInputStream().buffered(64 * 1024)
                val output = socket.getOutputStream()
                val writer = io.launch { writeLoop(output) }
                val pinger = io.launch {
                    while (isActive) {
                        delay(PING_MS)
                        outbox.trySend(Frame.Ping)
                    }
                }
                try {
                    if (!handshake(input, key)) return false
                    val peer = peer ?: return false
                    scope.launch { onConnected?.invoke(peer) }
                    while (true) {
                        val line = readLine(input, MAX_LINE) ?: break
                        heardAt = System.nanoTime()
                        val frame = try {
                            json.decodeFromString(Frame.serializer(), line)
                        } catch (e: Exception) {
                            continue // Something newer than this app understands.
                        }
                        when (frame) {
                            is Frame.State -> received(peer, frame)
                            is Frame.Library -> scope.launch {
                                onLibrary?.invoke(peer, LibraryChange(frame.at, frame.likes, frame.playlists, frame.song, frame.liked))
                            }
                            else -> Unit
                        }
                    }
                } finally {
                    writer.cancel()
                    pinger.cancel()
                }
            } catch (e: Exception) {
                if (e is CancellationException) throw e
            } finally {
                connections -= this
                close()
                peer?.let {
                    log("Link to $it closed")
                    if (connections.none { other -> other.peer == it }) onDisconnected?.invoke(it)
                }
            }
            return peer != null
        }

        /** Both sides say hello with a random challenge, then answer the other's. */
        private fun handshake(input: InputStream, key: ByteArray): Boolean {
            val mine = ByteArray(16).also(random::nextBytes).toHex()
            outbox.trySend(Frame.Hello(mine, device, name))
            val hello = readLine(input, MAX_HELLO)?.let {
                runCatching { json.decodeFromString(Frame.serializer(), it) }.getOrNull()
            } as? Frame.Hello ?: return false
            if (hello.device == device || hello.nonce.length < 16) return false
            val myRole = if (dialer) "dial" else "listen"
            val theirRole = if (dialer) "listen" else "dial"
            outbox.trySend(Frame.Proof(hmac(key, "$myRole|${hello.nonce}|$mine")))
            val proof = readLine(input, MAX_HELLO)?.let {
                runCatching { json.decodeFromString(Frame.serializer(), it) }.getOrNull()
            } as? Frame.Proof ?: return false
            val expected = hmac(key, "$theirRole|$mine|${hello.nonce}")
            if (!MessageDigest.isEqual(expected.toByteArray(), proof.proof.toByteArray())) {
                log("A device that doesn't know your login tried to connect")
                return false
            }
            peer = hello.device
            log("Linked with ${hello.name}")
            return true
        }

        private fun received(peer: String, frame: Frame.State) {
            val known = HashMap<String, Song>(receivedSongs.size + frame.songs.size)
            known.putAll(receivedSongs)
            for (song in frame.songs) known[song.id] = song
            val songs = frame.ids.map { known[it] }
            val complete = songs.all { it != null }
            receivedSongs = if (complete) frame.ids.associateWith { known.getValue(it) } else known
            @Suppress("UNCHECKED_CAST")
            val list = if (complete) songs as List<Song> else null
            scope.launch { onState?.invoke(peer, frame.note, list, frame.currentIndex, frame.age) }
        }

        fun sendState(note: String, ids: List<String>, currentIndex: Int, songs: Map<String, Song>, ageMs: Long) {
            if (peer == null) return
            val previous = sentIds
            val fresh = LinkedHashMap<String, Song>()
            for (id in ids) if (id !in previous) songs[id]?.let { fresh[id] = it }
            sentIds = ids.toHashSet()
            outbox.trySend(Frame.State(note, ids, currentIndex, fresh.values.toList(), ageMs))
        }

        private suspend fun writeLoop(output: OutputStream) {
            val writer = output.bufferedWriter()
            for (frame in outbox) {
                writer.write(json.encodeToString(Frame.serializer(), frame))
                writer.write("\n")
                // Everything waiting goes out together.
                while (true) {
                    val more = outbox.tryReceive().getOrNull() ?: break
                    writer.write(json.encodeToString(Frame.serializer(), more))
                    writer.write("\n")
                }
                writer.flush()
            }
            // Finished (see [finish]): the other side reads the end and closes too.
            runCatching { socket.shutdownOutput() }
        }

        fun sendFrame(frame: Frame) {
            if (peer == null) return
            outbox.trySend(frame)
        }

        /** Sends what's waiting, then closes (at most [FINISH_MS] later). */
        fun finish() {
            outbox.close()
            io.launch {
                delay(FINISH_MS)
                runCatching { socket.close() }
            }
        }

        fun close() {
            outbox.close()
            runCatching { socket.close() }
        }
    }

    /** The messages on the wire. */
    @Serializable
    private sealed interface Frame {
        @Serializable
        @SerialName("hello")
        class Hello(val nonce: String, val device: String, val name: String) : Frame

        @Serializable
        @SerialName("proof")
        class Proof(val proof: String) : Frame

        @Serializable
        @SerialName("state")
        class State(
            val note: String,
            val ids: List<String>,
            val currentIndex: Int,
            val songs: List<Song> = emptyList(),
            /** How far the song has moved on (ms) since the note's position, when sent. */
            val age: Long = 0L,
        ) : Frame

        /** Likes or playlists were changed on the server by the sender (see [sendLibrary]). */
        @Serializable
        @SerialName("library")
        class Library(
            /** When the sender last changed them (its clock); only compared with its own earlier ones. */
            val at: Long,
            val likes: Boolean = false,
            val playlists: Boolean = false,
            /** A single like or unlike: the song, and whether it's liked now. */
            val song: String? = null,
            val liked: Boolean = false,
        ) : Frame

        @Serializable
        @SerialName("ping")
        data object Ping : Frame
    }

    private companion object {
        const val PORT = 47653
        const val FINISH_MS = 2_000L
        const val CONNECT_TIMEOUT_MS = 2_500
        const val READ_TIMEOUT_MS = 35_000
        const val PING_MS = 10_000L
        const val LIVE_NS = 25_000_000_000L
        const val FIRST_RETRY_MS = 1_000L
        const val MAX_RETRY_MS = 15_000L
        const val RETRY_LISTEN_MS = 15_000L
        const val MAX_HELLO = 4_096
        const val MAX_LINE = 16 * 1024 * 1024

        /** A key only your devices can make: from the server, username and password. */
        fun keyOf(credentials: Credentials): ByteArray = MessageDigest.getInstance("SHA-256").digest(
            "zotify-link/1\n${credentials.serverUrl}\n${credentials.username}\n${credentials.password}".toByteArray(),
        )

        fun hmac(key: ByteArray, text: String): String {
            val mac = Mac.getInstance("HmacSHA256")
            mac.init(SecretKeySpec(key, "HmacSHA256"))
            return mac.doFinal(text.toByteArray()).toHex()
        }

        fun ByteArray.toHex(): String = joinToString("") { "%02x".format(it) }

        /** This device's Tailscale IPv4 address (100.64.0.0/10), if Tailscale is up. */
        fun tailscaleAddress(): InetAddress? = runCatching {
            NetworkInterface.getNetworkInterfaces().toList()
                .filter { it.isUp }
                .flatMap { it.inetAddresses.toList() }
                .firstOrNull { address ->
                    val bytes = address.address
                    address is Inet4Address && bytes[0].toInt() and 0xff == 100 && bytes[1].toInt() and 0xc0 == 64
                }
        }.getOrNull()

        /** One line (without its end), or null at the end of the stream. Longer than [max]: an error. */
        fun readLine(input: InputStream, max: Int): String? {
            val buffer = java.io.ByteArrayOutputStream()
            while (true) {
                val byte = input.read()
                if (byte < 0) return if (buffer.size() == 0) null else buffer.toString(Charsets.UTF_8.name())
                if (byte == '\n'.code) return buffer.toString(Charsets.UTF_8.name())
                buffer.write(byte)
                if (buffer.size() > max) throw java.io.IOException("Line too long")
            }
        }
    }
}
