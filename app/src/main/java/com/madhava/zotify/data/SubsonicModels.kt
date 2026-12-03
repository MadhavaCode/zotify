package com.madhava.zotify.data

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

/** Every Subsonic JSON reply is wrapped in "subsonic-response". */
@Serializable
class SubsonicEnvelope(
    @SerialName("subsonic-response") val response: SubsonicResponse,
)

@Serializable
class SubsonicResponse(
    val status: String,
    val error: SubsonicErrorDto? = null,
    val randomSongs: SongListDto? = null,
    val songsByGenre: SongListDto? = null,
    val searchResult3: SearchResult3Dto? = null,
    val playlists: PlaylistsDto? = null,
    val playlist: PlaylistDto? = null,
    val albumList2: AlbumListDto? = null,
    val album: AlbumDto? = null,
    val artists: ArtistsDto? = null,
    val artist: ArtistDto? = null,
    val genres: GenresDto? = null,
    val starred2: Starred2Dto? = null,
)

