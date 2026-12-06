package com.madhava.zotify.widget

import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import com.madhava.zotify.MainActivity
import com.madhava.zotify.playback.PlaybackService

/** The widgets' buttons: commands for [PlaybackService], and opening the app. */
internal object WidgetCommands {
    const val PLAY = "com.madhava.zotify.widget.PLAY"
    const val PAUSE = "com.madhava.zotify.widget.PAUSE"
    const val NEXT = "com.madhava.zotify.widget.NEXT"
    const val PREVIOUS = "com.madhava.zotify.widget.PREVIOUS"
    /** Nothing queued: shuffle the whole library. */
    const val SHUFFLE = "com.madhava.zotify.widget.SHUFFLE"

    /**
     * Commands that start music. They start the service as a foreground service (as Media3's own
     * notification does for play), which lets it take the audio from the home screen: see
     * [PlaybackService.onStartCommand].
     */
    val STARTS_PLAYBACK = setOf(PLAY, NEXT, PREVIOUS, SHUFFLE)
    val ALL = STARTS_PLAYBACK + PAUSE

    fun intent(context: Context, action: String): PendingIntent {
        val intent = Intent(context, PlaybackService::class.java).setAction(action)
        val flags = PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
        return if (action in STARTS_PLAYBACK) {
            PendingIntent.getForegroundService(context, 0, intent, flags)
        } else {
            PendingIntent.getService(context, 0, intent, flags)
        }
    }

    fun openApp(context: Context): PendingIntent = PendingIntent.getActivity(
        context,
        0,
        Intent(context, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP),
        PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
    )
}
