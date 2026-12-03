package com.madhava.zotify.playback

import androidx.media3.common.PlaybackException
import com.madhava.zotify.data.AppError
import com.madhava.zotify.data.toAppError

private val namedErrors: List<AppError>
    get() = listOf(
        AppError.TailscaleOff, AppError.Offline, AppError.Unreachable, AppError.Timeout,
        AppError.WrongLogin, AppError.NotAServer, AppError.CleartextBlocked, AppError.SignedOut,
    )

/**
 * Player errors reach the app from the service as a copy, which keeps the error code and
 * messages but not our own exception types. This recovers what to tell the user.
 */
fun PlaybackException.toPlayerError(): AppError {
    val direct = toAppError()
    if (direct !is AppError.Unknown) return direct

    var cause: Throwable? = this
    while (cause != null) {
        namedErrors.firstOrNull { it.title == cause.message }?.let { return it }
        cause = cause.cause
    }

    return when (errorCode) {
        PlaybackException.ERROR_CODE_IO_NETWORK_CONNECTION_FAILED -> AppError.Unreachable
        PlaybackException.ERROR_CODE_IO_NETWORK_CONNECTION_TIMEOUT -> AppError.Timeout
        PlaybackException.ERROR_CODE_IO_CLEARTEXT_NOT_PERMITTED -> AppError.CleartextBlocked
        PlaybackException.ERROR_CODE_IO_BAD_HTTP_STATUS,
        PlaybackException.ERROR_CODE_IO_FILE_NOT_FOUND,
        -> AppError.Server("This song couldn't be loaded.")
        in 3000..3999 -> AppError.Server("This file can't be played.")
        else -> AppError.Unknown(errorCodeName)
    }
}
