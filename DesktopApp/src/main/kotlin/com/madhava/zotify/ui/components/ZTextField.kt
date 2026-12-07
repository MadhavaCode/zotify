package com.madhava.zotify.ui.components

import com.madhava.zotify.ui.theme.Motion
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.animateFloatAsState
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
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicSecureTextField
import androidx.compose.foundation.text.BasicTextField
import com.madhava.zotify.ui.Typing.typingField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.KeyboardActionHandler
import androidx.compose.foundation.text.input.TextFieldLineLimits
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.input.TextObfuscationMode
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.autofill.ContentType
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.graphics.graphicsLayer
import com.madhava.zotify.ui.painterResource
import androidx.compose.ui.semantics.contentType
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import com.madhava.zotify.ui.theme.ZColors

/**
 * A dark glass text field whose label floats up when you type.
 * With [secure] it becomes a password field (no copy, [revealed] shows the text).
 */
@Composable
fun ZTextField(
    state: TextFieldState,
    label: String,
    icon: String,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    keyboardOptions: KeyboardOptions = KeyboardOptions.Default,
    onKeyboardAction: KeyboardActionHandler? = null,
    secure: Boolean = false,
    revealed: Boolean = false,
    contentType: ContentType? = null,
    trailing: (@Composable () -> Unit)? = null,
    focusRequester: FocusRequester? = null,
) {
    val interaction = remember { MutableInteractionSource() }
    val focused by interaction.collectIsFocusedAsState()
    val raised by animateFloatAsState(
        targetValue = if (focused || state.text.isNotEmpty()) 1f else 0f,
        animationSpec = Motion.settle(),
        label = "labelRaise",
    )
    val borderColor by animateColorAsState(
        if (focused) ZColors.TextPrimary.copy(alpha = 0.35f) else ZColors.Hairline,
        Motion.fadeIn(200),
        label = "fieldBorder",
    )
    val iconColor by animateColorAsState(
        if (focused) ZColors.TextPrimary else ZColors.TextTertiary,
        Motion.fadeIn(200),
        label = "fieldIcon",
    )
    val shape = RoundedCornerShape(16.dp)
    val textStyle = MaterialTheme.typography.bodyLarge.copy(color = ZColors.TextPrimary)
    val fieldModifier = Modifier
        .typingField()
        .fillMaxWidth()
        .graphicsLayer {
            translationY = 9.dp.toPx() * raised
            alpha = raised
        }
        .semantics { if (contentType != null) this.contentType = contentType }
        .then(if (focusRequester != null) Modifier.focusRequester(focusRequester) else Modifier)

    Row(
        modifier = modifier
            .fillMaxWidth()
            .height(62.dp)
            .clip(shape)
            .background(ZColors.Surface1.copy(alpha = 0.78f))
            .border(1.dp, borderColor, shape)
            .padding(start = 18.dp, end = if (trailing != null) 6.dp else 18.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(painterResource(icon), contentDescription = null, tint = iconColor, modifier = Modifier.size(20.dp))
        Spacer(Modifier.width(14.dp))
        Box(Modifier.weight(1f), contentAlignment = Alignment.CenterStart) {
            Text(
                text = label,
                style = MaterialTheme.typography.bodyLarge,
                color = if (focused) ZColors.TextSecondary else ZColors.TextTertiary,
                maxLines = 1,
                modifier = Modifier.graphicsLayer {
                    val scale = 1f - 0.28f * raised
                    scaleX = scale
                    scaleY = scale
                    transformOrigin = TransformOrigin(0f, 0.5f)
                    translationY = -11.dp.toPx() * raised
                },
            )
            if (secure) {
                BasicSecureTextField(
                    state = state,
                    enabled = enabled,
                    textStyle = textStyle,
                    cursorBrush = SolidColor(ZColors.TextPrimary),
                    keyboardOptions = keyboardOptions,
                    onKeyboardAction = onKeyboardAction,
                    textObfuscationMode = if (revealed) TextObfuscationMode.Visible else TextObfuscationMode.RevealLastTyped,
                    interactionSource = interaction,
                    modifier = fieldModifier,
                )
            } else {
                BasicTextField(
                    state = state,
                    enabled = enabled,
                    lineLimits = TextFieldLineLimits.SingleLine,
                    textStyle = textStyle,
                    cursorBrush = SolidColor(ZColors.TextPrimary),
                    keyboardOptions = keyboardOptions,
                    onKeyboardAction = onKeyboardAction,
                    interactionSource = interaction,
                    modifier = fieldModifier,
                )
            }
        }
        trailing?.invoke()
    }
}
