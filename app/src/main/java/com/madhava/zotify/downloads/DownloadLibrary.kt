package com.madhava.zotify.downloads

import android.util.AtomicFile
import android.util.Log
import com.madhava.zotify.data.Song
import java.io.File
import java.io.IOException
import kotlinx.serialization.Serializable
import kotlinx.serialization.Transient
import kotlinx.serialization.json.Json

/** What kind of list a downloaded album or playlist is. */
@Serializable
enum class GroupKind { Album, Playlist, Liked }

/**
 * An album or playlist (or Liked Songs) downloaded as a whole: one item in Downloads, with
 * its songs as they were when it was downloaded. [key] is the list's name in the app
 * ("album:<id>", "playlist:<id>", "liked").
 */
@Serializable
data class DownloadGroup(
    val key: String,
    val kind: GroupKind,
    val title: String,
    /** The album's artist. */
    val subtitle: String? = null,
    val coverArtId: String? = null,
    /** Changes when a playlist's cover does. */
    val coverVersion: String? = null,
    val addedAt: Long,
    val songs: List<Song>,
)

/** A song downloaded on its own. */
@Serializable
data class DownloadedSong(val song: Song, val addedAt: Long)

/**
 * Why each downloaded song is on the phone: downloaded on its own ([singles]), or as part of a
 * downloaded album or playlist ([groups]), or both. A song's audio stays as long as anything
 * here still has it, so removing one playlist never takes a song another one needs.
 * Newest first, in both lists.
 */
@Serializable
data class DownloadLibrary(
    val groups: List<DownloadGroup> = emptyList(),
    val singles: List<DownloadedSong> = emptyList(),
) {
    /** Every song something here has. */
    @Transient
    val ownedIds: Set<String> = buildSet {
        singles.forEach { add(it.song.id) }
        groups.forEach { group -> group.songs.forEach { add(it.id) } }
    }

    /** Every song here, by id (for its title, cover, length…). */
    @Transient
    val songsById: Map<String, Song> = buildMap {
        groups.forEach { group -> group.songs.forEach { put(it.id, it) } }
        singles.forEach { put(it.song.id, it.song) }
    }

    fun owns(songId: String) = songId in ownedIds

    fun group(key: String): DownloadGroup? = groups.firstOrNull { it.key == key }

    fun hasSingle(songId: String) = singles.any { it.song.id == songId }

    /** All the songs in the order Downloads shows them (albums and playlists, then songs), each once. */
    fun playOrder(): List<Song> =
        (groups.flatMap { it.songs } + singles.map { it.song }).distinctBy { it.id }
}

/** What's needed to download an album or playlist as a whole. */
data class DownloadCollection(
    val key: String,
    val kind: GroupKind,
    val title: String,
    val subtitle: String? = null,
    val coverArtId: String? = null,
    val coverVersion: String? = null,
)

/**
 * Keeps the [DownloadLibrary] in a file. Written through [AtomicFile]: the old file stays until
 * the new one is complete, so a write cut off halfway (app killed, phone off) leaves the last
 * good version, never a broken one.
 */
class DownloadLibraryStore(file: File) {
    private val atomic = AtomicFile(file)
    private val json = Json {
        ignoreUnknownKeys = true
        encodeDefaults = true
    }

    /**
     * The saved library. Null if there's none yet (downloads made before albums and playlists
     * were kept as such) or it can't be read: the caller then rebuilds it from the downloads,
     * so nothing is ever lost because of it.
     */
    fun read(): DownloadLibrary? {
        return try {
            json.decodeFromString(DownloadLibrary.serializer(), atomic.readFully().decodeToString())
        } catch (e: java.io.FileNotFoundException) {
            null
        } catch (e: Exception) {
            Log.e(TAG, "Couldn't read the downloads library; rebuilding it", e)
            null
        }
    }

    /** Blocking; call it off the main thread, one write at a time. */
    @Throws(IOException::class)
    fun write(library: DownloadLibrary) {
        atomic.baseFile.parentFile?.mkdirs()
        val bytes = json.encodeToString(DownloadLibrary.serializer(), library).encodeToByteArray()
        val out = atomic.startWrite()
        try {
            out.write(bytes)
            atomic.finishWrite(out)
        } catch (e: IOException) {
            atomic.failWrite(out)
            throw e
        }
    }

    private companion object {
        const val TAG = "DownloadLibrary"
    }
}
