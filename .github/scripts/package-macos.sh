#!/usr/bin/env bash
# Packages NotepadEX for macOS as a universal (Apple silicon + Intel)
# application, in a .dmg and a .zip, each with a .sha256 beside it. Runs on
# a Mac.
#
#   cargo build --release -p notepadex -p nex-profile --target aarch64-apple-darwin
#   cargo build --release -p notepadex -p nex-profile --target x86_64-apple-darwin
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
strip target/universal/notepadex
lipo -info target/universal/notepadex

stage="dist/$name"
rm -rf "$stage" "dist/$name.dmg" "dist/$name.zip"
mkdir -p "$stage"
NEX_BINARY="$root/target/universal/notepadex" packaging/macos/make-app.sh "$stage/NotepadEX.app"
# The names of its functions, for the reports of freezes: in files of their
# own, because a signed program has to end where it ends. Without them a
# report has only addresses.
case "$(uname -m)" in arm64) mac=aarch64 ;; *) mac=x86_64 ;; esac
for arch in aarch64 x86_64; do
  "target/$mac-apple-darwin/release/nex-names" \
    "target/$arch-apple-darwin/release/notepadex" \
    --file "$stage/NotepadEX.app/Contents/Resources/names-$arch" ||
    echo "::warning::On $arch the reports of freezes will not say where the program hung."
done
# An ad-hoc signature, so Apple silicon runs the universal binary.
codesign --force --deep --sign - "$stage/NotepadEX.app"

# Each icon must open in Apple's own reader: iconutil refuses a broken one.
for icns in "$stage/NotepadEX.app/Contents/Resources/"*.icns; do
  check="$(mktemp -d)"
  iconutil -c iconset -o "$check/x.iconset" "$icns"
  ls "$check/x.iconset"
  rm -rf "$check"
done

(cd "$stage" && ditto -c -k --keepParent NotepadEX.app "../$name.zip")
ln -s /Applications "$stage/Applications"
cp LICENSE "$stage/LICENSE.txt"
# The mounted disk shows the app icon: .VolumeIcon.icns at its root and the
# custom-icon flag on the volume, set on a writable image before it is
# compressed.
cp "$stage/NotepadEX.app/Contents/Resources/NotepadEX.icns" "$stage/.VolumeIcon.icns"
volume="NotepadEX $version"
hdiutil create -volname "$volume" -srcfolder "$stage" -ov -format UDRW "dist/$name-rw.dmg"
mount="$(mktemp -d)"
hdiutil attach "dist/$name-rw.dmg" -nobrowse -noautoopen -mountpoint "$mount"
if command -v SetFile >/dev/null; then
  SetFile -c icnC "$mount/.VolumeIcon.icns"
  SetFile -a C "$mount"
else
  # FinderInfo with kHasCustomIcon (0x0400) in its flags.
  xattr -wx com.apple.FinderInfo \
    "0000000000000000040000000000000000000000000000000000000000000000" "$mount"
fi
hdiutil detach "$mount"
hdiutil convert "dist/$name-rw.dmg" -format UDZO -ov -o "dist/$name.dmg"
rm -f "dist/$name-rw.dmg"
rm -rf "$stage"

(
  cd dist
  shasum -a 256 "$name.dmg" > "$name.dmg.sha256"
  shasum -a 256 "$name.zip" > "$name.zip.sha256"
)
ls -l dist
