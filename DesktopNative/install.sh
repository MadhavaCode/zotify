#!/bin/sh
# Builds the Rust Zotify and installs it for you (no root needed):
#   ~/.local/share/zotify-desktop/zotify-desktop          the app (one file)
#   ~/.local/bin/zotify-desktop                           starts Zotify, or shows it if it's running
#   ~/.local/share/applications/zotify-desktop.desktop    the app-menu entry
#   ~/.local/share/icons/hicolor/512x512/apps/zotify-desktop.png
#
#   ./install.sh --next   installs the test build instead, under names of its own
#                         (zotify-desktop-next: its own bus name, window class and folders),
#                         which never meets the installed Zotify.
#
# The Kotlin app's install (~/.local/share/zotify-desktop/app) is left where it is: running
# ../DesktopApp/install.sh puts it back (see rollback.sh). Both apps read the same login and
# queue files.
#
# Everything is named "zotify-desktop": the Zotify downloader (a different program) owns the
# `zotify` command and ~/.config/zotify. This script never replaces a file that neither it nor
# the Kotlin app's install.sh wrote, and never writes through a symlink.
set -eu
cd "$(dirname "$0")"

next=false
if [ "${1:-}" = "--next" ]; then
    next=true
fi

if $next; then
    name=zotify-desktop-next
    bus=org.mpris.MediaPlayer2.zotify_next
    class=zotify-next
    title="Zotify (next)"
    features=""
else
    name=zotify-desktop
    bus=org.mpris.MediaPlayer2.zotify
    class=zotify
    title=Zotify
    features="--no-default-features"
fi
marker="written by Zotify's DesktopNative/install.sh"
# The Kotlin app's install.sh replaces only files carrying its own marker: these carry it too,
# so it can always put the Kotlin app back.
kotlin_marker="written by Zotify's DesktopApp/install.sh"
data="${XDG_DATA_HOME:-$HOME/.local/share}"
bin="$HOME/.local/bin"
home="$data/$name"
binary="$home/$name"
launcher="$bin/$name"
entry="$data/applications/$name.desktop"
icon="$data/icons/hicolor/512x512/apps/$name.png"

# Only ours to replace: missing, or a regular file one of Zotify's scripts wrote.
check_ours() {
    if [ -L "$1" ]; then
        echo "Stopping: $1 is a symlink, not Zotify's. Nothing was changed." >&2
        exit 1
    fi
    if [ -e "$1" ] && ! grep -q -e "$marker" -e "$kotlin_marker" "$1" 2>/dev/null; then
        echo "Stopping: $1 exists and wasn't written by Zotify. Nothing was changed." >&2
        exit 1
    fi
}
check_ours "$launcher"
check_ours "$entry"
if [ -e "$icon" ] && ! cmp -s assets/icon.png "$icon" && [ ! -e "$home/.icon-installed" ]; then
    echo "Stopping: $icon exists and isn't Zotify's. Nothing was changed." >&2
    exit 1
fi
if [ -e "$home" ] && [ ! -e "$home/.installed-by-zotify" ]; then
    echo "Stopping: $home exists and isn't Zotify's. Nothing was changed." >&2
    exit 1
fi
if [ -L "$binary" ]; then
    echo "Stopping: $binary is a symlink, not Zotify's. Nothing was changed." >&2
    exit 1
fi

# shellcheck disable=SC2086
cargo build --release -p zotify-desktop $features

# A running Zotify (Kotlin or Rust) holds the bus name, the link port and the queue files:
# close it before the new one can start.
if busctl --user status "$bus" >/dev/null 2>&1; then
    echo "Closing the running Zotify…"
    busctl --user call "$bus" /org/mpris/MediaPlayer2 org.mpris.MediaPlayer2 Quit >/dev/null 2>&1 || true
    tries=0
    while busctl --user status "$bus" >/dev/null 2>&1 && [ "$tries" -lt 50 ]; do
        sleep 0.2
        tries=$((tries + 1))
    done
    if busctl --user status "$bus" >/dev/null 2>&1; then
        echo "Stopping: the running Zotify didn't quit. Nothing was installed." >&2
        exit 1
    fi
fi

mkdir -p "$home" "$bin" "$data/applications" "$(dirname "$icon")"
touch "$home/.installed-by-zotify"
cp target/release/zotify-desktop "$binary.new"
mv -f "$binary.new" "$binary"

rm -f "$launcher"
cat > "$launcher" <<EOF
#!/bin/sh
# $title: shows the window if it's already running (the app itself checks, in milliseconds),
# otherwise starts it.
# $marker
# ($kotlin_marker: the Kotlin app's install.sh may replace this file)
exec "$binary" "\$@"
EOF
chmod +x "$launcher"

rm -f "$icon"
cp assets/icon.png "$icon"
touch "$home/.icon-installed"

rm -f "$entry"
cat > "$entry" <<EOF
[Desktop Entry]
# $marker
# ($kotlin_marker: the Kotlin app's install.sh may replace this file)
Type=Application
Name=$title
GenericName=Music Player
Comment=Your music, streamed from home
Exec=$launcher
Icon=$name
Terminal=false
Categories=AudioVideo;Audio;Player;
StartupWMClass=$class
EOF

echo "Installed. Start it from your app launcher, or run: $name"
