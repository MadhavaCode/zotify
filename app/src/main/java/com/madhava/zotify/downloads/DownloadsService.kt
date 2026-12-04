package com.madhava.zotify.downloads

import android.app.ForegroundServiceStartNotAllowedException
import android.app.Notification
import android.app.PendingIntent
import android.content.Intent
import android.util.Log
import androidx.annotation.OptIn
import androidx.media3.common.util.UnstableApi
import androidx.media3.exoplayer.offline.Download
import androidx.media3.exoplayer.offline.DownloadManager
import androidx.media3.exoplayer.offline.DownloadNotificationHelper
import androidx.media3.exoplayer.offline.DownloadService
import androidx.media3.exoplayer.scheduler.Scheduler
import com.madhava.zotify.MainActivity
import com.madhava.zotify.R
import com.madhava.zotify.ZotifyApp

/**
 * Keeps downloads going after you leave the app, with a progress notification while they run.
 * It only runs while there's something to download; [Downloads] does the rest.
 */
@OptIn(UnstableApi::class)
class DownloadsService : DownloadService(
    NOTIFICATION_ID,
    DEFAULT_FOREGROUND_NOTIFICATION_UPDATE_INTERVAL,
    CHANNEL_ID,
    R.string.downloads_channel,
    R.string.downloads_channel_description,
) {
    private val notifications by lazy { DownloadNotificationHelper(this, CHANNEL_ID) }

    override fun getDownloadManager(): DownloadManager = (application as ZotifyApp).container.downloads.manager

    /** No scheduler: downloads continue whenever the app (or this service) runs. */
    override fun getScheduler(): Scheduler? = null

    override fun getForegroundNotification(downloads: List<Download>, notMetRequirements: Int): Notification =
        notifications.buildProgressNotification(
            this,
            R.drawable.ic_zotify_mark,
            openAppIntent(),
            null,
            downloads,
            notMetRequirements,
        )

    override fun onCreate() {
        super.onCreate()
        (application as ZotifyApp).container.downloads.onServiceCreated()
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int = try {
        super.onStartCommand(intent, flags, startId)
    } catch (e: ForegroundServiceStartNotAllowedException) {
        // Android didn't let it show its notification (the app had just gone to the background).
        // Downloads still carry on while the app runs; the service starts again next time.
        Log.w("DownloadsService", "Couldn't run in the foreground: ${e.message}")
        stopSelf()
        START_NOT_STICKY
    }

    private fun openAppIntent(): PendingIntent = PendingIntent.getActivity(
        this,
        0,
        Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP),
        PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
    )

    private companion object {
        const val NOTIFICATION_ID = 2
        const val CHANNEL_ID = "downloads"
    }
}
