#!/usr/bin/env bash
# Packages a built NotepadEX for Linux: a portable .tar.gz (the program, its
# launcher entry, its icons and install.sh) and a .deb, each with a .sha256
# beside it.
#
#   cargo build --release -p notepadex
#   .github/scripts/package-linux.sh <version> [binary]
#
# Writes dist/NotepadEX-<version>-linux-x64.tar.gz and
# dist/notepadex_<version>_amd64.deb.
set -euo pipefail

version="${1:?usage: package-linux.sh <version> [binary]}"
program="${2:-target/release/notepadex}"
root="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$root"

if [ ! -x "$program" ]; then
  echo "error: $program not found; run cargo build --release first" >&2
  exit 1
fi
mkdir -p dist

# ----- portable .tar.gz -----------------------------------------------------
name="NotepadEX-$version-linux-x64"
stage="dist/$name"
rm -rf "$stage" "dist/$name.tar.gz"
mkdir -p "$stage/packaging/linux" "$stage/target/release" \
  "$stage/docs/brand/png" "$stage/docs/brand/logo"
cp "$program" "$stage/target/release/notepadex"
ln -s target/release/notepadex "$stage/notepadex"
cp packaging/linux/install.sh packaging/linux/notepadex.desktop "$stage/packaging/linux/"
cp docs/brand/png/icon-*.png "$stage/docs/brand/png/"
cp docs/brand/logo/mark.svg "$stage/docs/brand/logo/"
cp LICENSE README.md "$stage/"
cat > "$stage/INSTALL.txt" <<TXT
NotepadEX $version for Linux (x86-64)

Run it in place:      ./notepadex
Install for yourself: packaging/linux/install.sh          (into ~/.local)
Install for everyone: sudo PREFIX=/usr/local packaging/linux/install.sh

It needs GTK 3 (for the file dialogs) and an X11 or Wayland desktop.
TXT
tar -C dist -czf "dist/$name.tar.gz" "$name"
rm -rf "$stage"

# ----- .deb ------------------------------------------------------------------
deb="notepadex_${version}_amd64"
pkg="dist/$deb"
rm -rf "$pkg" "dist/$deb.deb"
install -Dm755 "$program" "$pkg/usr/bin/notepadex"
install -Dm644 packaging/linux/notepadex.desktop "$pkg/usr/share/applications/notepadex.desktop"
for size in 16 24 32 48 64 128 256 512; do
  install -Dm644 "docs/brand/png/icon-$size.png" \
    "$pkg/usr/share/icons/hicolor/${size}x${size}/apps/notepadex.png"
done
install -Dm644 docs/brand/logo/mark.svg "$pkg/usr/share/icons/hicolor/scalable/apps/notepadex.svg"
install -Dm644 LICENSE "$pkg/usr/share/doc/notepadex/copyright"
size_kb="$(du -sk "$pkg/usr" | cut -f1)"
mkdir -p "$pkg/DEBIAN"
cat > "$pkg/DEBIAN/control" <<CTRL
Package: notepadex
Version: $version
Section: editors
Priority: optional
Architecture: amd64
Depends: libgtk-3-0 | libgtk-3-0t64, libxkbcommon0, libgl1
Installed-Size: $size_kb
Maintainer: NotepadEX <https://github.com/iairu/notepadex>
Homepage: https://github.com/iairu/notepadex
Description: Notepad++, rebuilt in Rust and made to be extended
 NotepadEX is a Rust port of the Notepad++ source code editor, with the same
 menus, dialogs and shortcuts.
CTRL
dpkg-deb --root-owner-group --build "$pkg" "dist/$deb.deb" >/dev/null
rm -rf "$pkg"

(
  cd dist
  sha256sum "$name.tar.gz" > "$name.tar.gz.sha256"
  sha256sum "$deb.deb" > "$deb.deb.sha256"
)
echo "packaged:"
ls -l dist
