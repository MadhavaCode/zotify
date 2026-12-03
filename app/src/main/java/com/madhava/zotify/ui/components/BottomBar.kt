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

