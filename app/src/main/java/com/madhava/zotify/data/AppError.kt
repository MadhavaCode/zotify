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

/** Errors that mean the server can't be reached from here right now (as opposed to a problem with one song). */
val AppError.isNoConnection: Boolean
    get() = this == AppError.TailscaleOff || this == AppError.Offline || this == AppError.Unreachable || this == AppError.Timeout

/** Carries an [AppError] through OkHttp, Retrofit and Media3 (which all expect IOExceptions). */
class AppErrorException(val error: AppError) : IOException(error.title)

fun subsonicError(code: Int, message: String?): AppError = when (code) {
    40 -> AppError.WrongLogin
    41 -> AppError.Server("This server doesn't support token login.")
    50 -> AppError.Server("This account isn't allowed to do that.")
    70 -> AppError.Server("Not found on the server.")
    else -> AppError.Server(message ?: "Error $code")
}

/** Maps any exception (including ones wrapped by Media3) to what we tell the user. */
fun Throwable.toAppError(): AppError {
    var cause: Throwable? = this
    while (cause != null) {
        when (cause) {
            is AppErrorException -> return cause.error
            is UnknownServiceException ->
                if (cause.message.orEmpty().contains("CLEARTEXT", ignoreCase = true)) return AppError.CleartextBlocked
            is SocketTimeoutException -> return AppError.Timeout
            is UnknownHostException, is ConnectException, is NoRouteToHostException -> return AppError.Unreachable
            is HttpException -> return if (cause.code() == 404) AppError.NotAServer else AppError.Server("HTTP ${cause.code()}")
            is SerializationException -> return AppError.NotAServer
        }
        cause = cause.cause
    }
    // Generic network failures that didn't match anything more specific.
    var generic: Throwable? = this
    while (generic != null) {
        if (generic is InterruptedIOException) return AppError.Timeout
        if (generic is SocketException) return AppError.Unreachable
        generic = generic.cause
    }
    return AppError.Unknown(message ?: javaClass.simpleName)
}
