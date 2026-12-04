package com.madhava.zotify.ui.components

import androidx.compose.ui.unit.IntSize
import androidx.compose.animation.core.VisibilityThreshold
import com.madhava.zotify.ui.theme.Motion
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.animation.expandHorizontally
import androidx.compose.animation.expandVertically
import androidx.compose.animation.shrinkVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
import androidx.compose.animation.shrinkHorizontally
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Icon
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.State
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.snapshots.Snapshot
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.madhava.zotify.R
import com.madhava.zotify.data.Song
import com.madhava.zotify.downloads.DownloadMark
import com.madhava.zotify.downloads.DownloadStatus
import com.madhava.zotify.downloads.DownloadWait
import com.madhava.zotify.downloads.Downloads
import com.madhava.zotify.downloads.LocalDownloads
import com.madhava.zotify.ui.theme.LocalAccent
import com.madhava.zotify.ui.theme.ZColors

/**
 * The small mark before a song's artist: a ring while it waits, the ring filling as it
 * downloads, then a solid dot with an arrow once it's on the phone. Red if it failed.
 * Takes no room at all for songs that aren't downloaded.
 */
@Composable
fun DownloadBadge(songId: String) {
    val downloads = LocalDownloads.current ?: return
    val mark = remember(songId, downloads) { downloads.mark(songId) }
    val status = mark.status
    AnimatedVisibility(
        visible = status != DownloadStatus.None,
        enter = expandHorizontally(Motion.settle(IntSize.VisibilityThreshold), expandFrom = Alignment.Start) +
            fadeIn(Motion.fadeIn(200)) + scaleIn(Motion.pop(), initialScale = 0.4f),
        exit = shrinkHorizontally(Motion.settle(IntSize.VisibilityThreshold), shrinkTowards = Alignment.Start) +
            fadeOut(Motion.fadeOut(140)) + scaleOut(Motion.fadeOut(180), targetScale = 0.4f),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            DownloadDot(status, mark::progress, Modifier.size(13.dp))
            Spacer(Modifier.width(6.dp))
        }
    }
}

