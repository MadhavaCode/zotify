package com.madhava.zotify.system

import com.madhava.zotify.playback.PlayerState
import org.freedesktop.dbus.DBusPath
import org.freedesktop.dbus.annotations.DBusInterfaceName
import org.freedesktop.dbus.connections.impl.DBusConnection
import org.freedesktop.dbus.connections.impl.DBusConnectionBuilder
import org.freedesktop.dbus.exceptions.DBusException
import org.freedesktop.dbus.interfaces.DBusInterface
import org.freedesktop.dbus.interfaces.Properties
import org.freedesktop.dbus.messages.DBusSignal
import org.freedesktop.dbus.types.Variant

/** MPRIS's main interface: what every media player on the desktop offers. */
@Suppress("FunctionName")
@DBusInterfaceName("org.mpris.MediaPlayer2")
interface MediaPlayer2 : DBusInterface {
    fun Raise()
    fun Quit()
}

/** MPRIS's player interface: media keys, the desktop's media controls and `playerctl` use it. */
@Suppress("FunctionName", "LocalVariableName")
@DBusInterfaceName("org.mpris.MediaPlayer2.Player")
interface MediaPlayer2Player : DBusInterface {
    fun Next()
    fun Previous()
    fun Pause()
    fun PlayPause()
    fun Stop()
    fun Play()
    fun Seek(Offset: Long)
    fun SetPosition(TrackId: DBusPath, Position: Long)
    fun OpenUri(Uri: String)

    /** The position jumped (a seek), in microseconds. */
    class Seeked(path: String, @Suppress("unused") val position: Long) : DBusSignal(path, position)
}

/** What the media controls can ask of Zotify. Called on D-Bus's threads: hop to the main thread. */
interface MprisControls {
    fun raise()
    fun quit()
    fun play()
    fun pause()
    fun playPause()
    fun next()
    fun previous()
    fun seekTo(positionMs: Long)
    fun setShuffle(enabled: Boolean)
    /** The player now (read from any thread). */
    fun state(): PlayerState
}

/**
 * Zotify on the session bus as an MPRIS player ("org.mpris.MediaPlayer2.zotify"): media keys,
 * the desktop's media widget and `playerctl -p zotify` see and control what's playing.
 * Owning that name is also how only one Zotify runs: a second launch finds it taken and asks
 * this one to show its window instead ([raiseRunning]).
 */
class Mpris private constructor(private val connection: DBusConnection) : MediaPlayer2, MediaPlayer2Player, Properties {
    @Volatile var controls: MprisControls? = null

    /** What the player looked like when last announced, so only changes are sent. */
    private var announced: Map<String, Variant<*>> = emptyMap()
    private var lastState: PlayerState? = null
    @Volatile private var coverFile: String? = null
    @Volatile private var coverFor: String? = null

    override fun getObjectPath() = OBJECT_PATH

    override fun Raise() { controls?.raise() }

    override fun Quit() { controls?.quit() }

    override fun Next() { controls?.next() }

    override fun Previous() { controls?.previous() }

    override fun Pause() { controls?.pause() }

    override fun PlayPause() { controls?.playPause() }

    override fun Stop() { controls?.pause() }

    override fun Play() { controls?.play() }

    override fun Seek(Offset: Long) {
        val state = controls?.state() ?: return
        if (state.nowPlaying == null) return
        val target = state.positionNow() + Offset / 1000
        if (target >= state.durationMs && state.durationMs > 0) controls?.next() else controls?.seekTo(target.coerceAtLeast(0L))
    }

    override fun SetPosition(TrackId: DBusPath, Position: Long) {
        val state = controls?.state() ?: return
        val song = state.nowPlaying ?: return
        if (TrackId.path != trackPath(song.songId) || Position < 0) return
        if (state.durationMs > 0 && Position / 1000 > state.durationMs) return
        controls?.seekTo(Position / 1000)
    }

    override fun OpenUri(Uri: String) {
        // Zotify plays your library only.
    }

    override fun <A : Any?> Get(interfaceName: String, propertyName: String): A {
        @Suppress("UNCHECKED_CAST")
        return GetAll(interfaceName)[propertyName]?.value as A
            ?: throw org.freedesktop.dbus.errors.UnknownProperty("No property $propertyName")
    }

    override fun <A : Any?> Set(interfaceName: String, propertyName: String, value: A) {
        when {
            interfaceName == PLAYER_INTERFACE && propertyName == "Shuffle" && value is Boolean -> controls?.setShuffle(value)
            // Volume is the system's (its keys and sliders already work); Zotify's stays at 100 %.
            interfaceName == PLAYER_INTERFACE && propertyName == "Volume" -> Unit
            else -> throw org.freedesktop.dbus.errors.PropertyReadOnly("$propertyName is read-only")
        }
    }

    override fun GetAll(interfaceName: String): Map<String, Variant<*>> = when (interfaceName) {
        ROOT_INTERFACE -> mapOf(
            "CanQuit" to Variant(true),
            "CanRaise" to Variant(true),
            "HasTrackList" to Variant(false),
            "Identity" to Variant("Zotify"),
            "DesktopEntry" to Variant("zotify-desktop"),
            "SupportedUriSchemes" to Variant(arrayOf<String>(), "as"),
            "SupportedMimeTypes" to Variant(arrayOf<String>(), "as"),
        )
        PLAYER_INTERFACE -> {
            val state = controls?.state() ?: PlayerState()
            playerProperties(state) + ("Position" to Variant(state.positionNow() * 1000))
        }
        else -> emptyMap()
    }

    /**
     * The player changed: tells the desktop what's different (it asks for the position itself
     * when it needs it, except after a seek, which is announced).
     */
    @Synchronized
    fun update(state: PlayerState) {
        val previous = lastState
        lastState = state
        val properties = playerProperties(state)
        val changed = properties.filter { (name, value) -> announced[name]?.value?.let { same(it, value.value) } != true }
        announced = properties
        if (changed.isNotEmpty()) {
            send(Properties.PropertiesChanged(OBJECT_PATH, PLAYER_INTERFACE, changed, emptyList()))
        }
        // A jump in position (a seek, not just time passing) is announced too.
        if (previous != null && previous.nowPlaying?.songId == state.nowPlaying?.songId) {
            val expected = previous.positionNow(state.positionAtMs)
            if (kotlin.math.abs(expected - state.positionMs) > SEEK_SLACK_MS) {
                send(MediaPlayer2Player.Seeked(OBJECT_PATH, state.positionMs * 1000))
            }
        }
    }

    /** The current song's cover is saved at [path] (a local file); shown from the next update on. */
    fun setCover(songId: String, path: String?) {
        coverFor = songId
        coverFile = path
        lastState?.let(::update)
    }

    private fun playerProperties(state: PlayerState): Map<String, Variant<*>> {
        val song = state.nowPlaying
        val status = when {
            song == null -> "Stopped"
            state.playWhenReady && state.error == null -> "Playing"
            else -> "Paused"
        }
        val metadata = LinkedHashMap<String, Variant<*>>()
        if (song != null) {
            metadata["mpris:trackid"] = Variant(DBusPath(trackPath(song.songId)))
            metadata["xesam:title"] = Variant(song.title)
            metadata["xesam:artist"] = Variant(arrayOf(song.artist), "as")
            if (state.durationMs > 0) metadata["mpris:length"] = Variant(state.durationMs * 1000)
            val cover = coverFile
            if (cover != null && coverFor == song.songId) metadata["mpris:artUrl"] = Variant("file://$cover")
        } else {
            metadata["mpris:trackid"] = Variant(DBusPath(NO_TRACK))
        }
        val hasSong = song != null
        return linkedMapOf(
            "PlaybackStatus" to Variant(status),
            "LoopStatus" to Variant("Playlist"),
            "Shuffle" to Variant(state.shuffle),
            "Rate" to Variant(1.0),
            "MinimumRate" to Variant(1.0),
            "MaximumRate" to Variant(1.0),
            "Volume" to Variant(1.0),
            "Metadata" to Variant(metadata, "a{sv}"),
            "CanGoNext" to Variant(hasSong),
            "CanGoPrevious" to Variant(hasSong),
            "CanPlay" to Variant(true),
            "CanPause" to Variant(hasSong),
            "CanSeek" to Variant(hasSong && state.durationMs > 0),
            "CanControl" to Variant(true),
        )
    }

    private fun same(a: Any?, b: Any?): Boolean = when {
        a is Map<*, *> && b is Map<*, *> -> a.keys == b.keys && a.keys.all { same((a[it] as? Variant<*>)?.value, (b[it] as? Variant<*>)?.value) }
        a is Array<*> && b is Array<*> -> a.contentEquals(b)
        else -> a == b
    }

    private fun send(signal: DBusSignal) {
        try {
            connection.sendMessage(signal)
        } catch (e: Exception) {
            System.err.println("MPRIS: couldn't announce a change: $e")
        }
    }

    fun close() {
        runCatching { connection.releaseBusName(BUS_NAME) }
        runCatching { connection.close() }
    }

    companion object {
        const val BUS_NAME = "org.mpris.MediaPlayer2.zotify"
        const val OBJECT_PATH = "/org/mpris/MediaPlayer2"
        private const val ROOT_INTERFACE = "org.mpris.MediaPlayer2"
        private const val PLAYER_INTERFACE = "org.mpris.MediaPlayer2.Player"
        private const val NO_TRACK = "/org/mpris/MediaPlayer2/TrackList/NoTrack"
        private const val SEEK_SLACK_MS = 1_500L

        /** A D-Bus object path for a song (letters, digits and _ only). */
        private fun trackPath(songId: String) =
            "/com/madhava/zotify/track/" + songId.map { if (it.isLetterOrDigit() && it.code < 128) it else '_' }.joinToString("")

        /**
         * Takes the bus name and offers Zotify on it. Null if another Zotify already has it.
         * Throws if there's no session bus at all.
         */
        fun claim(): Mpris? {
            val connection = DBusConnectionBuilder.forSessionBus().withShared(false).build()
            try {
                connection.requestBusName(BUS_NAME)
            } catch (e: DBusException) {
                connection.close()
                return null
            }
            val mpris = Mpris(connection)
            connection.exportObject(OBJECT_PATH, mpris)
            return mpris
        }

        /** Opens and closes a D-Bus connection, nothing else (the build's training run). */
        fun warmUp() {
            runCatching { DBusConnectionBuilder.forSessionBus().withShared(false).build().close() }
        }

        /** Asks the Zotify that's already running to show its window. */
        fun raiseRunning() {
            DBusConnectionBuilder.forSessionBus().withShared(false).build().use { connection ->
                connection.getRemoteObject(BUS_NAME, OBJECT_PATH, MediaPlayer2::class.java).Raise()
            }
        }
    }
}
