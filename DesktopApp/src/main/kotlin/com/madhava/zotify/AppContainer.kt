package com.madhava.zotify

import com.madhava.zotify.data.AppError
import com.madhava.zotify.data.Favorites
import com.madhava.zotify.data.MusicRepository
import com.madhava.zotify.data.PlaylistEditor
import com.madhava.zotify.data.SessionStore
import com.madhava.zotify.data.SubsonicApi
import com.madhava.zotify.data.SubsonicInterceptor
import com.madhava.zotify.data.SubsonicUrls
import com.madhava.zotify.playback.AudioEngine
import com.madhava.zotify.playback.PlaybackQueue
import com.madhava.zotify.playback.PlayerConnection
import com.madhava.zotify.playback.QueueStore
import com.madhava.zotify.playback.QueueSync
import com.madhava.zotify.system.CoverFiles
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import kotlinx.serialization.json.Json
import javax.swing.SwingUtilities
import okhttp3.HttpUrl.Companion.toHttpUrl
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import retrofit2.Retrofit
import retrofit2.converter.kotlinx.serialization.asConverterFactory

/** The app's long-lived objects, created once. */
class AppContainer {
    val appScope = CoroutineScope(SupervisorJob() + Dispatchers.Default)

    val session = SessionStore(appScope)

    val subsonic = SubsonicInterceptor(session)

    /** One client for API calls and cover art. Long timeouts: the server's drive spins down. */
    val httpClient: OkHttpClient = OkHttpClient.Builder()
        .addInterceptor(subsonic)
        .connectTimeout(15, TimeUnit.SECONDS)
        .readTimeout(45, TimeUnit.SECONDS)
        .writeTimeout(15, TimeUnit.SECONDS)
        .build()

    val json = Json {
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

    /** Creates and edits playlists on the server. */
    val playlists = PlaylistEditor(repository)

    /** The main (UI) thread: the queue and player live on it, as on the phone. */
    val mainScope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)

    /** Your liked songs, shared by every screen. */
    val favorites = Favorites(repository, mainScope)

    /** Plays audio (libmpv). ZOTIFY_TEST_VOLUME (0–100) fixes its volume, for silent testing. */
    val engine = AudioEngine(
        post = { block -> SwingUtilities.invokeLater(block) },
        testVolume = System.getenv("ZOTIFY_TEST_VOLUME")?.toIntOrNull()?.coerceIn(0, 100),
    )

    /** Shares the queue with your other devices through the server (the laptop is client "zotify-linux"). */
    val sync = QueueSync(
        repository,
        SubsonicInterceptor.CLIENT_NAME,
        AppDirs.state,
        mainScope,
        credentials = { session.currentCredentials() },
        listens = true,
    ) { println("Shared playback: $it") }

    val queue = PlaybackQueue(
        repository = repository,
        store = QueueStore(AppDirs.state),
        scope = mainScope,
        engine = engine,
        streamUrl = { songId ->
            session.currentCredentials()?.let { subsonic.sign(SubsonicUrls.stream(songId).toHttpUrl(), it).toString() }
        },
        playbackError = {
            session.currentCredentials()?.server?.host?.let(SubsonicInterceptor::networkProblem)
                ?: AppError.Server("This song couldn't be loaded.")
        },
        sync = sync,
    )

    val player = PlayerConnection(queue)

    init {
        shareLibrary(mainScope)
    }

    /** Likes and playlists changed here reach your other devices at once, and theirs reach this one. */
    private fun shareLibrary(scope: CoroutineScope) {
        scope.launch { favorites.saved.collect { (songId, liked) -> sync.libraryChanged(likes = true, song = songId, liked = liked) } }
        scope.launch { playlists.saved.collect { sync.libraryChanged(playlists = true) } }
        sync.onLibraryChanged = { change ->
            if (change.likes) favorites.changedElsewhere(change.song, change.liked)
            if (change.playlists) playlists.changedElsewhere()
        }
    }

    /** Covers as files, for the desktop's media controls. */
    val coverFiles = CoverFiles(httpClient)
}
