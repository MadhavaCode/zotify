package com.madhava.zotify.data

import com.madhava.zotify.BuildConfig
import okhttp3.HttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull

/** A saved login. [serverUrl] is normalized, e.g. "http://192.168.1.20:4533". */
data class Credentials(
    val serverUrl: String,
    val username: String,
    val password: String,
) {
    val server: HttpUrl get() = serverUrl.toHttpUrlOrNull() ?: error("Invalid server URL")

    // Keep the password out of logs and crash reports.
    override fun toString() = "Credentials(serverUrl=$serverUrl, username=$username)"
}

/** The server the login screen starts with: `zotify.server` in local.properties, or empty. */
const val DEFAULT_SERVER_URL = BuildConfig.DEFAULT_SERVER_URL

/**
 * Turns whatever the user typed into a clean base URL, or null if it isn't one.
 * Accepts "192.168.1.20:4533", "http://host:4533/", "http://host:4533/rest", etc.
 */
fun normalizeServerUrl(input: String): String? {
    var text = input.trim()
    if (text.isEmpty()) return null
    if (!text.contains("://")) text = "http://$text"
    text = text.trimEnd('/')
    if (text.endsWith("/rest")) text = text.removeSuffix("/rest")
    val url = text.toHttpUrlOrNull() ?: return null
    return url.toString().trimEnd('/')
}
