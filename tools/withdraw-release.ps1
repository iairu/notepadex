<#
Tells installed copies that a release is bad: they do not install it any more,
also when they have downloaded it, and those that run it are told.
docs/RELEASING.md, "Withdraw a release", explains it.

  tools\withdraw-release.ps1 -Version 0.7.0 -Reason "It can damage files."
  tools\withdraw-release.ps1 -Version 0.7.0 -Undo
  tools\withdraw-release.ps1                          only renews the list

The list ends 90 days after it was signed. sign-release.ps1 renews it with every
release, so this is only needed without a release for that long.

Run it on your own computer, never in GitHub Actions. It needs minisign and gh,
as sign-release.ps1 does.
#>
param(
    [string]$Version = '',
    # One sentence for the users.
    [string]$Reason = '',
    [switch]$Undo,
    [string]$Key = (Join-Path $HOME 'notepadex-update.key'),
    # The list is signed but not uploaded.
    [switch]$NoUpload
)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
. (Join-Path $PSScriptRoot 'update-trust.ps1')

Assert-Minisign
$public = Get-PublicKey $Key
$Version = $Version.TrimStart('v', 'V')
$Reason = ($Reason -replace '\s+', ' ').Trim()
if ($Version -and $Version -notmatch '^\d[A-Za-z0-9.+-]*$') { Stop-With "$Version is no version." }
if ($Version -and -not $Undo -and -not $Reason) { Stop-With 'say why with -Reason "...": the users read it.' }
if ($Reason.Length -gt 200) { Stop-With 'the reason is longer than 200 characters.' }
if (-not $Version -and ($Undo -or $Reason)) { Stop-With 'say which version with -Version.' }

$dir = New-TempFolder 'list'
$versions = Read-List (Get-List $Key $dir)
if ($Undo) {
    if (-not $versions.Contains($Version)) { Stop-With "$Version is not withdrawn." }
    $versions.Remove($Version)
} elseif ($Version) { $versions[$Version] = $Reason }

Show-List $versions
$answer = if ($Version) { $Version } else { 'renew' }
if ((Read-Host "Type $answer to sign this list") -cne $answer) { Stop-With 'nothing was signed.' }
$file = New-List $versions $dir
& minisign -S -s $Key -t 'NotepadEX withdrawn versions' -m $file
if ($LASTEXITCODE -ne 0) { Stop-With 'minisign did not sign the list.' }
& minisign -V -q -P $public -m $file
if ($LASTEXITCODE -ne 0) { Stop-With 'the signature of the list is not good.' }
if (-not (Publish-List $file $Key $dir (-not $NoUpload))) { exit 1 }
