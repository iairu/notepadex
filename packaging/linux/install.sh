#!/usr/bin/env bash
# Installs a built NotepadEX for the current user on Linux: the program, its
# launcher entry and its icon in every size, so the menu, the dock and the
# window list show the NotepadEX logo.
#
#   cargo build --release
#   packaging/linux/install.sh            (into ~/.local)
#   PREFIX=/usr/local sudo -E packaging/linux/install.sh
#
# The launcher is named notepadex.desktop to match the app id the window
# reports (Wayland) and its WM_CLASS (X11).
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
prefix="${PREFIX:-$HOME/.local}"
program="${NEX_BINARY:-$root/target/release/notepadex}"

if [ ! -x "$program" ]; then
  echo "error: $program not found; run cargo build --release first" >&2
  exit 1
fi

install -Dm755 "$program" "$prefix/bin/notepadex"
# `nex` for short, unless another program has the name (nvi has)
if [ ! -e "$prefix/bin/nex" ] && [ ! -L "$prefix/bin/nex" ]; then
  ln -s notepadex "$prefix/bin/nex"
fi
install -Dm644 "$root/packaging/linux/notepadex.desktop" \
  "$prefix/share/applications/notepadex.desktop"
for size in 16 24 32 48 64 128 256 512; do
  install -Dm644 "$root/docs/brand/png/icon-$size.png" \
    "$prefix/share/icons/hicolor/${size}x${size}/apps/notepadex.png"
done
install -Dm644 "$root/docs/brand/logo/mark.svg" \
  "$prefix/share/icons/hicolor/scalable/apps/notepadex.svg"

command -v gtk-update-icon-cache >/dev/null 2>&1 &&
  gtk-update-icon-cache -q -t -f "$prefix/share/icons/hicolor" || true
command -v update-desktop-database >/dev/null 2>&1 &&
  update-desktop-database -q "$prefix/share/applications" || true

echo "NotepadEX installed in $prefix"
