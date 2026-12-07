package com.madhava.zotify.playback

import com.madhava.zotify.widget.WidgetCommands
import android.util.Log
import android.os.Looper
import android.os.Handler
import android.content.pm.ServiceInfo
import android.app.NotificationManager
import android.app.NotificationChannel
import android.app.Notification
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
    private val widgets get() = (application as ZotifyApp).container.widgets
    private val handler = Handler(Looper.getMainLooper())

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
        // The home-screen widgets follow the player.
        container.widgets.attach(player)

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

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        intent?.action?.let(::onWidgetCommand)
        return super.onStartCommand(intent, flags, startId)
    }

    /** A widget button. Commands that start music wait for the saved queue if the service just started. */
    private fun onWidgetCommand(action: String) {
        if (action !in WidgetCommands.ALL) return
        val player = mediaSession?.player ?: return
        if (action == WidgetCommands.PAUSE) {
            player.pause()
            return
        }
        goForegroundFirst(player)
        queue.whenRestored {
            when {
                action == WidgetCommands.SHUFFLE || player.mediaItemCount == 0 -> queue.shuffleLibrary(genre = null)
                action == WidgetCommands.PREVIOUS -> queue.skipToPrevious(play = true)
                action == WidgetCommands.NEXT -> {
                    if (player.hasNextMediaItem()) {
                        player.seekToNextMediaItem()
                        resume(player)
                    }
                }
                else -> queue.playAfterSync { resume(player) }
            }
        }
    }

    /** Plays, as the app's play button does: after an error it retries, at the end it starts over. */
    private fun resume(player: Player) {
        when {
            player.playerError != null || player.playbackState == Player.STATE_IDLE -> player.prepare()
            player.playbackState == Player.STATE_ENDED -> player.seekTo(0, 0L)
        }
        player.play()
    }

    /**
     * Music started from a widget comes from the home screen, where Android lets an app take
     * the audio only while it runs in the foreground; it also expects the notification that
     * the button's start promised. So the service goes foreground straight away, under the
     * media notification's own id: Media3's notification replaces this one as the song loads.
     * A moment later Media3 is asked to settle it, which also takes it away if nothing plays
     * (no connection, nothing to play).
     */
    private fun goForegroundFirst(player: Player) {
        handler.removeCallbacks(settleNotification)
        handler.postDelayed(settleNotification, SETTLE_NOTIFICATION_MS)
        if (foregroundServiceType != ServiceInfo.FOREGROUND_SERVICE_TYPE_NONE) return
        val notifications = getSystemService(NotificationManager::class.java)
        val channel = DefaultMediaNotificationProvider.DEFAULT_CHANNEL_ID
        if (notifications.getNotificationChannel(channel) == null) {
            notifications.createNotificationChannel(
                NotificationChannel(
                    channel,
                    getString(androidx.media3.session.R.string.default_notification_channel_name),
                    NotificationManager.IMPORTANCE_LOW,
                ),
            )
        }
        val metadata = player.mediaMetadata
        val notification = Notification.Builder(this, channel)
            .setSmallIcon(R.drawable.ic_zotify_mark)
            .setContentTitle(metadata.title ?: getString(R.string.app_name))
            .setContentText(metadata.artist)
            .setContentIntent(openAppIntent())
            .setOnlyAlertOnce(true)
            .build()
        try {
            startForeground(
                DefaultMediaNotificationProvider.DEFAULT_NOTIFICATION_ID,
                notification,
                ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK,
            )
        } catch (e: IllegalStateException) {
            Log.w(TAG, "Couldn't start in the foreground", e)
        }
    }

    private val settleNotification = Runnable { triggerNotificationUpdate() }

    override fun onDestroy() {
        handler.removeCallbacks(settleNotification)
        scrobbler?.release()
        scrobbler = null
        queue.detach()
        widgets.detach()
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
     * The player as the app, lock screen, notification and headphones see it. "Previous" goes
     * back through the songs you actually played (see [PlaybackQueue.skipToPrevious]) instead of
     * the player's own idea of the song before, which with shuffle would be random. Play first
     * catches up with your other devices (see [PlaybackQueue.playAfterSync]).
     */
    private class QueuePlayer(player: ExoPlayer, private val queue: PlaybackQueue) : ForwardingPlayer(player) {
        override fun seekToPrevious() = queue.skipToPrevious()
        override fun seekToPreviousMediaItem() = queue.skipToPrevious()

        override fun play() = queue.playAfterSync { super.play() }

        override fun pause() {
            queue.cancelPendingPlay()
            super.pause()
        }

        override fun setPlayWhenReady(playWhenReady: Boolean) {
            if (playWhenReady) {
                queue.playAfterSync { super.setPlayWhenReady(true) }
            } else {
                queue.cancelPendingPlay()
                super.setPlayWhenReady(false)
            }
        }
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

    private companion object {
        const val TAG = "PlaybackService"
        const val SETTLE_NOTIFICATION_MS = 5_000L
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
