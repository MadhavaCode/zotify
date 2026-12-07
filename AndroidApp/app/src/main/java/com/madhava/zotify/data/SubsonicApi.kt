package com.madhava.zotify.data

import retrofit2.http.Field
import retrofit2.http.FormUrlEncoded
import retrofit2.http.GET
import retrofit2.http.POST
import retrofit2.http.Query
import retrofit2.http.Tag

/** Subsonic calls. Auth is added by [SubsonicInterceptor]. */
interface SubsonicApi {
    /** [credentials] lets the login screen test a login before it is saved. */
    @GET("ping")
    suspend fun ping(@Tag credentials: Credentials?): SubsonicEnvelope

    /** [genre] limits the pick to one genre; null means the whole library. */
    @GET("getRandomSongs")
    suspend fun getRandomSongs(
        @Query("size") size: Int,
        @Query("genre") genre: String? = null,
    ): SubsonicEnvelope

    /** With an empty [query], Navidrome returns the whole library, page by page. */
    @GET("search3")
    suspend fun search3(
        @Query("query") query: String,
        @Query("songCount") songCount: Int,
        @Query("songOffset") songOffset: Int,
        @Query("artistCount") artistCount: Int = 0,
        @Query("albumCount") albumCount: Int = 0,
    ): SubsonicEnvelope

    @GET("getPlaylists")
    suspend fun getPlaylists(): SubsonicEnvelope

    @GET("getPlaylist")
    suspend fun getPlaylist(@Query("id") id: String): SubsonicEnvelope

    /** Navidrome replies with the new playlist. */
    @GET("createPlaylist")
    suspend fun createPlaylist(
        @Query("name") name: String,
        @Query("songId") songIds: List<String>,
    ): SubsonicEnvelope

    /** Rename, add songs (by id) and/or remove songs (by position in the playlist). */
    @GET("updatePlaylist")
    suspend fun updatePlaylist(
        @Query("playlistId") playlistId: String,
        @Query("name") name: String? = null,
        @Query("songIdToAdd") songIdsToAdd: List<String> = emptyList(),
        @Query("songIndexToRemove") songIndexesToRemove: List<Int> = emptyList(),
    ): SubsonicEnvelope

    @GET("deletePlaylist")
    suspend fun deletePlaylist(@Query("id") id: String): SubsonicEnvelope

    @GET("getAlbumList2")
    suspend fun getAlbumList2(
        @Query("type") type: String,
        @Query("size") size: Int,
        @Query("offset") offset: Int,
    ): SubsonicEnvelope

    @GET("getAlbum")
    suspend fun getAlbum(@Query("id") id: String): SubsonicEnvelope

    @GET("getArtists")
    suspend fun getArtists(): SubsonicEnvelope

    @GET("getArtist")
    suspend fun getArtist(@Query("id") id: String): SubsonicEnvelope

    @GET("getGenres")
    suspend fun getGenres(): SubsonicEnvelope

    /**
     * Tells Navidrome about a play: [submission] false means "playing now", true means it
     * was listened to (counts as a play). [time] is when it started, in ms since 1970.
     */
    @GET("scrobble")
    suspend fun scrobble(
        @Query("id") id: String,
        @Query("submission") submission: Boolean,
        @Query("time") time: Long? = null,
    ): SubsonicEnvelope

    /** Adds a song to your favorites ("Liked Songs"). */
    @GET("star")
    suspend fun star(@Query("id") id: String): SubsonicEnvelope

    @GET("unstar")
    suspend fun unstar(@Query("id") id: String): SubsonicEnvelope

    /** Everything you've starred (we use the songs). */
    @GET("getStarred2")
    suspend fun getStarred2(): SubsonicEnvelope

    /** [ScanStatusDto.count]: roughly how many songs the library has. */
    @GET("getScanStatus")
    suspend fun getScanStatus(): SubsonicEnvelope

    @GET("getSongsByGenre")
    suspend fun getSongsByGenre(
        @Query("genre") genre: String,
        @Query("count") count: Int,
        @Query("offset") offset: Int,
    ): SubsonicEnvelope

    // Shared playback (see QueueSync): the queue every device of yours can pick up.

    /** The queue saved on the server: songs, which one is current, and where in it. */
    @GET("getPlayQueueByIndex")
    suspend fun getPlayQueueByIndex(): SubsonicEnvelope

    /**
     * Saves the queue on the server. Sent as a form (OpenSubsonic "formPost"), since a long
     * queue doesn't fit in a URL. [currentIndex] counts from 0; [positionMs] is in that song.
     */
    @FormUrlEncoded
    @POST("savePlayQueueByIndex")
    suspend fun savePlayQueueByIndex(
        @Field("id") ids: List<String>,
        @Field("currentIndex") currentIndex: Int,
        @Field("position") positionMs: Long,
    ): SubsonicEnvelope

    /** Your bookmarks; one of them carries the queue's extras (see QueueSync). */
    @GET("getBookmarks")
    suspend fun getBookmarks(): SubsonicEnvelope

    /** Bookmarks a song (replacing that song's bookmark). Sent as a form: [comment] can be long. */
    @FormUrlEncoded
    @POST("createBookmark")
    suspend fun createBookmark(
        @Field("id") id: String,
        @Field("position") positionMs: Long,
        @Field("comment") comment: String,
    ): SubsonicEnvelope

    @GET("deleteBookmark")
    suspend fun deleteBookmark(@Query("id") id: String): SubsonicEnvelope

    /** What every player of yours is playing right now, with its state and position. */
    @GET("getNowPlaying")
    suspend fun getNowPlaying(): SubsonicEnvelope

    /**
     * Tells the server this player's state ("starting", "playing", "paused", "stopped") and
     * position, so the other devices can see it. [ignoreScrobble]: never counts as a play
     * (the Scrobbler does that).
     */
    @GET("reportPlayback")
    suspend fun reportPlayback(
        @Query("mediaId") mediaId: String,
        @Query("positionMs") positionMs: Long,
        @Query("state") state: String,
        @Query("mediaType") mediaType: String = "song",
        @Query("ignoreScrobble") ignoreScrobble: Boolean = true,
    ): SubsonicEnvelope
}
