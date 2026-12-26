#!/usr/bin/env bash
# Wraps a built NotepadEX in a macOS application bundle, so Finder, the
# Dock and Launchpad show the NotepadEX icon.
#
#   cargo build --release
#   packaging/macos/make-app.sh           (writes dist/NotepadEX.app)
#
# NotepadEX.icns is made from docs/brand/png/app-icon-1024.png: the sheet on
# the Void tile, as macOS icons are tiles. Remake it after a change there:
#   python3 -I packaging/macos/make-icns.py packaging/macos/NotepadEX.icns \
#     docs/brand/png/app-icon-1024.png
# (8-bit RGBA entries, as iconutil writes; palette PNGs show as noise in
# Finder's lists and copy dialog).
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
program="${NEX_BINARY:-$root/target/release/notepadex}"
app="${1:-$root/dist/NotepadEX.app}"
version="$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -n1)"

if [ ! -x "$program" ]; then
  echo "error: $program not found; run cargo build --release first" >&2
  exit 1
fi

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$program" "$app/Contents/MacOS/notepadex"
cp "$root/packaging/macos/NotepadEX.icns" "$app/Contents/Resources/"
cp "$root/packaging/macos/NotepadEX-document.icns" "$app/Contents/Resources/"
cp "$root"/packaging/macos/file-icons/*.icns "$app/Contents/Resources/"
sed "s/@VERSION@/$version/g" "$root/packaging/macos/Info.plist" > "$app/Contents/Info.plist"
printf 'APPL????' > "$app/Contents/PkgInfo"

# Finder and the Dock cache icons by bundle: a new date and a fresh
# registration make them show this icon, not one from an earlier build.
touch "$app"
lsregister=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister
if [ -x "$lsregister" ]; then "$lsregister" -f "$app" || true; fi

echo "Wrote $app"
