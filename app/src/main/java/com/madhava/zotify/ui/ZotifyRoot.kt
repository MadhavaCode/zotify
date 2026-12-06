package com.madhava.zotify.ui

import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.core.snap
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Modifier
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewmodel.compose.viewModel
import com.madhava.zotify.AppContainer
import com.madhava.zotify.data.SessionState
import com.madhava.zotify.ui.components.rememberArtworkAccent
import com.madhava.zotify.ui.login.LoginScreen
import com.madhava.zotify.ui.login.LoginViewModel
import com.madhava.zotify.ui.theme.LocalAccent
import com.madhava.zotify.ui.theme.Motion
import com.madhava.zotify.ui.theme.ZColors
import java.util.UUID

/** Shows the login screen or the app, depending on whether a login is saved. */
@Composable
fun ZotifyRoot(container: AppContainer) {
    val session by container.session.state.collectAsStateWithLifecycle()
    val playerState by container.player.state.collectAsStateWithLifecycle()
    val accent by rememberArtworkAccent(
        coverArtId = playerState.nowPlaying?.coverArtId,
        upcoming = listOf(playerState.nextCoverArtId, playerState.previousCoverArtId),
    )

    CompositionLocalProvider(LocalAccent provides accent) {
        AnimatedContent(
            targetState = session,
            contentKey = { it::class },
            transitionSpec = {
                when {
                    // Leaving the splash: just a quick fade, nothing to wait for.
                    initialState is SessionState.Loading -> fadeIn(Motion.fadeIn(180)) togetherWith fadeOut(snap())
                    // Signing in: the login moves on past you as the app comes forward.
                    targetState is SessionState.LoggedIn ->
                        (fadeIn(Motion.fadeIn(320, delayMillis = 60)) + scaleIn(Motion.settle(), initialScale = 0.94f)) togetherWith
                            (fadeOut(Motion.fadeOut(160)) + scaleOut(Motion.settle(), targetScale = 1.04f))
                    // Signing out: the app sinks back; the login brings itself in.
                    else -> fadeIn(Motion.fadeIn(200, delayMillis = 80)) togetherWith
                        (fadeOut(Motion.fadeOut(200)) + scaleOut(Motion.settle(), targetScale = 0.94f))
                }
            },
            label = "root",
            modifier = Modifier.fillMaxSize().background(ZColors.Black),
        ) { current ->
            // Each time a screen appears it gets fresh state (kept across rotation), so nothing
            // from a previous sign-in, like a typed password, lingers.
            val key = rememberSaveable { UUID.randomUUID().toString() }
            when (current) {
                SessionState.Loading -> Box(Modifier.fillMaxSize().background(ZColors.Black))

                is SessionState.LoggedOut -> {
                    val vm = viewModel(key = "login-$key") {
                        LoginViewModel(container.session, container.repository, current.lastServerUrl, current.lastUsername)
                    }
                    LoginScreen(vm)
                }

                is SessionState.LoggedIn -> {
                    val vm = viewModel(key = "main-$key") { MainViewModel(container) }
                    MainScreen(container = container, credentials = current.credentials, viewModel = vm)
                }
            }
        }
    }
}
