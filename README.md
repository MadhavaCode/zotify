<div align="center">

<img src="AndroidApp/docs/icon.png" width="112" alt="Zotify icon" />

# Zotify

**A personal music player for a self-hosted Navidrome library, on Android and Linux.**
Streams straight from a home server over Tailscale, plays offline from downloads, and carries
what you're listening to between your phone and your laptop as you go.

![Android](https://img.shields.io/badge/Android-12%2B-3DDC84?style=flat-square&logo=android&logoColor=white)
![Linux](https://img.shields.io/badge/Linux-desktop-FCC624?style=flat-square&logo=linux&logoColor=black)
![Kotlin](https://img.shields.io/badge/Kotlin-2.5-7F52FF?style=flat-square&logo=kotlin&logoColor=white)
![Rust](https://img.shields.io/badge/Rust-desktop-B7410E?style=flat-square&logo=rust&logoColor=white)
![Compose](https://img.shields.io/badge/Compose-Material%203-4285F4?style=flat-square&logo=jetpackcompose&logoColor=white)
![Subsonic](https://img.shields.io/badge/API-OpenSubsonic-1DB954?style=flat-square)

</div>

---

## The apps

| | |
|---|---|
| 📱 **[AndroidApp/](AndroidApp/)** | The phone app: Jetpack Compose + Media3. Home shelves, library, player card with Up next, offline downloads, a home-screen widget. See its [README](AndroidApp/README.md). |
| 💻 **[DesktopNative/](DesktopNative/)** | The laptop app, in Rust: the same look in a desktop layout, drawn by a small Compose-like engine, with its own audio player (Opus and MP3, straight to the sound server; libmpv as fallback), media keys over MPRIS and a tray icon while it plays in the background. One small binary, no runtime. See its [README](DesktopNative/README.md). |

The desktop app started as a port of the phone's code, with the same names, so the two are easy
to compare side by side.

## Shared playback

Both apps play from the same queue. Skip, reorder, seek or shuffle on either one and the other
shows it at once; press play on the other and the music moves there, picking up at the same
second. Likes and playlist changes show up on the other device straight away too.

- **Direct link**: while the phone app is open or playing, it connects to the laptop over
  Tailscale (TCP port 47653). Only devices that know your Navidrome login can connect: each side
  proves it with an HMAC challenge.
- **Through the server**: the queue is also kept in Navidrome (its play queue, plus a small note in
  a bookmark), so a device that starts up, or can't reach the other one, catches up from there.
- The device that isn't playing follows the one that is: same song, same position, and its
  next / previous / Up next edits happen on the playing device.

The phone's side is Kotlin and the laptop's is Rust; they speak the same messages and notes.

## Notes

Personal project, not published anywhere. Geist font © Vercel, under the SIL Open Font License
(`AndroidApp/third_party/Geist-OFL.txt`).
