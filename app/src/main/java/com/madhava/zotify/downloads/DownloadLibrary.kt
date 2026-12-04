package com.madhava.zotify.downloads

import android.util.AtomicFile
import android.util.Log
import com.madhava.zotify.data.Song
import java.io.File
import java.io.IOException
import kotlinx.serialization.Serializable
import kotlinx.serialization.Transient
import kotlinx.serialization.json.Json

/** What kind of list a downloaded album or playlist is. */
@Serializable
enum class GroupKind { Album, Playlist, Liked }

/**
 * An album or playlist (or Liked Songs) downloaded as a whole: one item in Downloads, with
 * its songs as they were when it was downloaded. [key] is the list's name in the app
 * ("album:<id>", "playlist:<id>", "liked").
 */
@Serializable
data class DownloadGroup(
    val key: String,
    val kind: GroupKind,
    val title: String,
    /** The album's artist. */
    val subtitle: String? = null,
    val coverArtId: String? = null,
    /** Changes when a playlist's cover does. */
    val coverVersion: String? = null,
    val addedAt: Long,
    val songs: List<Song>,
)

