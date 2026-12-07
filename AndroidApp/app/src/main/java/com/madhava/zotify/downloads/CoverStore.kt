package com.madhava.zotify.downloads

import com.madhava.zotify.data.CoverSize
import com.madhava.zotify.data.SubsonicUrls
import java.io.File
import java.io.IOException
import java.net.URLDecoder
import java.net.URLEncoder
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import okhttp3.Interceptor
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Protocol
import okhttp3.Request
import okhttp3.Response
import okhttp3.ResponseBody.Companion.toResponseBody

/**
 * The cover art of downloaded songs, kept as files on the phone so lists, the player, the
 * notification and the lock screen show it with no connection. [LocalCoverInterceptor]
 * answers cover requests from here before they reach the network.
 */
class CoverStore(private val directory: File) {

    /** The stored picture for [coverArtId]: the size asked for if there is one, otherwise the other size. */
    fun find(coverArtId: String, size: Int?): File? {
        val exact = size?.let { file(coverArtId, it) }?.takeIf { it.isFile }
        return exact ?: SIZES.map { file(coverArtId, it) }.firstOrNull { it.isFile }
    }

    /**
     * Makes the stored covers exactly [wanted]: fetches the missing ones (through [client]) and
     * deletes the ones no download uses any more. A cover that can't be fetched now (no
     * connection) is simply tried again next time. Blocking; call it off the main thread.
     */
    suspend fun sync(wanted: Set<String>, client: OkHttpClient) {
        directory.mkdirs()
        directory.listFiles()?.forEach { file ->
            currentCoroutineContext().ensureActive()
            val id = idOf(file.name)
            // Leftover temporary files, and covers of songs that are no longer downloaded.
            if (id == null || id !in wanted) file.delete()
        }
        for (id in wanted) {
            for (size in SIZES) {
                currentCoroutineContext().ensureActive()
                val target = file(id, size)
                if (target.isFile) continue
                if (!fetch(client, id, size, target)) return // No connection: the rest can wait too.
            }
        }
    }

    /** Deletes the stored pictures of [coverArtId] (it changed), so the next [sync] fetches them again. Blocking. */
    fun forget(coverArtId: String) {
        SIZES.forEach { file(coverArtId, it).delete() }
    }

    /** Fetches one cover into [target]. False if it couldn't be fetched. */
    private fun fetch(client: OkHttpClient, coverArtId: String, size: Int, target: File): Boolean {
        val request = Request.Builder()
            .url(SubsonicUrls.coverArt(coverArtId, size))
            // Straight from the server, never answered from the covers already stored.
            .tag(CoverFetch::class.java, CoverFetch)
            .build()
        return try {
            client.newCall(request).execute().use { response ->
                val body = response.body
                val type = body.contentType()
                if (!response.isSuccessful || type == null || type.type != "image") return true // Not a picture: skip it.
                val bytes = body.bytes()
                if (bytes.isEmpty()) return true
                // Written beside it first, then renamed: a half-written file never looks finished.
                val temp = File(directory, target.name + TEMP_SUFFIX)
                temp.writeBytes(bytes)
                if (!temp.renameTo(target)) temp.delete()
                true
            }
        } catch (_: IOException) {
            false
        }
    }

    private fun file(coverArtId: String, size: Int) = File(directory, URLEncoder.encode(coverArtId, "UTF-8") + "_" + size)

    /** The cover id a stored file belongs to, or null for anything else. */
    private fun idOf(name: String): String? {
        if (name.endsWith(TEMP_SUFFIX)) return null
        val size = name.substringAfterLast('_', "").toIntOrNull() ?: return null
        if (size !in SIZES) return null
        return runCatching { URLDecoder.decode(name.substringBeforeLast('_'), "UTF-8") }.getOrNull()
    }

    /** Marks a request that must go to the server. */
    object CoverFetch

    private companion object {
        val SIZES = listOf(CoverSize.LARGE, CoverSize.SMALL)
        const val TEMP_SUFFIX = ".tmp"
    }
}

/** Answers requests for the covers of downloaded songs from the phone, before the network is tried. */
class LocalCoverInterceptor(private val covers: CoverStore) : Interceptor {
    override fun intercept(chain: Interceptor.Chain): Response {
        val request = chain.request()
        val url = request.url
        if (url.host == SubsonicUrls.HOST && url.encodedPath.endsWith("/getCoverArt") &&
            request.tag(CoverStore.CoverFetch::class.java) == null
        ) {
            val id = url.queryParameter("id")
            val file = id?.let { covers.find(it, url.queryParameter("size")?.toIntOrNull()) }
            // Read whole (covers are small), so a cover removed meanwhile can't cut it short.
            val bytes = file?.let { runCatching { it.readBytes() }.getOrNull() }?.takeIf { it.isNotEmpty() }
            if (bytes != null) {
                // A playlist's cover changes with its songs ("rev"): the server's is the one to
                // show, and the stored one only stands in when the server can't be reached.
                if (url.queryParameter("rev") == null) return stored(request, bytes)
                val response = try {
                    chain.proceed(request)
                } catch (e: IOException) {
                    return stored(request, bytes)
                }
                if (response.isSuccessful) return response
                response.close()
                return stored(request, bytes)
            }
        }
        return chain.proceed(request)
    }

    private fun stored(request: okhttp3.Request, bytes: ByteArray): Response = Response.Builder()
        .request(request)
        .protocol(Protocol.HTTP_1_1)
        .code(200)
        .message("OK")
        .body(bytes.toResponseBody(IMAGE))
        .build()

    private companion object {
        // Decoders read the real format from the file itself.
        val IMAGE = "image/jpeg".toMediaType()
    }
}
