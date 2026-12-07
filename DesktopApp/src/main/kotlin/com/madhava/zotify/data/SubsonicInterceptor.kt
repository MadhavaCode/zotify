package com.madhava.zotify.data

import java.net.Inet4Address
import java.net.NetworkInterface
import java.security.MessageDigest
import java.security.SecureRandom
import okhttp3.HttpUrl
import okhttp3.Interceptor
import okhttp3.Response

/**
 * For requests to [SubsonicUrls.HOST]: points them at the real server and adds
 * u / s (new random salt) / t = md5(password + salt) / v / c / f. The password itself is never sent.
 *
 * A request can carry its own [Credentials] as a tag (used to test a login before saving it).
 */
class SubsonicInterceptor(private val session: SessionStore) : Interceptor {
    private val random = SecureRandom()

    override fun intercept(chain: Interceptor.Chain): Response {
        val request = chain.request()
        if (request.url.host != SubsonicUrls.HOST) return chain.proceed(request)

        val credentials = request.tag(Credentials::class.java)
            ?: session.currentCredentials()
            ?: throw AppErrorException(AppError.SignedOut)
        val server = credentials.server
        networkProblem(server.host)?.let { throw AppErrorException(it) }
        return chain.proceed(request.newBuilder().url(sign(request.url, credentials)).build())
    }

    /** [url] (on the placeholder host) pointed at the real server, with fresh auth added. */
    fun sign(url: HttpUrl, credentials: Credentials): HttpUrl {
        val server = credentials.server
        val salt = newSalt()
        return server.newBuilder()
            .encodedPath(server.encodedPath.trimEnd('/') + url.encodedPath)
            .encodedQuery(url.encodedQuery)
            .addQueryParameter("u", credentials.username)
            .addQueryParameter("s", salt)
            .addQueryParameter("t", md5Hex(credentials.password + salt))
            .addQueryParameter("v", API_VERSION)
            .addQueryParameter("c", CLIENT_NAME)
            .addQueryParameter("f", "json")
            .build()
    }

    private fun newSalt(): String {
        val bytes = ByteArray(8).also(random::nextBytes)
        return bytes.joinToString("") { "%02x".format(it) }
    }

    companion object {
        const val API_VERSION = "1.16.1"

        /** Navidrome tells players apart by this name; the phone is "zotify". */
        const val CLIENT_NAME = "zotify-linux"

        fun md5Hex(text: String): String =
            MessageDigest.getInstance("MD5")
                .digest(text.toByteArray(Charsets.UTF_8))
                .joinToString("") { "%02x".format(it) }

        /** The network doesn't change often; looking it up costs a few ms, so it's kept briefly. */
        @Volatile private var checked: Pair<Long, NetworkView>? = null

        /**
         * Why the server at [host] can't be reached from this computer right now, or null if it
         * can be tried: no network at all, or Tailscale off for a Tailscale address.
         */
        fun networkProblem(host: String): AppError? {
            val view = networkView()
            if (isTailnetHost(host) && !view.tailscale) return AppError.TailscaleOff
            // Tailscale can stay up with no Wi-Fi or cable under it; requests would only time out.
            if (!view.other) return AppError.Offline
            return null
        }

        private class NetworkView(val tailscale: Boolean, val other: Boolean)

        private fun networkView(): NetworkView {
            val now = System.nanoTime()
            checked?.let { (at, view) -> if (now - at < 2_000_000_000L) return view }
            var tailscale = false
            var other = false
            runCatching {
                for (nic in NetworkInterface.getNetworkInterfaces()) {
                    if (!nic.isUp || nic.isLoopback || nic.isVirtualBridge()) continue
                    val v4 = nic.inetAddresses.toList().filterIsInstance<Inet4Address>()
                    when {
                        v4.any { isTailnetHost(it.hostAddress) } -> tailscale = true
                        nic.inetAddresses.toList().any { !it.isLinkLocalAddress && !it.isLoopbackAddress } -> other = true
                    }
                }
            }.onFailure {
                // Can't tell: let the request try.
                tailscale = true
                other = true
            }
            return NetworkView(tailscale, other).also { checked = now to it }
        }

        /** Container and VM bridges are "up" even with no way out, so they don't count as a connection. */
        private fun NetworkInterface.isVirtualBridge(): Boolean =
            listOf("docker", "br-", "veth", "virbr", "vmnet", "lxc", "podman").any { name.startsWith(it) }

        /** Tailscale addresses live in 100.64.0.0/10; MagicDNS names end in .ts.net. */
        fun isTailnetHost(host: String): Boolean {
            if (host.endsWith(".ts.net")) return true
            val parts = host.split('.').mapNotNull { it.toIntOrNull() }
            return parts.size == 4 && parts[0] == 100 && parts[1] in 64..127
        }
    }
}
