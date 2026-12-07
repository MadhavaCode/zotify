package com.madhava.zotify.ui

import coil3.ImageLoader
import coil3.SingletonImageLoader
import coil3.disk.DiskCache
import coil3.memory.MemoryCache
import coil3.network.okhttp.OkHttpNetworkFetcherFactory
import coil3.request.crossfade
import com.madhava.zotify.AppDirs
import okhttp3.OkHttpClient
import okio.Path.Companion.toOkioPath

/**
 * Cover art goes through the same signed-in HTTP client as everything else, is kept on disk in
 * ~/.cache/zotify-desktop/images, and only a small set of decoded covers stays in memory.
 */
fun installImageLoader(client: OkHttpClient) {
    SingletonImageLoader.setSafe { context ->
        ImageLoader.Builder(context)
            .components { add(OkHttpNetworkFetcherFactory(callFactory = { client })) }
            .memoryCache {
                MemoryCache.Builder()
                    .maxSizeBytes(MEMORY_CACHE_BYTES)
                    .build()
            }
            .diskCache {
                DiskCache.Builder()
                    .directory(AppDirs.cache.resolve("images").toOkioPath())
                    .maxSizeBytes(150L * 1024 * 1024)
                    .build()
            }
            .crossfade(220)
            .build()
    }
}

/** Decoded covers kept for quick redraws: a few screens' worth. */
private const val MEMORY_CACHE_BYTES = 40L * 1024 * 1024
