package com.madhava.zotify.widget

import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.Context
import com.madhava.zotify.ZotifyApp

/**
 * The 4×1 home-screen widget: cover, title and artist, previous / play / next. All it does is
 * ask [PlayerWidgets] to draw it; that keeps it up to date while music plays.
 */
class PlayerWidgetSmall : AppWidgetProvider() {
    override fun onUpdate(context: Context, manager: AppWidgetManager, ids: IntArray) {
        val result = goAsync()
        (context.applicationContext as ZotifyApp).container.widgets.refresh { result.finish() }
    }
}
