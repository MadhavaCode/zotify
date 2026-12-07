package com.madhava.zotify.ui.components

import androidx.compose.animation.togetherWith
import androidx.compose.animation.SizeTransform
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.slideOutVertically
import androidx.compose.animation.slideInVertically
import androidx.compose.ui.unit.IntOffset
import androidx.compose.animation.core.VisibilityThreshold
import com.madhava.zotify.ui.theme.Motion
import androidx.annotation.DrawableRes
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.madhava.zotify.R
import com.madhava.zotify.ui.theme.ZColors

/** A soft wash of [color] across the top of a screen, fading into black. */
@Composable
fun AmbientGlow(color: Color, strength: Float, modifier: Modifier = Modifier) {
    Box(
        modifier.drawBehind {
            drawRect(
                Brush.radialGradient(
                    colors = listOf(color.copy(alpha = strength), color.copy(alpha = strength * 0.3f), Color.Transparent),
                    center = Offset(size.width * 0.12f, size.height * 0.02f),
                    radius = size.width * 1.15f,
                ),
            )
            drawRect(
                Brush.radialGradient(
                    colors = listOf(color.copy(alpha = strength * 0.5f), Color.Transparent),
                    center = Offset(size.width * 0.95f, size.height * 0.1f),
                    radius = size.width * 0.7f,
                ),
            )
            drawRect(Brush.verticalGradient(listOf(Color.Transparent, ZColors.Black), startY = size.height * 0.55f))
        },
    )
}

/** Keeps scrolled content from showing behind the status bar icons. */
@Composable
fun StatusBarScrim() {
    Box(
        Modifier
            .fillMaxWidth()
            .height(WindowInsets.statusBars.asPaddingValues().calculateTopPadding() + 12.dp)
            .background(Brush.verticalGradient(listOf(ZColors.Black.copy(alpha = 0.85f), Color.Transparent))),
    )
}

/**
 * A small title bar that fades in once the big title has scrolled away, its title rising
 * into place as the big one leaves.
 */
@Composable
fun CompactTopBar(title: String, visible: Boolean) {
    AnimatedVisibility(visible = visible, enter = fadeIn(Motion.fadeIn(220)), exit = fadeOut(Motion.fadeOut(180))) {
        Column(Modifier.fillMaxWidth().background(ZColors.Black.copy(alpha = 0.94f))) {
            Box(
                Modifier
                    .fillMaxWidth()
                    .statusBarsPadding()
                    .height(52.dp),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    title,
                    style = MaterialTheme.typography.titleSmall,
                    color = ZColors.TextPrimary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier
                        .padding(horizontal = 64.dp)
                        .animateEnterExit(
                            enter = slideInVertically(Motion.settle(IntOffset.VisibilityThreshold)) { it / 2 } + fadeIn(Motion.fadeIn(260, delayMillis = 40)),
                            exit = slideOutVertically(Motion.settle(IntOffset.VisibilityThreshold)) { it / 3 } + fadeOut(Motion.fadeOut(120)),
                        ),
                )
            }
            Box(Modifier.fillMaxWidth().height(1.dp).background(ZColors.Hairline))
        }
    }
}

/** The round back button that floats at the top left of a page. */
@Composable
fun BackButton(onBack: () -> Unit, modifier: Modifier = Modifier) {
    TopCornerButton(
        icon = R.drawable.ic_arrow_back,
        contentDescription = "Back",
        onClick = onBack,
        modifier = modifier.padding(start = 8.dp),
    )
}

/** A round button floating in a top corner of a page, like [BackButton] (e.g. a page's ⋯ menu). */
@Composable
fun TopCornerButton(
    @DrawableRes icon: Int,
    contentDescription: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    Box(
        modifier
            .statusBarsPadding()
            .padding(top = 4.dp)
            .clip(CircleShape)
            .background(ZColors.Black.copy(alpha = 0.45f)),
    ) {
        IconCircleButton(
            icon = icon,
            contentDescription = contentDescription,
            onClick = onClick,
            size = 44.dp,
            iconSize = 24.dp,
        )
    }
}

/** The room between the screen's edges and what's on it, the same on every page. */
val ScreenGutter = 24.dp

/**
 * A page's large title, with an optional line below (like a song count) and an optional
 * [trailing] item (like the account button) level with the title, at the right edge.
 */
@Composable
fun LargeTitle(
    title: String,
    subtitle: String?,
    modifier: Modifier = Modifier,
    trailing: (@Composable () -> Unit)? = null,
) {
    Column(modifier.padding(start = ScreenGutter, end = ScreenGutter, top = 28.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(
                text = title,
                style = MaterialTheme.typography.displayMedium,
                color = ZColors.TextPrimary,
                modifier = Modifier.weight(1f),
            )
            trailing?.invoke()
        }
        if (subtitle != null) {
            // "100+ songs" → "12 results": the new line fades up in place of the old.
            AnimatedContent(
                targetState = subtitle,
                transitionSpec = {
                    (fadeIn(Motion.fadeIn(220)) + slideInVertically(Motion.settle(IntOffset.VisibilityThreshold)) { it / 3 }) togetherWith
                        fadeOut(Motion.fadeOut(100)) using SizeTransform(clip = false)
                },
                contentAlignment = Alignment.CenterStart,
                label = "titleSubtitle",
            ) { text ->
                Text(
                    text = text,
                    style = MaterialTheme.typography.bodyMedium,
                    color = ZColors.TextSecondary,
                    modifier = Modifier.padding(top = 4.dp),
                )
            }
        }
    }
}
