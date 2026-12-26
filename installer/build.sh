#!/usr/bin/env bash
# Builds the NotepadEX .msi installer from an already built NotepadEX.
#
#   installer/build.sh <target triple> <version>
#   installer/build.sh --tools     only installs WiX
#
# Run it on Windows (Git Bash) from the repository root, after
# "cargo build --workspace --release --target <target triple>". It needs the
# .NET SDK and the Windows SDK (makeappx, signtool); WiX 5 and its
# extensions are installed on first use.
#
# <version> names the file: dist/NotepadEX-<version>-windows-<arch>.msi, with a
# .sha256 beside it. Windows Installer wants three numbers, so the version
# inside the package is <version> without any pre-release suffix, or the
# version in Cargo.toml when <version> is not a number (for example "dev").
# NEX_MSI_VERSION overrides it (the tests use it to build an older package).
#
# Two can be built at the same time when WiX is there already (--tools) and
# each has its own NEX_INSTALLER_WORK, the folder for what is in between
# (target/installer).
set -euo pipefail

wix_version=5.0.2

# WiX 5 targets .NET 6; let it run on whichever newer runtime is installed.
export DOTNET_ROLL_FORWARD=Major
export DOTNET_NOLOGO=1
export PATH="$PATH:$HOME/.dotnet/tools"
install_wix() {
  if ! wix --version 2>/dev/null | grep -q "^$wix_version"; then
    dotnet tool uninstall --global wix >/dev/null 2>&1 || true
    dotnet tool install --global wix --version "$wix_version"
  fi
  wix extension add --global "WixToolset.UI.wixext/$wix_version" "WixToolset.Util.wixext/$wix_version"
}
if [ "${1:-}" = --tools ]; then
  install_wix
  exit
fi

target="${1:?usage: build.sh <target triple> <version>}"
version="${2:?usage: build.sh <target triple> <version>}"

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
for file in notepadex.exe notepadex-terminal.exe notepadex_shell.dll; do
  if [ ! -f "$bin/$file" ]; then
    echo "error: $bin/$file is missing; build NotepadEX first (cargo build --workspace)" >&2
    exit 1
  fi
done

# With a folder of its own another one may be running: --tools came before.
if [ -z "${NEX_INSTALLER_WORK:-}" ]; then install_wix; fi

mkdir -p dist
work="${NEX_INSTALLER_WORK:-target/installer}"
mkdir -p "$work"

# The licence page shows rich text: escape the plain text and end every line
# with a paragraph break.
{
  printf '{\\rtf1\\ansi\\deff0{\\fonttbl{\\f0\\fswiss Segoe UI;}}\\f0\\fs18\n'
  tr -d '\r' < LICENSE | sed -e 's/[\\{}]/\\&/g' -e 's/$/\\par/'
  printf '}\n'
} > "$work/License.rtf"

# The sparse package for the Windows 11 context menu (installer/shell):
# the manifest and the logos, packed with makeappx from the Windows SDK and
# signed. It is signed with a certificate made for this build alone: its
# private key is deleted as soon as the package is signed, so nothing else
# can ever be signed with it. The .msi adds the certificate to the
# computer's Trusted People, which lets Windows accept the package, and
# removes it again on uninstall.
sdk_tool() {
  local found
  found="$(ls -d "/c/Program Files (x86)/Windows Kits/10/bin/"10.*/x64/"$1" 2>/dev/null | sort -V | tail -n 1)"
  if [ -z "$found" ]; then
    echo "error: $1 is missing; install the Windows SDK" >&2
    exit 1
  fi
  echo "$found"
}
makeappx="$(sdk_tool makeappx.exe)"
signtool="$(sdk_tool signtool.exe)"
shell="$work/shell-$arch"
rm -rf "$shell"
mkdir -p "$shell/files/Assets"
sed -e "s/@VERSION@/$msi_version.0/" -e "s/@ARCH@/$arch/" installer/shell/AppxManifest.xml > "$shell/files/AppxManifest.xml"
cp docs/brand/png/icon-256.png "$shell/files/Assets/Square150x150Logo.png"
cp docs/brand/png/icon-48.png "$shell/files/Assets/Square44x44Logo.png"
cp docs/brand/png/icon-64.png "$shell/files/Assets/StoreLogo.png"
# /nv: the program files are not in the package but in the install folder.
MSYS_NO_PATHCONV=1 "$makeappx" pack /o /nv /h SHA256 /d "$(cygpath -w "$shell/files")" /p "$(cygpath -w "$shell/NotepadEX-ContextMenu.msix")"
password="$(od -An -N24 -tx1 /dev/urandom | tr -d ' \n')"
thumbprint="$(NEX_PFX="$(cygpath -w "$shell/sign.pfx")" NEX_CER="$(cygpath -w "$shell/NotepadEX-ContextMenu.cer")" NEX_PASSWORD="$password" \
  powershell.exe -NoProfile -NonInteractive -Command '
    $ErrorActionPreference = "Stop"
    # Windows can refuse this with "Access is denied", probably while the
    # other build makes its own.
    for ($try = 1; ; $try++) {
      try {
        $cert = New-SelfSignedCertificate -Type Custom -Subject "CN=NotepadEX" -FriendlyName "NotepadEX context menu" `
          -KeyUsage DigitalSignature -CertStoreLocation Cert:\CurrentUser\My -NotAfter (Get-Date).AddYears(30) `
          -TextExtension @("2.5.29.37={text}1.3.6.1.5.5.7.3.3", "2.5.29.19={text}")
        break
      } catch {
        if ($try -ge 5) { throw }
        [Console]::Error.WriteLine("The certificate was not made, trying again: $_")
        Start-Sleep -Seconds 5
      }
    }
    try {
      $secure = ConvertTo-SecureString -String $env:NEX_PASSWORD -Force -AsPlainText
      Export-PfxCertificate -Cert $cert -FilePath $env:NEX_PFX -Password $secure | Out-Null
      Export-Certificate -Cert $cert -FilePath $env:NEX_CER | Out-Null
      $cert.Thumbprint
    } finally {
      Remove-Item -LiteralPath ("Cert:\CurrentUser\My\" + $cert.Thumbprint) -DeleteKey
    }' | tr -d '\r')"
if ! [[ "$thumbprint" =~ ^[0-9A-F]{40}$ ]]; then
  rm -f "$shell/sign.pfx"
  echo "error: could not make the signing certificate ($thumbprint)" >&2
  exit 1
fi
MSYS_NO_PATHCONV=1 "$signtool" sign /q /fd SHA256 /f "$(cygpath -w "$shell/sign.pfx")" /p "$password" "$(cygpath -w "$shell/NotepadEX-ContextMenu.msix")" \
  || { rm -f "$shell/sign.pfx"; exit 1; }
rm -f "$shell/sign.pfx"
unset password

name="NotepadEX-$version-windows-$arch"
rm -f "dist/$name.msi" "dist/$name.msi.sha256"
wix build installer/NotepadEX.wxs installer/FileTypes.wxs \
  -arch "$arch" \
  -ext WixToolset.UI.wixext -ext WixToolset.Util.wixext \
  -culture en-US -loc installer/NotepadEX.en-us.wxl \
  -d "Version=$msi_version" -d "BinDir=$bin" -d "LicenseRtf=$work/License.rtf" \
  -d "ShellDir=$shell" -d "ShellThumbprint=$thumbprint" \
  -b . -intermediateFolder "$work/obj" -pdbtype none \
  -o "dist/$name.msi"

( cd dist && sha256sum "$name.msi" > "$name.msi.sha256" )
echo "built dist/$name.msi (version $msi_version):"
ls -l dist
