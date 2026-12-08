#!/usr/bin/env bash
# Builds the NotepadEX .msi installer from an already built NotepadEX.
#
#   installer/build.sh <target triple> <version>
#
# Run it on Windows from the repository root, after
# "cargo build --release --target <target triple>". It needs the .NET SDK;
# WiX 5 and its extensions are installed on first use.
#
# <version> names the file: dist/NotepadEX-<version>-<arch>.msi, with a
# .sha256 beside it. Windows Installer wants three numbers, so the version
# inside the package is <version> without any pre-release suffix, or the
# version in Cargo.toml when <version> is not a number (for example "dev").
# NEX_MSI_VERSION overrides it (the tests use it to build an older package).
set -euo pipefail

target="${1:?usage: build.sh <target triple> <version>}"
version="${2:?usage: build.sh <target triple> <version>}"
wix_version=5.0.2

case "$target" in
  x86_64-*)  arch=x64 ;;
  aarch64-*) arch=arm64 ;;
  i686-*)    arch=x86 ;;
  *) echo "error: no installer architecture for $target" >&2; exit 1 ;;
esac

msi_version="${NEX_MSI_VERSION:-${version%%-*}}"
if ! [[ "$msi_version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  msi_version="$(sed -n 's/^version = "\([0-9]*\.[0-9]*\.[0-9]*\).*/\1/p' Cargo.toml | head -n 1)"
fi
if [ -z "$msi_version" ]; then
  echo "error: no version for the installer (looked at '$version' and Cargo.toml)" >&2
  exit 1
fi

bin="target/$target/release"
if [ ! -f "$bin/notepadex.exe" ]; then
  echo "error: $bin/notepadex.exe is missing; build NotepadEX first" >&2
  exit 1
fi

# WiX 5 targets .NET 6; let it run on whichever newer runtime is installed.
export DOTNET_ROLL_FORWARD=Major
export DOTNET_NOLOGO=1
export PATH="$PATH:$HOME/.dotnet/tools"
if ! wix --version 2>/dev/null | grep -q "^$wix_version"; then
  dotnet tool uninstall --global wix >/dev/null 2>&1 || true
  dotnet tool install --global wix --version "$wix_version"
fi
wix extension add --global "WixToolset.UI.wixext/$wix_version" "WixToolset.Util.wixext/$wix_version"

mkdir -p dist
work="target/installer"
mkdir -p "$work"

# The licence page shows rich text: escape the plain text and end every line
# with a paragraph break.
{
  printf '{\\rtf1\\ansi\\deff0{\\fonttbl{\\f0\\fswiss Segoe UI;}}\\f0\\fs18\n'
  tr -d '\r' < LICENSE | sed -e 's/[\\{}]/\\&/g' -e 's/$/\\par/'
  printf '}\n'
} > "$work/License.rtf"

name="NotepadEX-$version-$arch"
rm -f "dist/$name.msi" "dist/$name.msi.sha256"
wix build installer/NotepadEX.wxs \
  -arch "$arch" \
  -ext WixToolset.UI.wixext -ext WixToolset.Util.wixext \
  -culture en-US -loc installer/NotepadEX.en-us.wxl \
  -d "Version=$msi_version" -d "BinDir=$bin" -d "LicenseRtf=$work/License.rtf" \
  -b . -intermediateFolder "$work/obj" -pdbtype none \
  -o "dist/$name.msi"

( cd dist && sha256sum "$name.msi" > "$name.msi.sha256" )
echo "built dist/$name.msi (version $msi_version):"
ls -l dist
