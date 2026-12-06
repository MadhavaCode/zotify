package com.madhava.zotify.widget

import android.content.Context
import android.content.res.ColorStateList
import android.graphics.Bitmap
import android.view.View
import android.widget.RemoteViews
import androidx.annotation.ColorInt
import com.madhava.zotify.R
import com.madhava.zotify.data.Song

/** What the widget shows. */
internal data class WidgetLook(
    /** Null: nothing is queued. */
    val song: Song?,
    val signedIn: Boolean,
    /** Music is meant to be playing: the button shows pause. */
    val playing: Boolean,
    /** Sound is coming out right now: the bars bounce. */
    val moving: Boolean,
    /** The song is taking a while to load: the button spins. */
    val loading: Boolean,
    val art: WidgetArt,
)

/** A song's cover for the widget (null: none, or not loaded yet) and the accent colour taken from it. */
internal class WidgetArt(val cover: Bitmap?, @ColorInt val accent: Int)

/** The widget's one-shot animations. */
internal enum class WidgetMotion {
    /** A new song: its cover develops out of the dark tile as a glint sweeps the card. */
    NewSong,
    /** Play/pause: the icon morphs. */
    PlayPause,
}

/**
 * Builds the widget's views.
 *
 * The animations are animated drawables in ProgressBars, which start themselves when shown: the
 * one kind of motion the home screen reliably plays in a widget. Each runs once and holds its
 * last frame, which matches the still widget sent a moment later.
 *
 * The launcher rebuilds the widget for every update, which starts any animation showing over
 * again, so [start] names the ones to play in this update and every other one is put away.
 */
internal object WidgetViews {
    fun build(context: Context, look: WidgetLook, start: Set<WidgetMotion> = emptySet()): RemoteViews {
        val views = RemoteViews(context.packageName, R.layout.widget_player)
        val song = look.song
        val accent = ColorStateList.valueOf(look.art.accent)

        // Cover and glow.
        val cover = look.art.cover
        if (cover != null) {
            views.setImageViewBitmap(R.id.cover, cover)
        } else {
            views.setImageViewResource(R.id.cover, R.drawable.widget_cover_placeholder)
        }
        views.setColorStateList(R.id.glow, "setImageTintList", accent)

        // Title, artist and the playing bars.
        views.setTextViewText(R.id.title, song?.title ?: context.getString(R.string.widget_empty_title))
        views.setTextViewText(
            R.id.artist,
            song?.artist ?: context.getString(
                if (look.signedIn) R.string.widget_empty_subtitle else R.string.widget_signed_out_subtitle,
            ),
        )
        views.setViewVisibility(R.id.bars_box, if (song == null) View.GONE else View.VISIBLE)
        views.setViewVisibility(R.id.bars, if (look.moving) View.VISIBLE else View.GONE)
        views.setViewVisibility(R.id.bars_resting, if (look.moving) View.GONE else View.VISIBLE)
        views.setColorStateList(R.id.bars, "setIndeterminateTintList", accent)
        views.setColorStateList(R.id.bars_resting, "setImageTintList", accent)

        // The play button: its icon (still or morphing), or a spinner while the song loads.
        views.setImageViewResource(R.id.play_icon_still, if (look.playing) R.drawable.widget_pause else R.drawable.widget_play)
        views.setViewVisibility(R.id.play_icon, if (look.loading) View.INVISIBLE else View.VISIBLE)
        views.setViewVisibility(R.id.play_spinner, if (look.loading) View.VISIBLE else View.GONE)
        views.setContentDescription(
            R.id.play,
            context.getString(if (look.playing) R.string.widget_pause else R.string.widget_play),
        )

        // The one-shot animations: started, or put away (everything still).
        val morph = if (look.playing) R.id.play_to_pause else R.id.pause_to_play
        val otherMorph = if (look.playing) R.id.pause_to_play else R.id.play_to_pause
        val morphing = WidgetMotion.PlayPause in start
        views.showMotion(morph, morphing)
        views.setViewVisibility(otherMorph, View.GONE)
        views.setViewVisibility(R.id.play_icon_still, if (morphing) View.GONE else View.VISIBLE)
        val newSong = WidgetMotion.NewSong in start && song != null
        views.showMotion(R.id.cover_reveal, newSong)
        views.showMotion(R.id.glint, newSong)

        // Nothing queued: just the play button (shuffle everything).
        val skips = if (song == null) View.GONE else View.VISIBLE
        views.setViewVisibility(R.id.previous, skips)
        views.setViewVisibility(R.id.next, skips)

        views.setOnClickPendingIntent(android.R.id.background, WidgetCommands.openApp(context))
        views.setOnClickPendingIntent(R.id.previous, WidgetCommands.intent(context, WidgetCommands.PREVIOUS))
        views.setOnClickPendingIntent(R.id.next, WidgetCommands.intent(context, WidgetCommands.NEXT))
        views.setOnClickPendingIntent(
            R.id.play,
            when {
                song != null && look.playing -> WidgetCommands.intent(context, WidgetCommands.PAUSE)
                song != null -> WidgetCommands.intent(context, WidgetCommands.PLAY)
                look.signedIn -> WidgetCommands.intent(context, WidgetCommands.SHUFFLE)
                else -> WidgetCommands.openApp(context)
            },
        )
        return views
    }

    /**
     * Starts the animation in ProgressBar [id] from the beginning (hidden and shown again: it
     * starts when shown), or hides it.
     */
    private fun RemoteViews.showMotion(id: Int, play: Boolean) {
        setViewVisibility(id, View.GONE)
        if (play) setViewVisibility(id, View.VISIBLE)
    }
}
