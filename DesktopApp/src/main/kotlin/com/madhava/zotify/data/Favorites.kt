package com.madhava.zotify.data

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

/**
 * Your liked songs ("starred" in Navidrome), shared by every screen: the heart in the player
 * card, the song menu and the Liked Songs page. A tap shows at once; if the server says no,
 * it flips back and the error is reported.
 */
class Favorites(private val repository: MusicRepository, private val scope: CoroutineScope) {
    private val _ids = MutableStateFlow<Set<String>>(emptySet())
    /** Ids of the liked songs. */
    val ids: StateFlow<Set<String>> = _ids.asStateFlow()

    private val _changes = MutableSharedFlow<Unit>(extraBufferCapacity = 1)
    /** A like or unlike was saved (so the Liked Songs page can reload). */
    val changes: SharedFlow<Unit> = _changes.asSharedFlow()

    private val _saved = MutableSharedFlow<Pair<String, Boolean>>(extraBufferCapacity = 8)
    /** A like (true) or unlike made here was saved: the song and whether it's liked (for your other devices). */
    val saved: SharedFlow<Pair<String, Boolean>> = _saved.asSharedFlow()

    private val _errors = MutableSharedFlow<AppError>(extraBufferCapacity = 4)
    val errors: SharedFlow<AppError> = _errors.asSharedFlow()

    private var loadJob: Job? = null

    /** The liked songs have come from the server at least once (the app may have opened offline). */
    private var loaded = false

    /** Fetches the liked songs from the server (when the app opens). Quietly keeps the old set on failure. */
    fun refresh() {
        loadJob?.cancel()
        loadJob = scope.launch {
            try {
                _ids.value = repository.likedSongs().mapTo(HashSet()) { it.id }
                loaded = true
            } catch (_: AppErrorException) {
                // Hearts show as they were; the next refresh tries again.
            }
        }
    }

    /** Fetches them if they never arrived (the app opened with no connection). */
    fun refreshIfNeeded() {
        if (!loaded && loadJob?.isActive != true) refresh()
    }

    /** The Liked Songs page just fetched the full list: the hearts follow it. */
    fun loadedFromServer(songIds: Collection<String>) {
        if (loadJob?.isActive == true) return
        _ids.value = songIds.toHashSet()
        loaded = true
    }

    fun isLiked(songId: String): Boolean = songId in _ids.value

    /** Like or unlike [songId]. Returns whether it's now liked. */
    fun toggle(songId: String): Boolean {
        val like = songId !in _ids.value
        // Any refresh still running would bring back the old answer.
        loadJob?.cancel()
        _ids.update { if (like) it + songId else it - songId }
        scope.launch {
            try {
                if (like) repository.like(songId) else repository.unlike(songId)
                _changes.emit(Unit)
                _saved.emit(songId to like)
            } catch (e: AppErrorException) {
                _ids.update { if (like) it - songId else it + songId }
                _errors.emit(e.error)
            }
        }
        return like
    }

    /**
     * Likes changed on another device (already saved on the server). [songId]: a single like or
     * unlike, shown at once; otherwise all of them are fetched again.
     */
    fun changedElsewhere(songId: String? = null, liked: Boolean = false) {
        if (songId != null) {
            _ids.update { if (liked) it + songId else it - songId }
            _changes.tryEmit(Unit)
            return
        }
        loadJob?.cancel()
        loadJob = scope.launch {
            try {
                _ids.value = repository.likedSongs().mapTo(HashSet()) { it.id }
                loaded = true
                _changes.emit(Unit)
            } catch (_: AppErrorException) {
                // Hearts show as they were; the next refresh tries again.
            }
        }
    }

    /** Forgets everything (signing out). */
    fun clear() {
        loadJob?.cancel()
        loaded = false
        _ids.value = emptySet()
    }
}
