# Zotify for Linux (native)

The desktop side of Zotify, rewritten in Rust: the same look, motion and features as the
Compose Desktop app in [`../DesktopApp`](../DesktopApp), and the same shared playback with the
phone, in a single small binary with no Java runtime. It starts in a fraction of a second, sits
at 0 % CPU when paused, and plays music in the background with a few MB of memory.

Measured on a laptop whose CPU was held at 1.5 GHz (`tools/measure.sh`, and the tour's `frames`
command for animation cost).

## Highlights

| | |
|---|---|
| 🖥️ **Same app** | Sidebar, Home shelves and search, Library (playlists, artists, albums, genres), album/artist/playlist pages, the Now playing + Up next panel, the player bar, right-click menus, dialogs, the keys (Space, Ctrl+F, F5, Esc / Alt+← / mouse back, Ctrl+Q). Desktop touches: no on-screen back button (the sidebar takes you home), a playlist's menu beside Shuffle. |
| 🔁 **Shared playback** | Speaks the phone's protocol byte for byte (direct link + server notes): the phone can't tell it from the Kotlin app. |
| 🎵 **Its own audio player** | Songs (Opus in Ogg and MP3) are fetched into a nameless file, decoded with the system's libopus or libmpg123 and sent straight to the sound server over its own socket (PulseAudio's protocol, which PipeWire speaks), all on one thread that wakes about twice a second while playing. Gapless to the sample, seeks land on the exact sample, and a volume change reaches what's already queued within a few hundredths of a second. libmpv takes over only for a file it can't play. |
| 🔊 **Its own volume** | A small slider at the right of the player bar, drawn like the seek line: Zotify gets quieter or louder without touching the system's volume. Click or drag it, use the wheel over it, or click the speaker to mute (turning it all the way down mutes too, and unmuting brings back the level from before). Kept for next time; each device has its own. |
| 🎛️ **Media keys** | MPRIS over D-Bus: `playerctl`, media keys and desktop media widgets control it, with cover art; its Volume is Zotify's own slider. |
| 📥 **In the tray** | With the window closed, Zotify keeps playing and sits in the desktop's tray with the other apps running in the background (a StatusNotifierItem: Quickshell, Waybar, KDE…). A click opens the window, a middle click plays or pauses. It costs nothing while idle: it shares the media controls' D-Bus connection, with no timer. |
| ⚡ **Opens ready** | The window appears whole: Home's shelves, covers, accent glow and song count are already in place (kept from the last session, refreshed from the server a moment later; rows that changed glide). Covers load half a screen ahead of the scroll. |
| ✨ **Motion** | Springs and short tweens on every click, all on interaction only: hover lights, cover tiles that lift, a heart that bursts a ring, skip buttons that nudge, a seek line that glides, a song row that flushes with the accent as it starts, titles that roll over on a new song. The mouse wheel glides to a stop; Home's shelves slide under a drag and carry on when let go. |
| 🎞️ **Smooth slides** | Pages and list rows are kept as images while they move (as a compositor does), so a page slide costs about 5 ms of CPU a frame at 1920×1080, well inside a 144 Hz screen's 7 ms. Switching tabs is a true cross-fade: the new page fades in over the old, so the colours blend straight across and never pass through black, and the glow over the sidebar blends with it, frame for frame. |
| 🪶 **Light** | One 14 MB file. First frame on screen ~70 ms after launch; a second launch hands over to the running one in 15 ms. With the window closed: playing takes well under 1 % of one core (nearly all of it decoding) and about 10 MB of memory; paused, the audio player rests after 10 s and Zotify sits at about 5 MB with 0 % CPU and no wake-ups at all. 36 MB open on Home. |

## How it's built

A Cargo workspace of four crates:

- **`zrt`**: a small single-thread async executor (Kotlin's `Dispatchers.Main.immediate`) with
  observable state (`StateFlow`, events). No tokio.
- **`zui`**: a Compose-like UI engine: positional ids, remembered state, effects, Row/Column/Box
  and lazy lists with Compose's measuring rules, springs and tweens, item animations, text
  fields; drawn on the CPU with tiny-skia into a winit + softbuffer window, repainting only the
  rectangles that changed. Text is Geist through cosmic-text.
- **`zotify-core`**: the Subsonic client (ureq), the play queue, saved login and queue files
  (readable by the Kotlin app too), the audio player (`playback/native`: fetch, Ogg/Opus and
  MP3 decoding with libopus/libmpg123 loaded at run time, a PulseAudio-protocol client; libmpv
  as the fallback), and shared playback (`QueueSync` + the direct link).
- **`zotify-desktop`**: the app: screens, the window, MPRIS and the tray item (zbus), Hyprland focus.

The screens are ported from the Kotlin app function by function, so the two read side by side.

## Build & install

Requirements: Rust (the toolchain in `rust-toolchain.toml`), a PulseAudio-compatible sound
server (PipeWire's `pipewire-pulse`), `opus` and `mpg123` (libopus, libmpg123; loaded only when
a song needs them), `mpv` (libmpv, for anything else), a D-Bus session. Runs natively on
Wayland (X11 works too).

Point the app at your server in `local.properties` (never committed); it prefills the login:

```properties
zotify.server=http://192.168.1.20:4533
```

Then:

```bash
./install.sh          # builds it and installs it for your user (no root)
zotify-desktop        # or open "Zotify" from your app menu
./rollback.sh         # puts the Kotlin app back in its place
```

It installs as `zotify-desktop` (`~/.local/bin/zotify-desktop`,
`~/.local/share/zotify-desktop/`), and reads and writes the same login, queue and cover files as
the Kotlin app, so you can switch between them freely. `./install.sh --next` installs a test
build under names of its own (`zotify-desktop-next`) that never meets the installed one.

## Tests

- `cargo test --workspace`: engine, core and app unit tests.
- `zotify-desktop --tour FILE --shots DIR`: drives the real UI offscreen from a command file (the
  same language as the Kotlin app's `uiTour`, so one file drives both) and saves screenshots.
- Shared playback: `../DesktopApp`'s `./gradlew syncTest` runs its 121 checks with either app on
  either side: build `cargo build --release -p zotify-core --example sync_device`, then set
  `ZOTIFY_SYNC_DEVICE` to it and `ZOTIFY_SYNCTEST_LAPTOP` / `ZOTIFY_SYNCTEST_PHONE` to `rust` or
  `kotlin`.
