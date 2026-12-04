package com.madhava.zotify.ui

import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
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
                (fadeIn(tween(420, delayMillis = 80)) + scaleIn(tween(420, delayMillis = 80), initialScale = 0.97f)) togetherWith
                    fadeOut(tween(200))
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
