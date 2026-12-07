package com.madhava.zotify.ui.login

import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.input.clearText
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.madhava.zotify.data.AppErrorException
import com.madhava.zotify.data.Credentials
import com.madhava.zotify.data.MusicRepository
import com.madhava.zotify.data.SessionStore
import com.madhava.zotify.data.normalizeServerUrl
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.launch

data class LoginUiState(
    val loading: Boolean = false,
    /** The server is slow to answer (its drive is probably spinning up). */
    val slow: Boolean = false,
    val error: String? = null,
    /** Goes up on every failure; the form shakes when it changes. */
    val failures: Int = 0,
)

class LoginViewModel(
    private val session: SessionStore,
    private val repository: MusicRepository,
    initialServer: String,
    initialUsername: String,
) : ViewModel() {
    val server = TextFieldState(initialServer)
    val username = TextFieldState(initialUsername)
    val password = TextFieldState()

    var state by mutableStateOf(LoginUiState())
        private set

    init {
        // Typing again clears the last error.
        viewModelScope.launch {
            snapshotFlow { Triple(server.text.toString(), username.text.toString(), password.text.toString()) }
                .drop(1)
                .collect { if (state.error != null) state = state.copy(error = null) }
        }
    }

    fun submit() {
        if (state.loading) return
        val serverUrl = normalizeServerUrl(server.text.toString())
            ?: return fail("Enter a server address, like http://192.168.1.20:4533")
        val user = username.text.toString().trim()
        if (user.isEmpty()) return fail("Enter your username")
        val pass = password.text.toString()
        if (pass.isEmpty()) return fail("Enter your password")

        val credentials = Credentials(serverUrl, user, pass)
        state = state.copy(loading = true, slow = false, error = null)
        viewModelScope.launch {
            val slowHint = launch {
                delay(3_500)
                state = state.copy(slow = true)
            }
            try {
                repository.checkLogin(credentials)
                session.save(credentials) // The app switches to the library on its own.
                password.clearText()
            } catch (e: AppErrorException) {
                fail(e.error.summary)
            } finally {
                slowHint.cancel()
                state = state.copy(loading = false, slow = false)
            }
        }
    }

    private fun fail(message: String) {
        state = state.copy(loading = false, slow = false, error = message, failures = state.failures + 1)
    }
}
