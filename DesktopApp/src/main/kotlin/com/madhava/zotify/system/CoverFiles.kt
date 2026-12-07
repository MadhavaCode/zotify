package com.madhava.zotify.system

import com.madhava.zotify.AppDirs
import com.madhava.zotify.data.CoverSize
import com.madhava.zotify.data.SubsonicUrls
import java.io.File
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import okhttp3.OkHttpClient
import okhttp3.Request

/**
 * Covers saved as files for the desktop's media controls, which show a cover from a file
 * (a server address would carry your sign-in). Kept in ~/.cache/zotify-desktop/covers; the
 * newest [KEEP] stay.
 */
class CoverFiles(private val client: OkHttpClient) {
    private val directory = File(AppDirs.cache, "covers")

    /** The cover saved as a file (fetched first if needed), or null if it can't be had. */
    suspend fun file(coverArtId: String): File? = withContext(Dispatchers.IO) {
        val name = coverArtId.map { if (it.isLetterOrDigit() || it == '-' || it == '_') it else '_' }.joinToString("")
        val file = File(directory, "$name.jpg")
        if (file.isFile && file.length() > 0) {
            file.setLastModified(System.currentTimeMillis())
            return@withContext file
        }
        try {
            directory.mkdirs()
            val request = Request.Builder().url(SubsonicUrls.coverArt(coverArtId, CoverSize.LARGE)).build()
            client.newCall(request).execute().use { response ->
                if (!response.isSuccessful) return@withContext null
                val temp = File(directory, "$name.tmp")
                temp.outputStream().use { response.body.byteStream().copyTo(it) }
                if (!temp.renameTo(file)) return@withContext null
            }
            trim()
            file
        } catch (e: Exception) {
            null
        }
    }

    private fun trim() {
        val files = directory.listFiles { f -> f.name.endsWith(".jpg") } ?: return
        if (files.size <= KEEP) return
        files.sortedByDescending { it.lastModified() }.drop(KEEP).forEach { it.delete() }
    }

    private companion object {
        const val KEEP = 50
    }
}
