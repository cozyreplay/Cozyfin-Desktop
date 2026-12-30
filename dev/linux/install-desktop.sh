#!/usr/bin/env bash
# Install the launcher entry and icon for this checkout's build into the
# user's data directory.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
data="${XDG_DATA_HOME:-$HOME/.local/share}"
id="io.github.cozyreplay.CozyfinDesktop"

install -Dm644 "$root/resources/linux/$id.svg" "$data/icons/hicolor/scalable/apps/$id.svg"
mkdir -p "$data/applications"
sed "s|^Exec=.*|Exec=\"$root/build/cozyfin-desktop\"|" \
    "$root/resources/linux/$id.desktop" > "$data/applications/$id.desktop"

# KDE caches the application list; other desktops watch the directory.
if command -v kbuildsycoca6 >/dev/null; then kbuildsycoca6 >/dev/null 2>&1; fi
# A running KDE shell keeps its earlier icon lookups until told otherwise. A
# changed theme directory also retires any stale icon cache.
touch "$data/icons/hicolor"
if command -v dbus-send >/dev/null; then
    dbus-send --session --type=signal /KIconLoader org.kde.KIconLoader.iconChanged int32:0
fi
echo "installed $data/applications/$id.desktop"
