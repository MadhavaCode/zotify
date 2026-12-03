package com.madhava.zotify.ui.login

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.isImeVisible
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.foundation.layout.width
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
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.autofill.ContentType
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import com.madhava.zotify.R
import com.madhava.zotify.ui.components.IconCircleButton
import com.madhava.zotify.ui.components.PrimaryButton
import com.madhava.zotify.ui.components.ZTextField
import com.madhava.zotify.ui.theme.ZColors

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun LoginScreen(viewModel: LoginViewModel) {
    val state = viewModel.state
    val focus = LocalFocusManager.current
    val haptics = LocalHapticFeedback.current
    var showPassword by rememberSaveable { mutableStateOf(false) }

    // Shake the form when sign-in fails.
    val shake = remember { Animatable(0f) }
    LaunchedEffect(state.failures) {
        if (state.failures == 0) return@LaunchedEffect
        haptics.performHapticFeedback(HapticFeedbackType.Reject)
        for (x in listOf(14f, -11f, 8f, -5f, 2f, 0f)) shake.animateTo(x)
    }

    // Fade + rise in on first show.
    val appear = remember { Animatable(0f) }
    LaunchedEffect(Unit) { appear.animateTo(1f) }

    // With the keyboard up, tuck the logo away and keep the fields and button in view.
    val imeVisible = WindowInsets.isImeVisible
    val scroll = rememberScrollState()
    LaunchedEffect(imeVisible) {
        if (imeVisible) snapshotFlow { scroll.maxValue }.collect { scroll.scrollTo(it) }
    }

    val submit = {
        focus.clearFocus()
        viewModel.submit()
    }

    Box(Modifier.fillMaxSize().background(ZColors.Black)) {
        AuroraBackground(Modifier.fillMaxSize())

        BoxWithConstraints(Modifier.fillMaxSize()) {
            // Give back room at the top when the keyboard or an error needs it, so nothing gets cut off.
            val roomy = maxHeight * 0.13f
            val topSpace by animateDpAsState(
                targetValue = when {
                    imeVisible -> 12.dp
                    state.error != null -> (roomy - 64.dp).coerceAtLeast(16.dp)
                    else -> roomy
                },
                label = "topSpace",
            )
            Column(
                modifier = Modifier
                    .fillMaxSize()
                    .systemBarsPadding()
                    .imePadding()
                    .verticalScroll(scroll)
                    .padding(horizontal = 24.dp)
                    .graphicsLayer {
                        alpha = appear.value
                        translationY = (1f - appear.value) * 24.dp.toPx()
                    },
            ) {
                Spacer(Modifier.height(topSpace))
                AnimatedVisibility(
                    visible = !imeVisible,
                    enter = fadeIn() + expandVertically(),
                    exit = fadeOut() + shrinkVertically(),
                ) {
                    Column {
                        LogoMark()
                        Spacer(Modifier.height(28.dp))
                    }
                }
                Text(
                    text = "Zotify",
                    style = MaterialTheme.typography.displayLarge,
                    color = ZColors.TextPrimary,
                )
                AnimatedVisibility(
                    visible = !imeVisible,
                    enter = fadeIn() + expandVertically(),
                    exit = fadeOut() + shrinkVertically(),
                ) {
                    Text(
                        text = "Your music, streamed from home.",
                        style = MaterialTheme.typography.bodyLarge,
                        color = ZColors.TextSecondary,
                        modifier = Modifier.padding(top = 6.dp),
                    )
                }
                Spacer(Modifier.height(if (imeVisible) 24.dp else 40.dp))

                Column(Modifier.graphicsLayer { translationX = shake.value.dp.toPx() }) {
                    // "Next" moves to the next field by default; "Done" signs in.
                    ZTextField(
                        state = viewModel.server,
                        label = "Server",
                        icon = R.drawable.ic_dns,
                        enabled = !state.loading,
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

                AnimatedVisibility(
                    visible = state.error != null,
                    enter = fadeIn() + expandVertically(),
                    exit = fadeOut() + shrinkVertically(),
                ) {
                    ErrorNote(state.error.orEmpty())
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
                    modifier = Modifier.fillMaxWidth(),
                )
                AnimatedVisibility(
                    visible = !imeVisible,
                    enter = fadeIn(),
                    exit = fadeOut() + shrinkVertically(),
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth().padding(top = 20.dp),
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
                            text = "Your password never leaves this phone",
                            style = MaterialTheme.typography.labelMedium,
                            color = ZColors.TextTertiary,
                        )
                    }
                }
                Spacer(Modifier.height(if (imeVisible) 16.dp else 32.dp))
            }
        }
    }
}

/** The app icon: the Z on a black tile. */
@Composable
private fun LogoMark() {
    val shape = RoundedCornerShape(percent = 24)
    Box(
        modifier = Modifier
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
