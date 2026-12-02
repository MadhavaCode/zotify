package com.madhava.zotify.data

import android.content.Context
import androidx.datastore.preferences.core.PreferenceDataStoreFactory
import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.stringPreferencesKey
import androidx.datastore.preferences.preferencesDataStoreFile
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking

sealed interface SessionState {
    data object Loading : SessionState

    /** Not logged in. Remembers the last server and username to prefill the form. */
    data class LoggedOut(val lastServerUrl: String, val lastUsername: String) : SessionState

    data class LoggedIn(val credentials: Credentials) : SessionState
}

/** Saves the login in DataStore. The password is encrypted with [PasswordCipher]. */
class SessionStore(context: Context, scope: CoroutineScope) {
    private val dataStore = PreferenceDataStoreFactory.create(
        produceFile = { context.preferencesDataStoreFile("session") },
    )

    private val _state = MutableStateFlow<SessionState>(SessionState.Loading)
    val state: StateFlow<SessionState> = _state.asStateFlow()

    init {
        scope.launch { _state.value = load() }
    }

    /**
     * The current login, or null when logged out. Safe to call from network threads,
     * including before the initial load has finished (it then reads DataStore directly).
     */
    fun currentCredentials(): Credentials? = when (val state = _state.value) {
        is SessionState.LoggedIn -> state.credentials
        is SessionState.LoggedOut -> null
        SessionState.Loading -> (runBlocking { load() } as? SessionState.LoggedIn)?.credentials
    }

    suspend fun save(credentials: Credentials) {
        val encrypted = PasswordCipher.encrypt(credentials.password)
        dataStore.edit {
            it[SERVER_URL] = credentials.serverUrl
            it[USERNAME] = credentials.username
            it[PASSWORD] = encrypted
        }
        _state.value = SessionState.LoggedIn(credentials)
    }

    /** Signs out but keeps the server and username so the form is prefilled next time. */
    suspend fun signOut() {
        val current = currentCredentials()
        dataStore.edit { it.remove(PASSWORD) }
        _state.value = SessionState.LoggedOut(
            lastServerUrl = current?.serverUrl ?: DEFAULT_SERVER_URL,
            lastUsername = current?.username.orEmpty(),
        )
    }

    private suspend fun load(): SessionState {
        val prefs: Preferences = dataStore.data.first()
        val server = prefs[SERVER_URL]
        val username = prefs[USERNAME]
        val password = prefs[PASSWORD]?.let(PasswordCipher::decrypt)
        return if (server != null && username != null && password != null) {
            SessionState.LoggedIn(Credentials(server, username, password))
        } else {
            SessionState.LoggedOut(server ?: DEFAULT_SERVER_URL, username.orEmpty())
        }
    }

    private companion object {
        val SERVER_URL = stringPreferencesKey("server_url")
        val USERNAME = stringPreferencesKey("username")
        val PASSWORD = stringPreferencesKey("password_encrypted")
    }
}
