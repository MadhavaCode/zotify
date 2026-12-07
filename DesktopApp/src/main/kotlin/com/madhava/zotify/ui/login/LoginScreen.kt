package com.madhava.zotify.ui.login

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.AnimationVector1D
import androidx.compose.animation.core.VisibilityThreshold
import androidx.compose.animation.core.spring
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.autofill.ContentType
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusDirection
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.isShiftPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import com.madhava.zotify.R
import com.madhava.zotify.ui.components.IconCircleButton
import com.madhava.zotify.ui.components.PrimaryButton
import com.madhava.zotify.ui.components.ZTextField
import com.madhava.zotify.ui.painterResource
import com.madhava.zotify.ui.theme.Motion
import com.madhava.zotify.ui.theme.ZColors
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/**
 * The phone's login screen, centred in the window. Enter signs in, Tab moves between fields,
 * and the first empty field has the cursor when it opens.
 */
@Composable
fun LoginScreen(viewModel: LoginViewModel) {
    val state = viewModel.state
    val focus = LocalFocusManager.current
    val haptics = LocalHapticFeedback.current
    var showPassword by rememberSaveable { mutableStateOf(false) }

    // Shake the form when sign-in fails: a flick sideways that wobbles out on a loose spring.
    val shake = remember { Animatable(0f) }
    LaunchedEffect(state.failures) {
        if (state.failures == 0) return@LaunchedEffect
        haptics.performHapticFeedback(HapticFeedbackType.Reject)
        shake.animateTo(0f, ShakeSpring, initialVelocity = SHAKE_FLICK)
    }

    // On first show the parts arrive one after another: the logo pops, the rest rises in.
    val entrance = rememberEntrance(parts = 6)

    // The cursor starts in the first field still to fill (usually the password).
    val serverFocus = remember { FocusRequester() }
    val usernameFocus = remember { FocusRequester() }
    val passwordFocus = remember { FocusRequester() }
    LaunchedEffect(Unit) {
        withFrameNanos { } // The fields are attached after the first frame.
        when {
            viewModel.server.text.isBlank() -> serverFocus
            viewModel.username.text.isBlank() -> usernameFocus
            else -> passwordFocus
        }.requestFocus()
    }

    val submit = {
        focus.clearFocus()
        viewModel.submit()
    }

    Box(Modifier.fillMaxSize().background(ZColors.Black)) {
        AuroraBackground(Modifier.fillMaxSize())

        BoxWithConstraints(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = maxHeight)
                    .verticalScroll(rememberScrollState())
                    .padding(horizontal = 24.dp, vertical = 40.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.Center,
            ) {
                Column(
                    Modifier
                        .widthIn(max = FORM_WIDTH)
                        .onPreviewKeyEvent { event ->
                            if (event.type != KeyEventType.KeyDown) return@onPreviewKeyEvent false
                            when (event.key) {
                                Key.Enter, Key.NumPadEnter -> { submit(); true }
                                Key.Tab -> focus.moveFocus(if (event.isShiftPressed) FocusDirection.Previous else FocusDirection.Next)
                                else -> false
                            }
                        },
                ) {
                    LogoMark(Modifier.entrance(entrance, 0, pop = true))
                    Spacer(Modifier.height(28.dp))
                    Text(
                        text = "Zotify",
                        style = MaterialTheme.typography.displayLarge,
                        color = ZColors.TextPrimary,
                        modifier = Modifier.entrance(entrance, 1),
                    )
                    Text(
                        text = "Your music, streamed from home.",
                        style = MaterialTheme.typography.bodyLarge,
                        color = ZColors.TextSecondary,
                        modifier = Modifier.padding(top = 6.dp).entrance(entrance, 2),
                    )
                    Spacer(Modifier.height(40.dp))

                    Column(
                        Modifier
                            .entrance(entrance, 3)
                            .graphicsLayer { translationX = shake.value.dp.toPx() },
                    ) {
                        ZTextField(
                            state = viewModel.server,
                            label = "Server",
                            icon = R.drawable.ic_dns,
                            enabled = !state.loading,
                            focusRequester = serverFocus,
                            keyboardOptions = KeyboardOptions(
                                keyboardType = KeyboardType.Uri,
                                imeAction = ImeAction.Next,
                                autoCorrectEnabled = false,
                            ),
                        )
                        Spacer(Modifier.height(12.dp))
                        ZTextField(
                            state = viewModel.username,
                            label = "Username",
                            icon = R.drawable.ic_person,
                            enabled = !state.loading,
                            contentType = ContentType.Username,
                            focusRequester = usernameFocus,
                            keyboardOptions = KeyboardOptions(
                                keyboardType = KeyboardType.Ascii,
                                imeAction = ImeAction.Next,
                                autoCorrectEnabled = false,
                            ),
                        )
                        Spacer(Modifier.height(12.dp))
                        ZTextField(
                            state = viewModel.password,
                            label = "Password",
                            icon = R.drawable.ic_lock,
                            enabled = !state.loading,
                            secure = true,
                            revealed = showPassword,
                            contentType = ContentType.Password,
                            focusRequester = passwordFocus,
                            keyboardOptions = KeyboardOptions(
                                keyboardType = KeyboardType.Password,
                                imeAction = ImeAction.Done,
                                autoCorrectEnabled = false,
                            ),
                            onKeyboardAction = { submit() },
                            trailing = {
                                IconCircleButton(
                                    icon = if (showPassword) R.drawable.ic_visibility_off else R.drawable.ic_visibility,
                                    contentDescription = if (showPassword) "Hide password" else "Show password",
                                    onClick = { showPassword = !showPassword },
                                    tint = ZColors.TextTertiary,
                                    iconSize = 20.dp,
                                    haptic = null,
                                )
                            },
                        )
                    }

                    // The note opens a space under the form, then fades in as it settles.
                    var lastError by remember { mutableStateOf("") }
                    state.error?.let { lastError = it }
                    AnimatedVisibility(
                        visible = state.error != null,
                        enter = expandVertically(Motion.settle(IntSize.VisibilityThreshold), expandFrom = Alignment.Top) +
                            fadeIn(Motion.fadeIn(240, delayMillis = 60)) +
                            scaleIn(Motion.pop(), initialScale = 0.96f, transformOrigin = TransformOrigin(0.5f, 0f)),
                        exit = shrinkVertically(Motion.settle(IntSize.VisibilityThreshold), shrinkTowards = Alignment.Top) +
                            fadeOut(Motion.fadeOut(120)),
                    ) {
                        ErrorNote(lastError)
                    }

                    Spacer(Modifier.height(24.dp))
                    PrimaryButton(
                        text = when {
                            state.slow -> "Waking up server…"
                            state.loading -> "Connecting…"
                            else -> "Sign in"
                        },
                        onClick = submit,
                        loading = state.loading,
                        modifier = Modifier.fillMaxWidth().entrance(entrance, 4),
                    )
                    Row(
                        modifier = Modifier.fillMaxWidth().padding(top = 20.dp).entrance(entrance, 5),
                        horizontalArrangement = Arrangement.Center,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Icon(
                            painterResource(R.drawable.ic_lock),
                            contentDescription = null,
                            tint = ZColors.TextTertiary,
                            modifier = Modifier.size(13.dp),
                        )
                        Spacer(Modifier.width(6.dp))
                        Text(
                            text = "Your password never leaves this computer",
                            style = MaterialTheme.typography.labelMedium,
                            color = ZColors.TextTertiary,
                        )
                    }
                }
            }
        }
    }
}

/** The app icon: the Z on a black tile. */
@Composable
private fun LogoMark(modifier: Modifier = Modifier) {
    val shape = RoundedCornerShape(percent = 24)
    Box(
        modifier = modifier
            .size(84.dp)
            .clip(shape)
            .background(ZColors.IconBlack)
            .border(1.dp, ZColors.Hairline, shape),
        contentAlignment = Alignment.Center,
    ) {
        Image(
            painter = painterResource(R.drawable.zotify_mark_color),
            contentDescription = "Zotify",
            modifier = Modifier.size(54.dp),
        )
    }
}

@Composable
private fun ErrorNote(message: String) {
    Row(
        modifier = Modifier
            .padding(top = 14.dp)
            .fillMaxWidth()
            .clip(RoundedCornerShape(14.dp))
            .background(ZColors.Error.copy(alpha = 0.10f))
            .border(1.dp, ZColors.Error.copy(alpha = 0.22f), RoundedCornerShape(14.dp))
            .padding(horizontal = 14.dp, vertical = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(painterResource(R.drawable.ic_error), contentDescription = null, tint = ZColors.Error, modifier = Modifier.size(18.dp))
        Spacer(Modifier.width(10.dp))
        Text(message, style = MaterialTheme.typography.bodyMedium, color = ZColors.TextPrimary)
    }
}

/**
 * One progress (0 → 1) per part of the screen, started a beat apart, so the parts arrive one
 * after another. Runs once, when the screen first shows.
 */
@Composable
private fun rememberEntrance(parts: Int): List<Animatable<Float, AnimationVector1D>> {
    val steps = remember { List(parts) { Animatable(0f) } }
    LaunchedEffect(Unit) {
        steps.forEachIndexed { i, step ->
            launch {
                delay(ENTRANCE_START_MS + i * ENTRANCE_STAGGER_MS)
                step.animateTo(1f, Motion.settle())
            }
        }
    }
    return steps
}

/** Part [index] of an entrance: fades and rises into place, or with [pop], grows in with a touch of overshoot. */
private fun Modifier.entrance(steps: List<Animatable<Float, AnimationVector1D>>, index: Int, pop: Boolean = false) =
    graphicsLayer {
        val t = steps[index].value
        alpha = t.coerceIn(0f, 1f)
        if (pop) {
            val grow = 0.86f + 0.14f * t
            scaleX = grow
            scaleY = grow
        } else {
            translationY = (1f - t) * ENTRANCE_RISE.toPx()
        }
    }

/** Loose enough to wobble a few times, damped enough to stop within half a second. */
private val ShakeSpring = spring<Float>(dampingRatio = 0.25f, stiffness = 900f, visibilityThreshold = 0.1f)

/** How hard the form is flicked sideways (dp per second): about 14 dp at the first swing. */
private const val SHAKE_FLICK = 420f

private const val ENTRANCE_START_MS = 60L
private const val ENTRANCE_STAGGER_MS = 55L
private val ENTRANCE_RISE = 18.dp

/** The phone's form width, so the form looks the same as on the phone. */
private val FORM_WIDTH = 400.dp
