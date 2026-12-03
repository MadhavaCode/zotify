package com.madhava.zotify.playback

import android.app.PendingIntent
import android.content.Intent
import androidx.annotation.OptIn
import androidx.media3.common.AudioAttributes
import androidx.media3.common.C
import androidx.media3.common.ForwardingPlayer
import androidx.media3.common.MediaItem
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.DataSourceBitmapLoader
import androidx.media3.datasource.cache.CacheDataSource
import androidx.media3.datasource.okhttp.OkHttpDataSource
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.source.DefaultMediaSourceFactory
import androidx.media3.exoplayer.upstream.DefaultLoadErrorHandlingPolicy
import androidx.media3.exoplayer.upstream.LoadErrorHandlingPolicy
import com.madhava.zotify.data.AppError
import com.madhava.zotify.data.toAppError
import androidx.media3.session.CacheBitmapLoader
import androidx.media3.session.DefaultMediaNotificationProvider
import androidx.media3.session.MediaSession
import androidx.media3.session.MediaSessionService
import com.google.common.util.concurrent.Futures
import com.google.common.util.concurrent.ListenableFuture
import com.madhava.zotify.MainActivity
import com.madhava.zotify.R
import com.madhava.zotify.ZotifyApp

/**
 * Owns the player. Runs as a foreground service while music plays, so audio keeps going
 * with the screen off or the app in the background.
 */
@OptIn(UnstableApi::class)
class PlaybackService : MediaSessionService() {
    private var mediaSession: MediaSession? = null
    private var scrobbler: Scrobbler? = null
    private val queue get() = (application as ZotifyApp).container.queue

    override fun onCreate() {
        super.onCreate()
        val container = (application as ZotifyApp).container
        val network = OkHttpDataSource.Factory(container.httpClient)

        // Audio streams through a capped disk cache, so replays don't hit the server again.
        val streamSource = CacheDataSource.Factory()
            .setCache(container.mediaCache)
            .setUpstreamDataSourceFactory(network)
            .setFlags(CacheDataSource.FLAG_IGNORE_CACHE_ON_ERROR)

        // Downloaded songs play from the phone; anything else (or any part not downloaded yet)
        // streams. Playing never writes to Downloads: only the downloader does.
        val audioSource = CacheDataSource.Factory()
            .setCache(container.downloadCache)
            .setUpstreamDataSourceFactory(streamSource)
            .setCacheWriteDataSinkFactory(null)
            .setFlags(CacheDataSource.FLAG_IGNORE_CACHE_ON_ERROR)

        val player = ExoPlayer.Builder(this)
            .setMediaSourceFactory(
                DefaultMediaSourceFactory(audioSource).setLoadErrorHandlingPolicy(GiveUpWhenOffline()),
            )
            .setAudioAttributes(
                AudioAttributes.Builder()
                    .setUsage(C.USAGE_MEDIA)
                    .setContentType(C.AUDIO_CONTENT_TYPE_MUSIC)
                    .build(),
                /* handleAudioFocus = */ true,
            )
            .setHandleAudioBecomingNoisy(true)
            .setWakeMode(C.WAKE_MODE_NETWORK)
            .build()

        // The queue (shuffle, endless play, batches, resume) is handled by PlaybackQueue.
        queue.attach(player)
        // Play counts and "playing now" for Navidrome.
        scrobbler = Scrobbler(player, container.repository).also { it.start() }

        // Cover art for the notification and lock screen, fetched with auth like everything else.
        val artworkLoader = CacheBitmapLoader(
            DataSourceBitmapLoader.Builder(this).setDataSourceFactory(network).build(),
        )

        mediaSession = MediaSession.Builder(this, QueuePlayer(player, queue))
            .setSessionActivity(openAppIntent())
            .setBitmapLoader(artworkLoader)
            .setCallback(SessionCallback())
            .build()

        setMediaNotificationProvider(
            DefaultMediaNotificationProvider.Builder(this).build().apply {
                setSmallIcon(R.drawable.ic_zotify_mark)
            },
        )
    }

    override fun onGetSession(controllerInfo: MediaSession.ControllerInfo): MediaSession? = mediaSession

    /** Swiping the app away keeps music playing; if nothing is playing, the service stops. */
    override fun onTaskRemoved(rootIntent: Intent?) {
        queue.save()
        val player = mediaSession?.player
        if (player == null ||
            !player.playWhenReady ||
            player.mediaItemCount == 0 ||
            player.playbackState == Player.STATE_ENDED
        ) {
            pauseAllPlayersAndStopSelf()
        }
    }

    override fun onDestroy() {
        scrobbler?.release()
        scrobbler = null
        queue.detach()
        mediaSession?.run {
            player.release()
            release()
        }
        mediaSession = null
        super.onDestroy()
    }

    private fun openAppIntent(): PendingIntent = PendingIntent.getActivity(
        this,
        0,
        Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP),
        PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
    )

    /**
     * The player as the lock screen, notification and headphones see it. "Previous" goes back
     * through the songs you actually played (see [PlaybackQueue.skipToPrevious]) instead of
     * the player's own idea of the song before, which with shuffle would be random.
     */
    private class QueuePlayer(player: ExoPlayer, private val queue: PlaybackQueue) : ForwardingPlayer(player) {
        override fun seekToPrevious() = queue.skipToPrevious()
        override fun seekToPreviousMediaItem() = queue.skipToPrevious()
    }

    /**
     * Retrying is pointless with no connection or Tailscale off: the error comes at once, so a
     * song that isn't downloaded is skipped straight away (see [PlaybackQueue]). Anything else
     * (like the server's drive waking up) is retried as usual.
     */
    private class GiveUpWhenOffline : DefaultLoadErrorHandlingPolicy() {
        override fun getRetryDelayMsFor(loadErrorInfo: LoadErrorHandlingPolicy.LoadErrorInfo): Long {
            val error = loadErrorInfo.exception.toAppError()
            if (error == AppError.Offline || error == AppError.TailscaleOff) return C.TIME_UNSET
            return super.getRetryDelayMsFor(loadErrorInfo)
        }
    }

    private class SessionCallback : MediaSession.Callback {
        override fun onAddMediaItems(
            mediaSession: MediaSession,
            controller: MediaSession.ControllerInfo,
            mediaItems: MutableList<MediaItem>,
        ): ListenableFuture<MutableList<MediaItem>> =
            Futures.immediateFuture(mediaItems.map { it.withStreamUri() }.toMutableList())
    }
}
