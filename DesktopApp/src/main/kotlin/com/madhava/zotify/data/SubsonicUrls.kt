package com.madhava.zotify.data

import java.net.URLEncoder

/**
 * URLs for the Subsonic API use a fixed placeholder host. [SubsonicInterceptor] swaps in
 * the real server and adds fresh auth to every request.
 *
 * Because these URLs never change, image and audio caches can recognize them, and no
 * password token ever ends up stored inside a URL.
 */
object SubsonicUrls {
    const val HOST = "server.zotify.invalid"
    const val BASE = "http://$HOST/rest/"

    /** The original file, never transcoded (the server is too slow for that). */
    fun stream(songId: String) = "${BASE}stream?id=${encode(songId)}&format=raw"

    /**
     * [version] changes the address when the picture changes under the same id (a playlist's
     * cover is a collage of its songs), so caches fetch the new one. The server ignores it.
     * Not called "v": that's the API version, which Navidrome reads from the first "v" it finds.
     */
    fun coverArt(coverArtId: String, size: Int, version: String? = null) =
        "${BASE}getCoverArt?id=${encode(coverArtId)}&size=$size" + (version?.let { "&rev=${encode(it)}" } ?: "")

    private fun encode(value: String) = URLEncoder.encode(value, "UTF-8")
}

/** Cover art sizes in pixels. Few sizes = more cache hits. */
object CoverSize {
    const val SMALL = 160
    const val LARGE = 600
}
