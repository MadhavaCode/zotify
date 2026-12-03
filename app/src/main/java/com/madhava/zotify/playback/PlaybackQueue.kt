package com.madhava.zotify.playback

import android.util.Log
import androidx.annotation.OptIn
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.Timeline
import androidx.media3.common.util.UnstableApi
import androidx.media3.exoplayer.ExoPlayer
import com.madhava.zotify.data.AppError
import com.madhava.zotify.data.AppErrorException
import com.madhava.zotify.data.MusicRepository
import com.madhava.zotify.data.Song
import com.madhava.zotify.data.isNoConnection
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

/** Where the queue's songs come from, so more can be added as you listen. */
@Serializable
sealed interface QueueSource {
    /**
     * A list that's in the queue in full: an album, playlist, artist or search results.
     * [key] says which one (e.g. "playlist:<id>"), so its page can show when it's playing.
     */
    @Serializable
    @SerialName("list")
    data class WholeList(val key: String? = null) : QueueSource

    /**
     * The whole library ([genre] null) or one genre. Too big to queue at once (it can be tens
     * of thousands of songs), so songs are added in batches as you listen: random songs
     * while shuffle is on, otherwise the next page in order from [nextOffset].
     * [endReached]: the last fetch found nothing new.
     * [random]: random songs even with shuffle off. That's how music carries on after a list
     * (an album, playlist, …) has run out, like autoplay.
     */
    @Serializable
    @SerialName("library")
    data class Library(
        val genre: String? = null,
        val nextOffset: Int = 0,
        val endReached: Boolean = false,
        val random: Boolean = false,
    ) : QueueSource
}

