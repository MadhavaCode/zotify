# Zotify for Linux

The desktop side of Zotify: the phone app's look and motion in a desktop layout, playing from the
same Navidrome library, and sharing playback with the phone live (see the [main README](../README.md)).

## Highlights

| | |
|---|---|
| 🖥️ **Desktop layout** | Sidebar (Home, Library, your playlists), the page in the middle, a Now playing + Up next panel on the right, and a full-width player bar. |
| 📚 **Library** | Playlists, artists, albums and genres; album, artist, playlist and genre pages with extra columns when the window is wide. |
| ↕️ **Up next** | Drag to reorder, remove, jump; right-click menus everywhere instead of the phone's sheets. |
| ⌨️ **Keys** | Space play/pause, Ctrl+F search, F5 refresh, Esc / Alt+← / mouse back, Ctrl+Q quit. |
| 🎛️ **Media keys** | MPRIS: `playerctl`, media keys and desktop media widgets control it, with cover art. |
| 🔁 **Shared playback** | Follows the phone live and hands the music over with a press of play; likes and playlists update on both. |
| 🪶 **Light** | Opens in under 2 s cold (well under 1 s when it's already running), ~0 % CPU paused, a few % playing. Closing the window keeps the music going; it quits with Ctrl+Q. |

## Stack

- **Kotlin/JVM** + **Compose Multiplatform Desktop** (Material 3), with its own trimmed Java runtime and an AppCDS archive made at build time
- **libmpv** (through JNA) for audio, streaming the files as they are (no transcoding)
- **dbus-java** for MPRIS
- **Retrofit** + **OkHttp** + **kotlinx.serialization**, **Coil 3**, **DataStore**

## Build & install

Requirements: JDK 21, `mpv` (for libmpv), a D-Bus session (any normal desktop). Tested on Wayland
through XWayland; on Hyprland a second launch also brings the window to the front.

Point the app at your server in `local.properties` (never committed); it prefills the login:

```properties
zotify.server=http://192.168.1.20:4533
```

Then:

```bash
./install.sh        # builds it and installs it for your user (no root)
zotify-desktop      # or open "Zotify" from your app menu
```

Everything it installs is named `zotify-desktop` (`~/.local/bin/zotify-desktop`,
`~/.local/share/zotify-desktop/`, `~/.config/zotify-desktop/`), so it never clashes with the
unrelated Zotify downloader's `zotify` command. For development: `./gradlew run`.

The phone links to the laptop over Tailscale: the laptop listens on its Tailscale address only,
TCP port 47653.

## Tests

- `./gradlew syncTest`: shared playback, end to end, against your server (uses the desktop app's
  saved login; quit the app and close the phone app first, and note it changes the shared queue).
- `./gradlew uiTour -Ptour=<file> -Pshots=<dir>`: drives the real UI offscreen from a command
  file and saves screenshots.
