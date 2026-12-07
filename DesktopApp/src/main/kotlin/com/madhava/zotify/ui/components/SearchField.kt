package com.madhava.zotify.ui.components

import androidx.compose.ui.graphics.lerp
import androidx.compose.animation.core.animateFloatAsState
import com.madhava.zotify.ui.theme.Motion
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.TextFieldLineLimits
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.input.clearText
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.platform.LocalFocusManager
import com.madhava.zotify.ui.Typing.typingField
import com.madhava.zotify.ui.painterResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import com.madhava.zotify.R
import com.madhava.zotify.ui.theme.ZColors

/** Search pill with a clear button, showing [placeholder] while empty. */
@Composable
fun SearchField(
    state: TextFieldState,
    placeholder: String,
    modifier: Modifier = Modifier,
    focusRequester: FocusRequester? = null,
) {
    val focus = LocalFocusManager.current
    val interaction = remember { MutableInteractionSource() }
    val focused by interaction.collectIsFocusedAsState()
    val empty = state.text.isEmpty()
    val shape = CircleShape
    // Focus lifts the pill a shade and lights its edge and icon, easing rather than switching.
    val lit by animateFloatAsState(if (focused) 1f else 0f, Motion.fadeIn(220), label = "searchFocus")
    Row(
        modifier = modifier
            .fillMaxWidth()
            .padding(horizontal = ScreenGutter)
            .height(52.dp)
            .clip(shape)
            .background(lerp(ZColors.Surface1, ZColors.Surface2, lit))
            .border(1.dp, lerp(ZColors.Hairline, ZColors.TextPrimary.copy(alpha = 0.3f), lit), shape)
            .padding(start = 16.dp, end = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(
            painterResource(R.drawable.ic_search),
            contentDescription = null,
            tint = lerp(ZColors.TextTertiary, ZColors.TextPrimary, lit),
            modifier = Modifier.size(20.dp),
        )
        Spacer(Modifier.width(12.dp))
        Box(Modifier.weight(1f), contentAlignment = Alignment.CenterStart) {
            if (empty) {
                Text(placeholder, style = MaterialTheme.typography.bodyLarge, color = ZColors.TextTertiary, maxLines = 1)
            }
            BasicTextField(
                state = state,
                lineLimits = TextFieldLineLimits.SingleLine,
                textStyle = MaterialTheme.typography.bodyLarge.copy(color = ZColors.TextPrimary),
                cursorBrush = SolidColor(ZColors.TextPrimary),
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search, autoCorrectEnabled = false),
                onKeyboardAction = { focus.clearFocus() },
                interactionSource = interaction,
                modifier = Modifier
                    .fillMaxWidth()
                    .then(if (focusRequester != null) Modifier.focusRequester(focusRequester) else Modifier)
                    .typingField()
                    // Esc leaves the field (the search stays).
                    .onPreviewKeyEvent {
                        if (it.key == Key.Escape && it.type == KeyEventType.KeyDown) {
                            focus.clearFocus()
                            true
                        } else {
                            false
                        }
                    }
                    .semantics { contentDescription = "Search" },
            )
        }
        AnimatedVisibility(
            visible = !empty,
            enter = fadeIn(Motion.fadeIn(180)) + scaleIn(Motion.pop(), initialScale = 0.5f),
            exit = fadeOut(Motion.fadeOut(120)) + scaleOut(Motion.fadeOut(160), targetScale = 0.5f),
        ) {
            IconCircleButton(
                icon = R.drawable.ic_close,
                contentDescription = "Clear search",
                onClick = { state.clearText() },
                tint = ZColors.TextSecondary,
                size = 42.dp,
                iconSize = 20.dp,
                haptic = null,
            )
        }
    }
}
