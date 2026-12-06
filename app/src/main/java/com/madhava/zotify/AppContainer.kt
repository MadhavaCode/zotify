package com.madhava.zotify

import com.madhava.zotify.widget.PlayerWidgets
import android.content.Context
import androidx.annotation.OptIn
import androidx.media3.common.util.UnstableApi
import androidx.media3.database.StandaloneDatabaseProvider
import androidx.media3.datasource.cache.CacheDataSource
import androidx.media3.datasource.cache.LeastRecentlyUsedCacheEvictor
import androidx.media3.datasource.cache.NoOpCacheEvictor
import androidx.media3.datasource.cache.SimpleCache
import androidx.media3.datasource.okhttp.OkHttpDataSource
import com.madhava.zotify.data.Favorites
import com.madhava.zotify.data.MusicRepository
import com.madhava.zotify.data.PlaylistEditor
import com.madhava.zotify.data.SessionStore
import com.madhava.zotify.data.SubsonicApi
import com.madhava.zotify.data.SubsonicInterceptor
import com.madhava.zotify.data.SubsonicUrls
import com.madhava.zotify.downloads.CoverStore
import com.madhava.zotify.downloads.DownloadLibraryStore
import com.madhava.zotify.downloads.Downloads
import com.madhava.zotify.downloads.LocalCoverInterceptor
import com.madhava.zotify.playback.PlaybackQueue
import com.madhava.zotify.playback.PlayerConnection
import com.madhava.zotify.playback.QueueStore
import java.io.File
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.serialization.json.Json
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import retrofit2.Retrofit
import retrofit2.converter.kotlinx.serialization.asConverterFactory

/** The app's long-lived objects, created once. */
@OptIn(UnstableApi::class)
class AppContainer(context: Context) {
    val appScope = CoroutineScope(SupervisorJob() + Dispatchers.Default)

    val session = SessionStore(context, appScope)

    /** Covers of downloaded songs, on the phone. */
    private val downloadedCovers = CoverStore(File(context.filesDir, "downloads/covers"))

    /**
     * One client for API calls, cover art and audio. Long timeouts: the server's drive spins down.
     * Covers of downloaded songs are answered from the phone first, so they show with no connection.
     */
    val httpClient: OkHttpClient = OkHttpClient.Builder()
        .addInterceptor(LocalCoverInterceptor(downloadedCovers))
        .addInterceptor(SubsonicInterceptor(context, session))
        .connectTimeout(15, TimeUnit.SECONDS)
        .readTimeout(45, TimeUnit.SECONDS)
        .writeTimeout(15, TimeUnit.SECONDS)
        .build()

    private val json = Json {
        ignoreUnknownKeys = true
        explicitNulls = false
        coerceInputValues = true
    }

    val repository = MusicRepository(
        Retrofit.Builder()
            .baseUrl(SubsonicUrls.BASE)
            .client(httpClient)
            .addConverterFactory(json.asConverterFactory("application/json".toMediaType()))
            .build()
            .create(SubsonicApi::class.java),
    )

    /** Media3's database: the index of both audio stores, and the list of downloads. */
    private val mediaDatabase = StandaloneDatabaseProvider(context)

    /** Streaming cache for audio, capped at 500 MB. */
    val mediaCache: SimpleCache by lazy {
        SimpleCache(
            File(context.cacheDir, "media"),
            LeastRecentlyUsedCacheEvictor(MEDIA_CACHE_BYTES),
            mediaDatabase,
        )
    }

    /**
     * Downloaded songs' audio. In the app's files (Android never clears those, unlike the
     * cache folder), and never evicted: a song leaves only when its download is removed.
     */
    val downloadCache: SimpleCache by lazy {
        SimpleCache(File(context.filesDir, "downloads/audio"), NoOpCacheEvictor(), mediaDatabase)
    }

    /** Where downloads come from: the streaming cache if the song was played lately, otherwise the server. */
    private val downloadSource = CacheDataSource.Factory()
        .setCache(mediaCache)
        .setUpstreamDataSourceFactory(OkHttpDataSource.Factory(httpClient))
        // Only reads the streaming cache, never adds to it.
        .setCacheWriteDataSinkFactory(null)
        .setFlags(CacheDataSource.FLAG_IGNORE_CACHE_ON_ERROR)

    /** Songs kept on the phone. Runs on the main thread. */
    val downloads: Downloads by lazy {
        Downloads(
            context,
            mediaDatabase,
            downloadCache,
            downloadSource,
            downloadedCovers,
            httpClient,
            session,
            // Which albums, playlists and songs are in Downloads (see DownloadLibrary).
            DownloadLibraryStore(File(context.filesDir, "downloads/library.json")),
        )
    }

    /** Creates and edits playlists on the server. */
    val playlists = PlaylistEditor(repository)

    /** Your liked songs, shared by every screen. */
    val favorites = Favorites(repository, CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate))

    /** The play queue; the playback service attaches its player to it. Runs on the main thread. */
    private val queueStore = QueueStore(context.filesDir)

    val queue = PlaybackQueue(
        repository,
        queueStore,
        CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate),
        isDownloaded = { songId -> downloads.isDownloaded(songId) },
    )

    val player = PlayerConnection(context, queue)

    /** The home-screen widgets, kept up to date by the playback service. */
    val widgets = PlayerWidgets(context, queueStore, session, queue)

    private companion object {
        const val MEDIA_CACHE_BYTES = 500L * 1024 * 1024
    }
}
