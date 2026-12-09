#!/usr/bin/env bash
# Packages NotepadEX for macOS as a universal (Apple silicon + Intel)
# application, in a .dmg and a .zip, each with a .sha256 beside it. Runs on
# a Mac.
#
#   cargo build --release -p notepadex --target aarch64-apple-darwin
#   cargo build --release -p notepadex --target x86_64-apple-darwin
#   .github/scripts/package-macos.sh <version>
#
# The app is not signed or notarized: the first start needs right-click, Open.
set -euo pipefail

version="${1:?usage: package-macos.sh <version>}"
root="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$root"

name="NotepadEX-$version-macos-universal"
mkdir -p dist target/universal
lipo -create -output target/universal/notepadex \
  target/aarch64-apple-darwin/release/notepadex \
  target/x86_64-apple-darwin/release/notepadex
lipo -info target/universal/notepadex

stage="dist/$name"
rm -rf "$stage" "dist/$name.dmg" "dist/$name.zip"
mkdir -p "$stage"
NEX_BINARY="$root/target/universal/notepadex" packaging/macos/make-app.sh "$stage/NotepadEX.app"
# An ad-hoc signature, so Apple silicon runs the universal binary.
codesign --force --deep --sign - "$stage/NotepadEX.app"

(cd "$stage" && ditto -c -k --keepParent NotepadEX.app "../$name.zip")
ln -s /Applications "$stage/Applications"
cp LICENSE "$stage/LICENSE.txt"
hdiutil create -volname "NotepadEX $version" -srcfolder "$stage" -ov -format UDZO "dist/$name.dmg"
rm -rf "$stage"

(
  cd dist
  shasum -a 256 "$name.dmg" > "$name.dmg.sha256"
  shasum -a 256 "$name.zip" > "$name.zip.sha256"
)
ls -l dist
