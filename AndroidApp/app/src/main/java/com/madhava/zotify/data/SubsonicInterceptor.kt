package com.madhava.zotify.data

import android.content.Context
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import java.security.MessageDigest
import java.security.SecureRandom
import okhttp3.Interceptor
import okhttp3.Response

/**
 * For requests to [SubsonicUrls.HOST]: points them at the real server and adds
 * u / s (new random salt) / t = md5(password + salt) / v / c / f. The password itself is never sent.
 *
 * A request can carry its own [Credentials] as a tag (used to test a login before saving it).
 */
class SubsonicInterceptor(
    context: Context,
    private val session: SessionStore,
) : Interceptor {
    private val connectivity = context.getSystemService(ConnectivityManager::class.java)
    private val random = SecureRandom()

    override fun intercept(chain: Interceptor.Chain): Response {
        val request = chain.request()
        if (request.url.host != SubsonicUrls.HOST) return chain.proceed(request)

        val credentials = request.tag(Credentials::class.java)
            ?: session.currentCredentials()
            ?: throw AppErrorException(AppError.SignedOut)
        val server = credentials.server
        checkNetwork(server.host)

        val salt = newSalt()
        val url = server.newBuilder()
            .encodedPath(server.encodedPath.trimEnd('/') + request.url.encodedPath)
            .encodedQuery(request.url.encodedQuery)
            .addQueryParameter("u", credentials.username)
            .addQueryParameter("s", salt)
            .addQueryParameter("t", md5Hex(credentials.password + salt))
            .addQueryParameter("v", API_VERSION)
            .addQueryParameter("c", CLIENT_NAME)
            .addQueryParameter("f", "json")
            .build()
        return chain.proceed(request.newBuilder().url(url).build())
    }

    /** Fails fast with a clear reason instead of waiting for a connection timeout. */
    private fun checkNetwork(host: String) {
        networkProblem(connectivity, host)?.let { throw AppErrorException(it) }
    }

    private fun newSalt(): String {
        val bytes = ByteArray(8).also(random::nextBytes)
        return bytes.joinToString("") { "%02x".format(it) }
    }

    companion object {
        const val API_VERSION = "1.16.1"
        const val CLIENT_NAME = "zotify"

        fun md5Hex(text: String): String =
            MessageDigest.getInstance("MD5")
                .digest(text.toByteArray(Charsets.UTF_8))
                .joinToString("") { "%02x".format(it) }

        /**
         * Why the server at [host] can't be reached from this phone right now, or null if it
         * can be tried: no network at all, or Tailscale off for a Tailscale address.
         */
        fun networkProblem(connectivity: ConnectivityManager, host: String): AppError? {
            val network = connectivity.activeNetwork ?: return AppError.Offline
            val capabilities = connectivity.getNetworkCapabilities(network) ?: return AppError.Offline
            val vpn = capabilities.hasTransport(NetworkCapabilities.TRANSPORT_VPN)
            if (isTailnetHost(host) && !vpn) return AppError.TailscaleOff
            // Tailscale stays "connected" with no Wi-Fi or mobile data under it; requests
            // would only wait for a timeout. Its network then carries no other transport.
            if (vpn && !hasUnderlyingTransport(capabilities) && !anyOtherInternet(connectivity)) return AppError.Offline
            return null
        }

        private fun hasUnderlyingTransport(capabilities: NetworkCapabilities): Boolean =
            capabilities.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) ||
                capabilities.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR) ||
                capabilities.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET)

        /** Whether some network other than a VPN can reach the internet. */
        @Suppress("DEPRECATION") // allNetworks: still the simple way to look at every network.
        private fun anyOtherInternet(connectivity: ConnectivityManager): Boolean =
            connectivity.allNetworks.any { network ->
                val caps = connectivity.getNetworkCapabilities(network) ?: return@any false
                !caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN) &&
                    caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
            }

        /** Tailscale addresses live in 100.64.0.0/10; MagicDNS names end in .ts.net. */
        fun isTailnetHost(host: String): Boolean {
            if (host.endsWith(".ts.net")) return true
            val parts = host.split('.').mapNotNull { it.toIntOrNull() }
            return parts.size == 4 && parts[0] == 100 && parts[1] in 64..127
        }
    }
}
