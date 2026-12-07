package com.madhava.zotify.ui.components

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import com.madhava.zotify.ui.theme.Motion
import kotlinx.coroutines.Job
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.PressInteraction
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import kotlinx.coroutines.launch
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.PointerIcon
import androidx.compose.ui.input.pointer.pointerHoverIcon
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.Role

/**
 * Click with a springy "press in" instead of a ripple. Used for buttons and rows
 * so every touch feels physical.
 */
@Composable
fun Modifier.pressable(
    onClick: () -> Unit,
    enabled: Boolean = true,
    pressedScale: Float = 0.96f,
    haptic: HapticFeedbackType? = null,
    role: Role = Role.Button,
    interactionSource: MutableInteractionSource = remember { MutableInteractionSource() },
    onLongClick: (() -> Unit)? = null,
): Modifier {
    // The press-in runs on its own, without rebuilding the screen around it. It goes in fast
    // and firm, and comes back with a little give. A quick tap (in a list the press is only
    // reported once the finger lifts) still gets a visible press before it springs back.
    val scale = remember { Animatable(1f) }
    val pressedTo by rememberUpdatedState(pressedScale)
    LaunchedEffect(interactionSource) {
        val presses = mutableListOf<PressInteraction.Press>()
        var pressedAt = 0L
        var job: Job? = null
        interactionSource.interactions.collect { interaction ->
            var cancelled = false
            when (interaction) {
                is PressInteraction.Press -> {
                    if (presses.isEmpty()) pressedAt = uptimeMillis()
                    presses += interaction
                }
                is PressInteraction.Release -> presses -= interaction.press
                is PressInteraction.Cancel -> {
                    presses -= interaction.press
                    cancelled = true
                }
                else -> return@collect
            }
            job?.cancel()
            job = launch {
                when {
                    presses.isNotEmpty() -> scale.animateTo(pressedTo, Motion.snappy())
                    // Became a scroll: just let go, no bounce.
                    cancelled -> scale.animateTo(1f, Motion.settle())
                    else -> {
                        val held = uptimeMillis() - pressedAt
                        if (held < MIN_PRESS_MS) {
                            scale.animateTo(pressedTo, tween((MIN_PRESS_MS - held).toInt(), easing = Motion.Emphasized))
                        }
                        scale.animateTo(1f, Motion.release())
                    }
                }
            }
        }
    }
    val haptics = LocalHapticFeedback.current
    return this
        .graphicsLayer {
            scaleX = scale.value
            scaleY = scale.value
        }
        .then(if (enabled) Modifier.pointerHoverIcon(PointerIcon.Hand) else Modifier)
        .combinedClickable(
            interactionSource = interactionSource,
            indication = null,
            enabled = enabled,
            role = role,
            onLongClick = onLongClick?.let { longClick ->
                {
                    haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                    longClick()
                }
            },
        ) {
            haptic?.let(haptics::performHapticFeedback)
            onClick()
        }
}

private fun uptimeMillis(): Long = System.nanoTime() / 1_000_000

/** The shortest press you see, however quick the tap. */
private const val MIN_PRESS_MS = 90L
