#!/usr/bin/env bash
# Zips a built NotepadEX as a portable Windows package.
#
#   .github/scripts/package.sh <target triple> <version>
#
# Takes every .exe cargo built for the target, adds LICENSE and README.md,
# and writes dist/NotepadEX-<version>-<arch>.zip with a .sha256 beside it.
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
name="NotepadEX-$version-$arch"
stage="dist/$name"

rm -rf "$stage" "dist/$name.zip" "dist/$name.zip.sha256"
mkdir -p "$stage"

shopt -s nullglob
programs=("$release"/*.exe)
if [ ${#programs[@]} -eq 0 ]; then
  echo "error: no .exe in $release (does the workspace have a binary crate?)" >&2
  exit 1
fi
cp "${programs[@]}" "$stage/"
# `notepadex` for cmd, PowerShell and WSL shells (bin/ on PATH)
mkdir -p "$stage/bin"
cp installer/bin/notepadex installer/bin/notepadex.cmd "$stage/bin/"
for extra in LICENSE README.md; do
  if [ -f "$extra" ]; then cp "$extra" "$stage/"; fi
done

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
