package com.madhava.zotify.ui.components

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.gestures.animateScrollBy
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.unit.dp
import com.madhava.zotify.R
import com.madhava.zotify.ui.theme.Motion
import com.madhava.zotify.ui.theme.ZColors
import kotlinx.coroutines.launch

/**
 * A titled row of tiles scrolling sideways (Home's album shelves, an artist's albums). The
 * mouse wheel scrolls the page, so the shelf has ‹ › beside its title to page through it,
 * each shown only while there's more that way.
 */
@Composable
fun Shelf(title: String, modifier: Modifier = Modifier, content: LazyListScope.() -> Unit) {
    val state = rememberLazyListState()
    val scope = rememberCoroutineScope()
    Column(modifier) {
        Row(
            Modifier
                .fillMaxWidth()
                .padding(start = ScreenGutter, end = ScreenGutter - 8.dp, top = 40.dp, bottom = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = title,
                style = MaterialTheme.typography.headlineSmall,
                color = ZColors.TextPrimary,
                modifier = Modifier.weight(1f),
            )
            val back by animateFloatAsState(if (state.canScrollBackward) 1f else 0f, Motion.fadeIn(180), label = "shelfBack")
            val forward by animateFloatAsState(if (state.canScrollForward) 1f else 0f, Motion.fadeIn(180), label = "shelfForward")
            Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                // A page is the shelf's width, less a tile, so where you were stays in view.
                fun page() = (state.layoutInfo.viewportSize.width * 0.8f)
                IconCircleButton(
                    icon = R.drawable.ic_arrow_back,
                    contentDescription = "Back",
                    onClick = { scope.launch { state.animateScrollBy(-page(), Motion.settle()) } },
                    enabled = state.canScrollBackward,
                    size = 36.dp,
                    iconSize = 20.dp,
                    tint = ZColors.TextSecondary,
                    haptic = null,
                    modifier = Modifier.graphicsLayer { alpha = 0.25f + 0.75f * back },
                )
                IconCircleButton(
                    icon = R.drawable.ic_arrow_forward,
                    contentDescription = "More",
                    onClick = { scope.launch { state.animateScrollBy(page(), Motion.settle()) } },
                    enabled = state.canScrollForward,
                    size = 36.dp,
                    iconSize = 20.dp,
                    tint = ZColors.TextSecondary,
                    haptic = null,
                    modifier = Modifier.graphicsLayer { alpha = 0.25f + 0.75f * forward },
                )
            }
        }
        LazyRow(
            state = state,
            contentPadding = PaddingValues(horizontal = ScreenGutter),
            horizontalArrangement = Arrangement.spacedBy(20.dp),
            content = content,
        )
    }
}
