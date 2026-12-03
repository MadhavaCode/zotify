package com.madhava.zotify

import android.graphics.Color
import android.os.Bundle
import android.view.View
import android.view.ViewTreeObserver
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import com.madhava.zotify.data.SessionState
import com.madhava.zotify.ui.ZotifyRoot
import com.madhava.zotify.ui.theme.ZotifyTheme

class MainActivity : ComponentActivity() {
    private val container get() = (application as ZotifyApp).container

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge(
            statusBarStyle = SystemBarStyle.dark(Color.TRANSPARENT),
            navigationBarStyle = SystemBarStyle.dark(Color.TRANSPARENT),
        )
        window.isNavigationBarContrastEnforced = false
        keepSplashUntilSessionLoaded()
        setContent {
            ZotifyTheme {
                ZotifyRoot(container)
            }
        }
    }

    override fun onStart() {
        super.onStart()
        container.player.connect()
        container.downloads.onAppVisible()
        // If the app opened with no connection, the hearts haven't loaded yet.
        container.favorites.refreshIfNeeded()
    }

    override fun onStop() {
        container.player.disconnect()
        super.onStop()
    }

    /** Avoids flashing the login screen before we know a login is saved (takes a few ms). */
    private fun keepSplashUntilSessionLoaded() {
        val content = findViewById<View>(android.R.id.content)
        content.viewTreeObserver.addOnPreDrawListener(
            object : ViewTreeObserver.OnPreDrawListener {
                override fun onPreDraw(): Boolean {
                    if (container.session.state.value is SessionState.Loading) return false
                    content.viewTreeObserver.removeOnPreDrawListener(this)
                    return true
                }
            },
        )
    }
}
