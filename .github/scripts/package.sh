#!/usr/bin/env bash
# Zips a built NotepadEX as a portable Windows package.
#
#   .github/scripts/package.sh <target triple> <version>
#
# Takes notepadex.exe and notepadex-terminal.exe (cargo also builds the fake servers of the tests, which
# do not belong in the package), adds LICENSE and README.md,
# and writes dist/NotepadEX-<version>-windows-<arch>.zip with a .sha256 beside it.
set -euo pipefail

target="${1:?usage: package.sh <target triple> <version>}"
version="${2:?usage: package.sh <target triple> <version>}"

case "$target" in
  x86_64-*)  arch=x64 ;;
  aarch64-*) arch=arm64 ;;
  i686-*)    arch=x86 ;;
  *)         arch="$target" ;;
esac

release="target/$target/release"
name="NotepadEX-$version-windows-$arch"
stage="dist/$name"

rm -rf "$stage" "dist/$name.zip" "dist/$name.zip.sha256"
mkdir -p "$stage"

if [ ! -f "$release/notepadex.exe" ]; then
  echo "error: no notepadex.exe in $release" >&2
  exit 1
fi
# The names of its functions, for the reports of freezes. The installer takes
# the same file afterwards. Without them a report has only addresses.
"$release/nex-names.exe" "$release/notepadex.exe" ||
  echo "::warning::The reports of freezes will not say where the program hung."
cp "$release/notepadex.exe" "$stage/"
# Holds the terminals, so that they go on while notepadex.exe is replaced
cp "$release/notepadex-terminal.exe" "$stage/"
# `notepadex`, and `nex` for short, for cmd, PowerShell and WSL shells (bin/ on PATH)
mkdir -p "$stage/bin"
cp installer/bin/notepadex installer/bin/notepadex.cmd "$stage/bin/"
cp installer/bin/notepadex "$stage/bin/nex"
cp installer/bin/notepadex.cmd "$stage/bin/nex.cmd"
for extra in LICENSE README.md; do
  if [ -f "$extra" ]; then cp "$extra" "$stage/"; fi
done
cat > "$stage/PORTABLE.txt" <<TXT
NotepadEX $version, portable

Run notepadex.exe. Your settings are in %APPDATA%\\NotepadEX.

To keep them here instead, for example on a USB drive, make a folder named
notepadex-data beside notepadex.exe before the first start.
TXT

(
  cd dist
  if command -v 7z >/dev/null 2>&1; then
    7z a -tzip -bso0 "$name.zip" "$name"
  else
    zip -qr "$name.zip" "$name"
  fi
  sha256sum "$name.zip" > "$name.zip.sha256"
)
rm -rf "$stage"
echo "packaged dist/$name.zip:"
ls -l dist
