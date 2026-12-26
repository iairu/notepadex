#!/usr/bin/env bash
# Zips the built web app (website/dist/app).
#
#   .github/scripts/package-web.sh <version>
#
# Writes dist/NotepadEX-<version>-web.zip with a .sha256 beside it.
set -euo pipefail

version="${1:?usage: package-web.sh <version>}"
name="NotepadEX-$version-web"
rm -rf "dist/$name"
mkdir -p dist
cp -R website/dist/app "dist/$name"
(cd dist && zip -qr "$name.zip" "$name" && sha256sum "$name.zip" > "$name.zip.sha256" && rm -rf "$name")
