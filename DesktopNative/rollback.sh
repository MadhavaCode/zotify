#!/bin/sh
# Puts the Kotlin (JVM) Zotify back in place of the Rust one: closes the running Zotify and
# re-runs the Kotlin app's own install.sh, which rewrites the launcher and the app-menu entry.
# Your login, queue and covers are shared by both apps, so nothing else changes. The Rust
# binary stays in ~/.local/share/zotify-desktop (unused) until you run ./install.sh again.
set -eu
cd "$(dirname "$0")/../DesktopApp"
exec ./install.sh
