#!/bin/sh
# Install or update Blurscape for the current user.
#   curl -fsSL https://raw.githubusercontent.com/rbstxt/blurscape/main/install.sh | sh
# Pass a local blurscape-macos.tar.gz to install that instead of the latest release.
set -eu

url=https://github.com/rbstxt/blurscape/releases/latest/download/blurscape-macos.tar.gz
config=${INKSCAPE_PROFILE_DIR:-"$HOME/Library/Application Support/org.inkscape.Inkscape/config/inkscape"}
ext=$config/extensions

[ "$(uname)" = Darwin ] || { echo "Blurscape currently supports macOS only." >&2; exit 1; }

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
if [ $# -gt 0 ]; then
    cp "$1" "$tmp/blurscape.tar.gz"
else
    curl -fL --progress-bar "$url" -o "$tmp/blurscape.tar.gz"
fi
tar -xzf "$tmp/blurscape.tar.gz" -C "$tmp"

mkdir -p "$ext/locale/ja/LC_MESSAGES"
# The old Python version used the same menu entries; keep it as a backup.
if [ -f "$ext/blurscape.py" ]; then
    backup=$config/blurscape-python-backup
    mkdir -p "$backup"
    mv "$ext"/blurscape*.py "$ext"/blurscape-*.inx "$backup"/
    echo "Moved the old Python version to $backup"
fi
# Replace the binary by rename: overwriting a signed one in place gets it killed.
cp "$tmp/blurscape/blurscape" "$ext/.blurscape.new"
chmod 755 "$ext/.blurscape.new"
mv -f "$ext/.blurscape.new" "$ext/blurscape"
cp "$tmp"/blurscape/*.inx "$ext"/
cp "$tmp/blurscape/locale/ja/LC_MESSAGES/blurscape.mo" "$ext/locale/ja/LC_MESSAGES/"

echo "Installed. Restart Inkscape, then open Extensions > Blurscape."
