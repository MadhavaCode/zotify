<div align="center">

<img src="docs/icon.png" width="112" alt="Zotify icon" />

# Zotify

**A personal Android music player for a self-hosted Navidrome library.**
Streams straight from a home server over Tailscale, plays offline from downloads, and is
built to feel fast, physical and calm.

![Android](https://img.shields.io/badge/Android-12%2B-3DDC84?style=flat-square&logo=android&logoColor=white)
![Kotlin](https://img.shields.io/badge/Kotlin-2.5-7F52FF?style=flat-square&logo=kotlin&logoColor=white)
![Jetpack Compose](https://img.shields.io/badge/Jetpack%20Compose-Material%203-4285F4?style=flat-square&logo=jetpackcompose&logoColor=white)
![Media3](https://img.shields.io/badge/Media3-ExoPlayer-FF6F00?style=flat-square)
![Subsonic](https://img.shields.io/badge/API-OpenSubsonic-1DB954?style=flat-square)

</div>

---

## Highlights

| | |
|---|---|
| 🏠 **Home** | Search, one-tap Shuffle of the whole library, shelves for recently played, most played, recently added and random albums, then every song, paged. |
| 📚 **Library** | Playlists (with Liked Songs and Downloads pinned) and artists, with instant on-device filtering. Album, artist, playlist and genre pages. |
| 🎴 **Player card** | Grows out of the mini player and folds back into it. Big cover, seek bar, heart, download; a morph into **Up next**. |
| ↕️ **Up next** | Tap to jump, drag the handle to reorder (the row stays under your finger; push an edge and the list scrolls), swipe left to remove with Undo. |
| ⬇️ **Offline downloads** | Songs, albums, playlists and Liked Songs kept on the phone. Pauses without a connection and resumes by itself; offline playback skips what isn't downloaded. |
| 📱 **Home-screen widget** | A 4x1 now-playing card: cover, title, artist, previous / play / next, tinted with the cover's accent. A new song's cover develops as a glint sweeps the card; play and pause morph into each other. Works with the app closed. |
| 🔀 **Honest shuffle** | Cryptographic Fisher–Yates order, re-dealt every round. "Previous" retraces what you actually heard. |
| 🔁 **Shared playback** | Plays from the same queue as the [desktop app](../DesktopNative/): skips, edits and seeks show on the other device at once, play moves the music over, likes and playlists update on both (see the [main README](../README.md)). |
| 💾 **Picks up where you left off** | Queue and position restored after a restart; plays continue with random songs when a list ends. |
| 📈 **Scrobbling** | "Now playing" and play counts back to Navidrome. |
| 🎨 **Look & motion** | Dark theme in Geist, accent colour taken from the cover art, spring-based motion throughout (`ui/theme/Motion.kt`). |

## Stack

- **Kotlin** + **Jetpack Compose** (Material 3), single activity
- **Media3**: ExoPlayer in a `MediaSessionService` (notification, lock screen, Bluetooth), `SimpleCache` streaming cache, `DownloadManager` for offline
- **Retrofit** + **OkHttp** + **kotlinx.serialization** for the OpenSubsonic API
- **Coil** for cover art, **DataStore** for login and settings (password encrypted with the Android Keystore)

Kept deliberately small: no DI framework, no navigation library, no database beyond what Media3 brings.

## How it's put together

```
app/src/main/java/com/madhava/zotify/
├── AppContainer.kt        wires everything: HTTP, API, caches, downloads, player connection
├── data/                  Subsonic API + auth interceptor, models, repository, login, favorites, playlists
├── playback/              PlaybackService, PlaybackQueue (queue, history, shuffle, resume), scrobbler
├── downloads/             offline downloads over Media3's DownloadManager, covers on the phone
├── widget/                the home-screen widget (RemoteViews) and its commands
└── ui/                    MainScreen, Home, Library, collection pages, player card, theme, components
```

- Every request is signed Subsonic-style (`u`, salt `s`, `t = md5(password + salt)`); the password itself never leaves the phone.
- Audio streams as-is (no transcoding) through a capped disk cache; downloaded songs play from the phone under the same cache key.
- Only tag-based ("ID3") API calls are used, so artists and albums are clean however the files are stored.

## Build & install

Requirements: JDK 21 (Gradle finds it among your installed JDKs), the Android SDK, and a phone
with USB debugging.

Point the app at your server in `local.properties` (it's never committed):

```properties
zotify.server=http://192.168.1.20:4533
```

That address prefills the login screen, and it's the only one the app may reach over plain HTTP
(the network security config is generated from it at build time). Leave it out and every server
needs HTTPS. Plain HTTP is fine over Tailscale or a home network, where the link is already private.

```bash
./gradlew assembleRelease
adb install -r app/build/outputs/apk/release/app-release.apk
```

The release build is optimized and signed with the debug key, so it installs over earlier builds
and keeps the login and queue. Sign in with your Navidrome username and password; the password is
stored encrypted on the phone and never sent (requests carry a salted token instead).

## Notes

Personal project, not published on the Play Store. Geist font © Vercel, under the SIL Open Font
License (`third_party/Geist-OFL.txt`).
