#!/bin/sh
# Builds Zotify and installs it for you (no root needed):
#   ~/.local/share/zotify-desktop/app        the app, with its own Java runtime
#   ~/.local/bin/zotify-desktop              starts Zotify, or shows it if it's already running
#   ~/.local/share/applications/zotify-desktop.desktop   the app-menu entry
#   ~/.local/share/icons/hicolor/512x512/apps/zotify-desktop.png
#
# Everything is named "zotify-desktop": the Zotify downloader (a different program) owns the
# `zotify` command and ~/.config/zotify. This script never replaces a file it didn't write
# (each one it writes carries the marker below) and never writes through a symlink.
set -eu
cd "$(dirname "$0")"

name=zotify-desktop
marker="written by Zotify's DesktopApp/install.sh"
data="${XDG_DATA_HOME:-$HOME/.local/share}"
bin="$HOME/.local/bin"
app="$data/$name/app"
launcher="$bin/$name"
entry="$data/applications/$name.desktop"
icon="$data/icons/hicolor/512x512/apps/$name.png"
bus=org.mpris.MediaPlayer2.zotify

# Only ours to replace: missing, or a regular file this script wrote.
check_ours() {
    if [ -L "$1" ]; then
        echo "Stopping: $1 is a symlink, not Zotify's. Nothing was changed." >&2
        exit 1
    fi
    if [ -e "$1" ] && ! grep -q "$marker" "$1" 2>/dev/null; then
        echo "Stopping: $1 exists and wasn't written by this script. Nothing was changed." >&2
        exit 1
    fi
}
check_ours "$launcher"
check_ours "$entry"
if [ -e "$icon" ] && ! cmp -s src/main/resources/icon.png "$icon" && [ ! -e "$data/$name/.icon-installed" ]; then
    echo "Stopping: $icon exists and isn't Zotify's. Nothing was changed." >&2
    exit 1
fi
if [ -e "$data/$name" ] && [ ! -e "$data/$name/.installed-by-zotify" ]; then
    echo "Stopping: $data/$name exists and isn't Zotify's. Nothing was changed." >&2
    exit 1
fi

./gradlew createReleaseDistributable -q

# A running Zotify reads its files from the install folder: close it before replacing them.
if busctl --user status "$bus" >/dev/null 2>&1; then
    echo "Closing the running Zotify…"
    busctl --user call "$bus" /org/mpris/MediaPlayer2 org.mpris.MediaPlayer2 Quit >/dev/null 2>&1 || true
    tries=0
    while busctl --user status "$bus" >/dev/null 2>&1 && [ "$tries" -lt 50 ]; do
        sleep 0.2
        tries=$((tries + 1))
    done
fi

mkdir -p "$data/$name" "$bin" "$data/applications" "$(dirname "$icon")"
touch "$data/$name/.installed-by-zotify"
rm -rf "$app.new"
cp -r "build/compose/binaries/main-release/app/$name" "$app.new"
rm -rf "$app"
mv "$app.new" "$app"

rm -f "$launcher"
cat > "$launcher" <<EOF
#!/bin/sh
# Zotify desktop: shows the window if it's already running (no second copy starts), otherwise starts it.
# $marker
busctl --user call $bus /org/mpris/MediaPlayer2 org.mpris.MediaPlayer2 Raise >/dev/null 2>&1 && exit 0
# Fewer malloc pools: Java's many threads otherwise each grow their own (tens of MB unused).
export MALLOC_ARENA_MAX=2
exec "$app/bin/$name" "\$@"
EOF
chmod +x "$launcher"

rm -f "$icon"
cp src/main/resources/icon.png "$icon"
touch "$data/$name/.icon-installed"

rm -f "$entry"
cat > "$entry" <<EOF
[Desktop Entry]
# $marker
Type=Application
Name=Zotify
GenericName=Music Player
Comment=Your music, streamed from home
Exec=$launcher
Icon=$name
Terminal=false
Categories=AudioVideo;Audio;Player;
StartupWMClass=zotify
EOF

echo "Installed. Start it from your app launcher, or run: $name"
