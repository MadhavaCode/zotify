package com.madhava.zotify.ui.components

import androidx.annotation.DrawableRes
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.graphics.graphicsLayer
import com.madhava.zotify.ui.theme.Motion
import kotlinx.coroutines.launch
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.size
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import com.madhava.zotify.R
import com.madhava.zotify.ui.navigation.Tab
import com.madhava.zotify.ui.theme.ZColors

/** Height of the tab bar, not counting the system navigation bar below it. */
val BottomBarHeight = 62.dp

/** Home and Library tabs, Spotify style: icon over a small label, the current one in white. */
@Composable
fun BottomBar(current: Tab, onSelect: (Tab) -> Unit, modifier: Modifier = Modifier) {
    Row(
        modifier = modifier
            .fillMaxWidth()
            .height(BottomBarHeight),
        horizontalArrangement = Arrangement.SpaceEvenly,
    ) {
        TabItem(
            label = "Home",
            icon = R.drawable.ic_home,
            selectedIcon = R.drawable.ic_home_filled,
            selected = current == Tab.Home,
            onClick = { onSelect(Tab.Home) },
            modifier = Modifier.weight(1f),
        )
        TabItem(
            label = "Library",
            icon = R.drawable.ic_library_music,
            selectedIcon = R.drawable.ic_library_music_filled,
            selected = current == Tab.Library,
            onClick = { onSelect(Tab.Library) },
            modifier = Modifier.weight(1f),
        )
    }
}

@Composable
private fun TabItem(
    label: String,
    @DrawableRes icon: Int,
    @DrawableRes selectedIcon: Int,
    selected: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val color by animateColorAsState(
        if (selected) ZColors.TextPrimary else ZColors.TextSecondary,
        Motion.fadeIn(220),
        label = "tabColor",
    )
    // The outlined icon melts into the filled one, and the icon gives a little squash-and-spring
    // as its tab is picked (not when the screen first appears).
    val fill = remember { Animatable(if (selected) 1f else 0f) }
    val pop = remember { Animatable(1f) }
    var first by remember { mutableStateOf(true) }
    LaunchedEffect(selected) {
        if (first) {
            first = false
            return@LaunchedEffect
        }
        launch { fill.animateTo(if (selected) 1f else 0f, Motion.fadeIn(220)) }
        if (selected) {
            pop.animateTo(0.84f, tween(70, easing = Motion.Emphasized))
            pop.animateTo(1f, spring(dampingRatio = 0.42f, stiffness = 520f))
        }
    }
    Column(
        modifier = modifier
            .fillMaxHeight()
            .semantics { this.selected = selected }
            .pressable(onClick = onClick, pressedScale = 0.9f, haptic = HapticFeedbackType.ContextClick, role = Role.Tab),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.Center,
    ) {
        Box(
            Modifier
                .size(27.dp)
                .graphicsLayer {
                    scaleX = pop.value
                    scaleY = pop.value
                },
        ) {
            Icon(
                painter = painterResource(icon),
                contentDescription = null,
                tint = color,
                modifier = Modifier.fillMaxSize().graphicsLayer { alpha = 1f - fill.value },
            )
            Icon(
                painter = painterResource(selectedIcon),
                contentDescription = null,
                tint = color,
                modifier = Modifier.fillMaxSize().graphicsLayer { alpha = fill.value },
            )
        }
        Spacer(Modifier.height(4.dp))
        Text(label, style = MaterialTheme.typography.labelSmall, color = color)
    }
}
