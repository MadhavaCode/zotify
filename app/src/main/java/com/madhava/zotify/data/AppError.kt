package com.madhava.zotify.data

import java.io.IOException
import java.io.InterruptedIOException
import java.net.ConnectException
import java.net.NoRouteToHostException
import java.net.SocketException
import java.net.SocketTimeoutException
import java.net.UnknownHostException
import java.net.UnknownServiceException
import kotlinx.serialization.SerializationException
import retrofit2.HttpException

/** Every failure the user can see, with the words we show them. */
sealed class AppError(val title: String, val message: String) {
    data object TailscaleOff : AppError("Tailscale is off", "Turn on Tailscale to reach your server.")
    data object Offline : AppError("You're offline", "Connect to Wi-Fi, then try again.")
    data object Unreachable : AppError("Can't reach server", "Is Tailscale on? If it is, the server may be down.")
    data object Timeout : AppError("Server is taking too long", "It may still be waking up. Try again in a moment.")
    data object WrongLogin : AppError("Wrong username or password", "Check your login and try again.")
    data object NotAServer : AppError("No music server there", "Check the server address.")
    data object CleartextBlocked : AppError("Address not allowed", "This server needs https://. Plain http:// works only for the server the app was built for.")
    data object SignedOut : AppError("Signed out", "Sign in to keep listening.")
    data object ReservedName : AppError("Name not available", "“Downloads” is kept for your downloaded songs.")
    class Server(detail: String) : AppError("Server error", detail)
    class Unknown(detail: String) : AppError("Something went wrong", detail)

    /** One line for small spaces like the login form or a snackbar. */
    val summary: String
        get() = when (this) {
            TailscaleOff, Unreachable -> "Can't reach server — is Tailscale on?"
            ReservedName -> message
            else -> title
        }
}

