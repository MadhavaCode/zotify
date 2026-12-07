package com.madhava.zotify.playback

import com.madhava.zotify.data.Song
import java.io.File
import java.io.IOException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json

/** The queue as saved on disk. */
@Serializable
class SavedQueue(
    val songs: List<Song>,
    val shuffle: Boolean,
    val source: QueueSource,
)

/** Where in the queue you were. Saved often, so it's kept apart from the (bigger) queue. */
@Serializable
class SavedPosition(
    val songId: String,
    val index: Int,
    val positionMs: Long,
    /** Ids of the songs played before this one, oldest first (for "previous"). */
    val history: List<String> = emptyList(),
)

/**
 * Saves the queue and the play position in the app's private storage, so music picks up
 * where it left off after the app closes.
 */
class QueueStore(directory: File) {
    private val queueFile = File(directory, "queue.json")
    private val positionFile = File(directory, "position.json")
    private val json = Json { ignoreUnknownKeys = true }

    suspend fun load(): Pair<SavedQueue, SavedPosition?>? = withContext(Dispatchers.IO) {
        val queue = read<SavedQueue>(queueFile) ?: return@withContext null
        queue to read<SavedPosition>(positionFile)
    }

    suspend fun saveQueue(queue: SavedQueue) = withContext(Dispatchers.IO) {
        write(queueFile, json.encodeToString(SavedQueue.serializer(), queue))
    }

    /** Small enough to write straight away, even on the main thread. */
    fun savePosition(position: SavedPosition) {
        write(positionFile, json.encodeToString(SavedPosition.serializer(), position))
    }

    fun clear() {
        queueFile.delete()
        positionFile.delete()
    }

    private inline fun <reified T> read(file: File): T? =
        runCatching { json.decodeFromString<T>(file.readText()) }.getOrNull()

    /** Writes to a temporary file first, so a crash mid-write never leaves a broken file. */
    private fun write(file: File, text: String) {
        try {
            val temp = File(file.parentFile, file.name + ".tmp")
            temp.writeText(text)
            temp.renameTo(file)
        } catch (_: IOException) {
            // Not saved this time; the next save tries again.
        }
    }
}
