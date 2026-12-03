package com.madhava.zotify.playback

import android.content.ComponentName
import android.content.Context
import androidx.core.content.ContextCompat
import androidx.media3.common.C
import androidx.media3.common.Player
import androidx.media3.session.MediaController
import androidx.media3.session.SessionToken
import com.google.common.util.concurrent.ListenableFuture
import com.madhava.zotify.data.AppError
import com.madhava.zotify.data.Song
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

data class NowPlaying(
    val songId: String,
    val title: String,
    val artist: String,
    val coverArtId: String?,
)

data class PlayerState(
    val nowPlaying: NowPlaying? = null,
    /** The user wants music playing (it may still be buffering). Drives the play/pause icon. */
    val playWhenReady: Boolean = false,
    /** Audio is actually coming out. Drives the "now playing" animation. */
    val isPlaying: Boolean = false,
    val isBuffering: Boolean = false,
    val hasNext: Boolean = false,
    /** Next picks a random song from the queue (see SecureShuffleOrder). */
    val shuffle: Boolean = false,
    val error: AppError? = null,
    /** Covers of the songs next and previous would play, so their colors can be ready in advance. */
    val nextCoverArtId: String? = null,
    val previousCoverArtId: String? = null,
)

