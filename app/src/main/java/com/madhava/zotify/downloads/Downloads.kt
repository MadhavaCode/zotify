package com.madhava.zotify.downloads

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.Uri
import android.util.Log
import androidx.annotation.OptIn
import androidx.compose.runtime.State
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.media3.common.util.UnstableApi
import androidx.media3.database.DatabaseProvider
import androidx.media3.datasource.DataSource
import androidx.media3.datasource.cache.Cache
import androidx.media3.datasource.cache.ContentMetadata
import androidx.media3.exoplayer.offline.Download
import androidx.media3.exoplayer.offline.DownloadManager
import androidx.media3.exoplayer.offline.DownloadRequest
import androidx.media3.exoplayer.offline.DownloadService
import androidx.media3.exoplayer.scheduler.Requirements
import com.madhava.zotify.data.AppError
import com.madhava.zotify.data.SessionState
import com.madhava.zotify.data.SessionStore
import com.madhava.zotify.data.Song
import com.madhava.zotify.data.SubsonicInterceptor
import com.madhava.zotify.data.SubsonicUrls
import com.madhava.zotify.playback.songCacheKey
import java.io.IOException
import java.util.concurrent.Executors
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import okhttp3.OkHttpClient

/** Where one song's download stands. */
enum class DownloadStatus { None, Queued, Downloading, Done, Failed }

/**
 * One song's download, for the screens: [status] changes rarely (read it anywhere), [progress]
 * (0 to 1) changes often while it downloads (read it while drawing, so only the drawing redoes).
 */
@Stable
class DownloadMark {
    var status by mutableStateOf(DownloadStatus.None)
        internal set
    var progress by mutableFloatStateOf(0f)
        internal set
}

/** Why waiting downloads aren't moving. */
enum class DownloadWait { None, Connection, Tailscale, SignedOut }

/** Downloads at a glance. */
data class DownloadSummary(
    /** Songs on the phone, how long they play for, and how much room they take. */
    val songCount: Int = 0,
    val durationSeconds: Int = 0,
    val bytes: Long = 0,
    /** Songs still to come (waiting or downloading). */
    val active: Int = 0,
    /** Songs that couldn't be downloaded (tried again when the connection comes back). */
    val failed: Int = 0,
    val waiting: DownloadWait = DownloadWait.None,
    /** The phone is out of room: why downloads failed. */
    val storageFull: Boolean = false,
)

/** What came of asking for downloads. */
sealed interface DownloadResult {
    /** Added to Downloads; [count] songs are on their way (0: they were all on the phone already). */
    data class Started(val count: Int) : DownloadResult

    /** It's all in Downloads already. */
    data object AlreadyDownloaded : DownloadResult

    /** Not enough room on the phone for them. */
    data object NoSpace : DownloadResult

    /** Downloads are still being read from disk (the first moment after the app starts). */
    data object NotReady : DownloadResult
}

/**
 * What's kept with each download, inside Media3's record: the song itself, and when and in
 * what order it was asked for. (Which albums and playlists it belongs to is in the library.)
 */
@Serializable
private class DownloadInfo(val song: Song, val batch: Long, val order: Int)

