<#
.SYNOPSIS
  Writes the winget manifests (version, installer, en-US locale) for one
  NotepadEX release, in the layout of microsoft/winget-pkgs.

.EXAMPLE
  ./New-WingetManifests.ps1 -Version 0.6.8 -MsiPath NotepadEX-0.6.8-windows-x64.msi -OutDir out

  Writes out/manifests/i/iairu/notepadex/0.6.8/*.yaml. The sha256 is computed
  from the .msi, and the product and upgrade codes are read from it (on
  Windows; elsewhere pass -ProductCode and -UpgradeCode).
#>
param(
  [Parameter(Mandatory)] [string] $Version,
  [Parameter(Mandatory)] [string] $MsiPath,
  [Parameter(Mandatory)] [string] $OutDir,
  [string] $ReleaseDate = (Get-Date -Format 'yyyy-MM-dd'),
  [string] $Repository = 'iairu/notepadex',
  [string] $ProductCode,
  [string] $UpgradeCode
)

$ErrorActionPreference = 'Stop'
$Version = $Version.TrimStart('v')
$id = 'iairu.notepadex'
$schema = '1.10.0'

function Get-MsiProperty([string] $Path, [string] $Name) {
  $installer = New-Object -ComObject WindowsInstaller.Installer
  $db = $installer.GetType().InvokeMember('OpenDatabase', 'InvokeMethod', $null, $installer, @((Resolve-Path $Path).Path, 0))
  $view = $db.GetType().InvokeMember('OpenView', 'InvokeMethod', $null, $db, @("SELECT Value FROM Property WHERE Property = '$Name'"))
  $view.GetType().InvokeMember('Execute', 'InvokeMethod', $null, $view, $null) | Out-Null
  $record = $view.GetType().InvokeMember('Fetch', 'InvokeMethod', $null, $view, $null)
  $value = $record.GetType().InvokeMember('StringData', 'GetProperty', $null, $record, 1)
  $view.GetType().InvokeMember('Close', 'InvokeMethod', $null, $view, $null) | Out-Null
  [System.Runtime.InteropServices.Marshal]::ReleaseComObject($installer) | Out-Null
  return $value
}

if (-not $ProductCode) { $ProductCode = Get-MsiProperty $MsiPath 'ProductCode' }
if (-not $UpgradeCode) { $UpgradeCode = Get-MsiProperty $MsiPath 'UpgradeCode' }
$sha256 = (Get-FileHash -Algorithm SHA256 $MsiPath).Hash.ToUpperInvariant()
$tag = "v$Version"
$msiUrl = "https://github.com/$Repository/releases/download/$tag/$(Split-Path $MsiPath -Leaf)"

$dir = Join-Path $OutDir "manifests/i/iairu/notepadex/$Version"
New-Item -ItemType Directory -Force -Path $dir | Out-Null

$versionYaml = @"
# yaml-language-server: `$schema=https://aka.ms/winget-manifest.version.$schema.schema.json

PackageIdentifier: $id
PackageVersion: $Version
DefaultLocale: en-US
ManifestType: version
ManifestVersion: $schema
"@

$installerYaml = @"
# yaml-language-server: `$schema=https://aka.ms/winget-manifest.installer.$schema.schema.json

PackageIdentifier: $id
PackageVersion: $Version
MinimumOSVersion: 10.0.17763.0
InstallerType: wix
Scope: machine
InstallModes:
- interactive
- silent
- silentWithProgress
InstallerSwitches:
  # NotepadEX then leaves its updates to winget.
  Custom: NEX_INSTALLED_BY=winget
UpgradeBehavior: install
ReleaseDate: $ReleaseDate
Installers:
- Architecture: x64
  InstallerUrl: $msiUrl
  InstallerSha256: $sha256
  ProductCode: '$ProductCode'
  AppsAndFeaturesEntries:
  - DisplayName: NotepadEX
    Publisher: NotepadEX
    DisplayVersion: $Version
    ProductCode: '$ProductCode'
    UpgradeCode: '$UpgradeCode'
ManifestType: installer
ManifestVersion: $schema
"@

$localeYaml = @"
# yaml-language-server: `$schema=https://aka.ms/winget-manifest.defaultLocale.$schema.schema.json

PackageIdentifier: $id
PackageVersion: $Version
PackageLocale: en-US
Publisher: NotepadEX
PublisherUrl: https://www.notepadex.com
PublisherSupportUrl: https://github.com/$Repository/issues
Author: iairu
PackageName: NotepadEX
PackageUrl: https://github.com/$Repository
License: GPL-3.0-or-later
LicenseUrl: https://github.com/$Repository/blob/main/LICENSE
Copyright: Copyright (C) NotepadEX contributors
ShortDescription: A Notepad++ alternative rebuilt in Rust, made to be extended.
Description: |-
  NotepadEX is a fast, native, open-source source code editor with the familiar menus, dialogs and shortcuts of Notepad++.
  It adds tree-sitter syntax highlighting, language servers (LSP), Zed extensions, a command palette, a terminal, git integration, Markdown preview and a built-in MCP server.
Moniker: notepadex
Tags:
- code-editor
- editor
- lsp
- notepad
- notepad-plus-plus
- rust
- syntax-highlighting
- text-editor
- tree-sitter
ReleaseNotesUrl: https://github.com/$Repository/releases/tag/$tag
ManifestType: defaultLocale
ManifestVersion: $schema
"@

$utf8 = New-Object System.Text.UTF8Encoding $false
foreach ($file in @(
    @("$id.yaml", $versionYaml),
    @("$id.installer.yaml", $installerYaml),
    @("$id.locale.en-US.yaml", $localeYaml))) {
  [System.IO.File]::WriteAllText((Join-Path $dir $file[0]), ($file[1] -replace "`r`n", "`n") + "`n", $utf8)
}
Write-Output $dir
