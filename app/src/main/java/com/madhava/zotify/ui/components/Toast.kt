package com.madhava.zotify.ui.components

import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.SizeTransform
import androidx.compose.animation.core.MutableTransitionState
import androidx.compose.animation.core.VisibilityThreshold
import androidx.compose.animation.core.tween
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
import androidx.compose.animation.togetherWith
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import com.madhava.zotify.R
import com.madhava.zotify.data.AppError
import com.madhava.zotify.ui.theme.LocalAccent
import com.madhava.zotify.ui.theme.Motion
import com.madhava.zotify.ui.theme.ZColors
import kotlinx.coroutines.delay

/**
 * A short message: something went wrong, or something worked ("Added to Gym").
 * Each one is its own message (identity equality), so the same text twice shows twice.
 */
class ToastMessage(val text: String, val isError: Boolean) {
    constructor(error: AppError) : this(error.summary, isError = true)
}

/**
 * A short message that floats above everything, then goes away. It takes no room: nothing
 * below or around it moves when it comes and goes. It rises in with a little spring and
 * sinks away; a new message while one shows swaps its text in place.
 */
@Composable
fun Toast(message: ToastMessage?, onShown: (ToastMessage) -> Unit, modifier: Modifier = Modifier) {
    // The text stays put while the toast animates out; [visible] drives the animation.
    var shown by remember { mutableStateOf<ToastMessage?>(null) }
    val visible = remember { MutableTransitionState(false) }
    LaunchedEffect(message) {
        if (message == null) return@LaunchedEffect
        shown = message
        visible.targetState = true
        delay(SHOW_MS)
        visible.targetState = false
        onShown(message)
    }
    Box(modifier.fillMaxWidth()) {
        AnimatedVisibility(
            visibleState = visible,
            enter = fadeIn(Motion.fadeIn(200)) +
                slideInVertically(Motion.pop(IntOffset.VisibilityThreshold)) { it / 2 } +
                scaleIn(Motion.pop(), initialScale = 0.92f, transformOrigin = TransformOrigin(0.5f, 1f)),
            exit = fadeOut(Motion.fadeOut(180)) +
                slideOutVertically(tween(220, easing = Motion.EmphasizedAccelerate)) { it / 3 } +
                scaleOut(tween(220, easing = Motion.EmphasizedAccelerate), targetScale = 0.96f, transformOrigin = TransformOrigin(0.5f, 1f)),
        ) {
            val current = shown ?: return@AnimatedVisibility
            val accent = LocalAccent.current
            val shape = RoundedCornerShape(22.dp)
            Box(
                Modifier
                    .fillMaxWidth()
                    .shadow(18.dp, shape, ambientColor = Color.Black, spotColor = Color.Black)
                    .clip(shape)
                    .background(ZColors.Surface3)
                    .border(1.dp, ZColors.Hairline, shape),
            ) {
                // A new message slides its text up into place, the old one out of the way.
                AnimatedContent(
                    targetState = current,
                    transitionSpec = {
                        (fadeIn(Motion.fadeIn(220, delayMillis = 40)) + slideInVertically(Motion.settle(IntOffset.VisibilityThreshold)) { it / 3 }) togetherWith
                            (fadeOut(Motion.fadeOut(120)) + slideOutVertically(Motion.settle(IntOffset.VisibilityThreshold)) { -it / 3 }) using
                            SizeTransform(clip = false) { _, _ -> Motion.settle(IntSize.VisibilityThreshold) }
                    },
                    label = "toastText",
                ) { toast ->
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(horizontal = 18.dp, vertical = 14.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Icon(
                            painter = painterResource(if (toast.isError) R.drawable.ic_error else R.drawable.ic_check_circle),
                            contentDescription = null,
                            tint = if (toast.isError) ZColors.Error else accent,
                            modifier = Modifier.size(18.dp),
                        )
                        Spacer(Modifier.width(10.dp))
                        Text(
                            text = toast.text,
                            style = MaterialTheme.typography.bodyMedium,
                            color = ZColors.TextPrimary,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
            }
        }
    }
}

private const val SHOW_MS = 3_200L
