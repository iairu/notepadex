#!/usr/bin/env bash
# Packages a built NotepadEX for Linux: a portable .tar.gz (the program, its
# launcher entry, its icons and install.sh), an .AppImage (one file that runs
# without unpacking) and a .deb, each with a .sha256 beside it.
#
#   cargo build --release -p notepadex -p nex-profile
#   .github/scripts/package-linux.sh <version> [binary]
#
# Writes dist/NotepadEX-<version>-linux-x64.tar.gz, the same .AppImage and
# dist/notepadex_<version>_amd64.deb. Needs mksquashfs (squashfs-tools) and
# downloads the AppImage runtime once, into target/appimage.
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

# Without its symbols the program is much smaller. The names of its functions
# go behind it in a small table, for the reports of freezes. Without that a
# report has only addresses.
mkdir -p target/packaged
cp "$program" target/packaged/notepadex
strip target/packaged/notepadex
target/release/nex-names "$program" target/packaged/notepadex ||
  echo "::warning::The reports of freezes will not say where the program hung."
program=target/packaged/notepadex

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

To keep the settings here, for example on a USB drive, make a folder named
notepadex-data beside this file before the first start.

It needs GTK 3 (for the file dialogs) and an X11 or Wayland desktop, on X11
also libxkbcommon-x11 (package libxkbcommon-x11-0 on Debian and Ubuntu).
TXT
tar -C dist -czf "dist/$name.tar.gz" "$name"
rm -rf "$stage"

# ----- .AppImage -------------------------------------------------------------
# An AppImage is the runtime, a small static program that mounts what follows
# it, and a squashfs of the AppDir. The few system libraries the program loads
# (X11 or Wayland, OpenGL) come from the system, as for the other two packages.
runtime_version=20251108
runtime_sha256=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d
runtime="target/appimage/runtime-$runtime_version-x86_64"
if ! echo "$runtime_sha256  $runtime" | sha256sum --check --status 2>/dev/null; then
  mkdir -p target/appimage
  curl -fsSL --retry 5 -o "$runtime" \
    "https://github.com/AppImage/type2-runtime/releases/download/$runtime_version/runtime-x86_64"
  echo "$runtime_sha256  $runtime" | sha256sum --check --quiet
fi
app="dist/NotepadEX.AppDir"
image="dist/$name.AppImage"
rm -rf "$app" "$image"
install -Dm755 "$program" "$app/usr/bin/notepadex"
ln -s usr/bin/notepadex "$app/AppRun"
install -Dm644 packaging/linux/notepadex.desktop "$app/usr/share/applications/notepadex.desktop"
echo "X-AppImage-Version=$version" >> "$app/usr/share/applications/notepadex.desktop"
ln -s usr/share/applications/notepadex.desktop "$app/notepadex.desktop"
for size in 16 24 32 48 64 128 256 512; do
  install -Dm644 "docs/brand/png/icon-$size.png" \
    "$app/usr/share/icons/hicolor/${size}x${size}/apps/notepadex.png"
done
install -Dm644 docs/brand/logo/mark.svg "$app/usr/share/icons/hicolor/scalable/apps/notepadex.svg"
install -Dm644 LICENSE "$app/usr/share/doc/notepadex/copyright"
ln -s usr/share/icons/hicolor/256x256/apps/notepadex.png "$app/notepadex.png"
ln -s notepadex.png "$app/.DirIcon"
mksquashfs "$app" "$image.squashfs" -all-root -noappend -comp zstd -b 1M -quiet -no-progress
cat "$runtime" "$image.squashfs" > "$image"
chmod 755 "$image"
rm -rf "$app" "$image.squashfs"
# It starts: the MCP bridge needs no window and ends with its input. Unpacked
# instead of mounted, because a build machine may have no FUSE.
"$image" --appimage-extract-and-run --mcp-stdio < /dev/null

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
Depends: libgtk-3-0 | libgtk-3-0t64, libxkbcommon0, libxkbcommon-x11-0, libgl1
Installed-Size: $size_kb
Maintainer: NotepadEX <https://github.com/iairu/notepadex>
Homepage: https://github.com/iairu/notepadex
Description: Notepad++, rebuilt in Rust and made to be extended
 NotepadEX is a Rust port of the Notepad++ source code editor, with the same
 menus, dialogs and shortcuts.
CTRL
# `nex` for short. Not a file of the package: nvi has a /usr/bin/nex too, and
# dpkg would refuse to install the two together.
cat > "$pkg/DEBIAN/postinst" <<'SH'
#!/bin/sh
set -e
if [ "$1" = configure ] && [ ! -e /usr/bin/nex ] && [ ! -L /usr/bin/nex ]; then
  ln -s notepadex /usr/bin/nex
fi
SH
cat > "$pkg/DEBIAN/prerm" <<'SH'
#!/bin/sh
set -e
if [ "$1" = remove ] && [ "$(readlink /usr/bin/nex)" = notepadex ]; then
  rm -f /usr/bin/nex
fi
SH
chmod 755 "$pkg/DEBIAN/postinst" "$pkg/DEBIAN/prerm"
dpkg-deb --root-owner-group --build "$pkg" "dist/$deb.deb" >/dev/null
rm -rf "$pkg"

(
  cd dist
  sha256sum "$name.tar.gz" > "$name.tar.gz.sha256"
  sha256sum "$name.AppImage" > "$name.AppImage.sha256"
  sha256sum "$deb.deb" > "$deb.deb.sha256"
)
echo "packaged:"
ls -l dist
