<#
Signs a NotepadEX release, so that installed copies accept it as an update.
docs/RELEASING.md, "Signing updates", explains why and how.

  tools\sign-release.ps1 -NewKey        makes the key, once
  tools\sign-release.ps1                signs the newest release
  tools\sign-release.ps1 -Tag v0.7.0    signs that one

Run it on your own computer, never in GitHub Actions: the point of the key is
that GitHub does not have it. It needs minisign (scoop install minisign). With
GitHub's tool gh (scoop install gh) it logs in and uploads the signatures.
Files that are signed already are left alone, so it can run again when a
package was added later. It works in Windows PowerShell and PowerShell 7.
#>
param(
    [string]$Tag = '',
    [string]$Key = (Join-Path $HOME 'notepadex-update.key'),
    [switch]$NewKey,
    # The signatures are made but not uploaded.
    [switch]$NoUpload
)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

$repo = 'iairu/notepadex'
$public = [IO.Path]::ChangeExtension($Key, '.pub')
$keysFile = Join-Path $PSScriptRoot '../crates/notepadex/src/update/keys.txt'

function Stop-With([string]$text) {
    Write-Host "Stopped: $text" -ForegroundColor Red
    exit 1
}

if (-not (Get-Command minisign -ErrorAction SilentlyContinue)) {
    Stop-With 'minisign is missing. Install it with "scoop install minisign", or from https://github.com/jedisct1/minisign/releases'
}

if ($NewKey) {
    if ((Test-Path $Key) -or (Test-Path $public)) { Stop-With "$Key or its .pub file is there already. Nothing was changed." }
    # Newer versions of minisign make another kind of key unless they get
    # -E, and the older ones do not know -E.
    $old = (& minisign -v) -match '^minisign 0\.([0-9]|1[0-2])(\.|$)'
    $options = @('-G', '-p', $public, '-s', $Key)
    if (-not $old) { $options += '-E' }
    & minisign @options
    if ($LASTEXITCODE -ne 0 -or -not (Test-Path $Key) -or -not (Test-Path $public)) { Stop-With 'minisign did not make the key.' }
    $line = @(Get-Content $public)[1]
    if ($line -cnotmatch '^RW[A-Za-z0-9+/]{54}$') { Stop-With "minisign made another kind of key than NotepadEX reads: $line" }
    Write-Host ''
    Write-Host "The secret key is $Key"
    Write-Host 'Keep a copy of it and its password somewhere else, such as a password manager.'
    Write-Host 'Do not put either on GitHub. Without them, installed copies cannot be updated.'
    Write-Host ''
    Write-Host 'The public key, which goes into crates/notepadex/src/update/keys.txt:'
    Write-Host $line -ForegroundColor Green
    exit 0
}

if (-not (Test-Path $Key) -or -not (Test-Path $public)) {
    Stop-With "$Key or $public is missing. Make the key once with -NewKey, or give its place with -Key."
}
$publicKey = @(Get-Content $public)[1].Trim()
if (@(Get-Content $keysFile | ForEach-Object { $_.Trim() }) -cnotcontains $publicKey) {
    Write-Host "Note: this key is not in keys.txt, so no version of NotepadEX accepts it yet." -ForegroundColor Yellow
}

$which = if ($Tag) { "tags/$Tag" } else { 'latest' }
if (Get-Command gh -ErrorAction SilentlyContinue) {
    # Logged in, GitHub answers more often, and the signatures can be uploaded.
    # What gh writes to its error stream must not end the script (PowerShell 5).
    $ErrorActionPreference = 'Continue'
    & gh auth token --hostname github.com 2>&1 | Out-Null
    if ($LASTEXITCODE -ne 0) {
        Write-Host 'Log in to GitHub first. gh shows a code and opens the browser.'
        & gh auth login --hostname github.com --git-protocol https --web
        if ($LASTEXITCODE -ne 0) { Stop-With 'the login to GitHub did not work.' }
    }
    $json = & gh api "repos/$repo/releases/$which"
    $failed = $LASTEXITCODE -ne 0
    $ErrorActionPreference = 'Stop'
    if ($failed) { Stop-With 'GitHub did not send the release. If the login is no longer valid, run "gh auth login" and try again.' }
    $release = ($json -join "`n") | ConvertFrom-Json
} else {
    try {
        $release = Invoke-RestMethod "https://api.github.com/repos/$repo/releases/$which" -UseBasicParsing -Headers @{ 'User-Agent' = 'notepadex-sign' }
    } catch {
        Stop-With "GitHub did not send the release: $($_.Exception.Message) To log in, install GitHub's tool with `"scoop install gh`" and run this again."
    }
}
$Tag = $release.tag_name
$assets = @{}
foreach ($a in $release.assets) { $assets[$a.name] = $a }

$todo = @($release.assets | Where-Object { $_.name.EndsWith('.sha256') -and -not $assets.ContainsKey("$($_.name).minisig") })
if (-not $todo) { Write-Host "Everything in $Tag is signed already."; exit 0 }

$dir = Join-Path ([IO.Path]::GetTempPath()) "notepadex-$Tag-$([guid]::NewGuid().ToString('N').Substring(0, 8))"
New-Item -ItemType Directory $dir | Out-Null
$files = @()
foreach ($a in $todo) {
    $name = $a.name.Substring(0, $a.name.Length - '.sha256'.Length)
    if ($a.name -notmatch '^[A-Za-z0-9._+-]+$') { Stop-With "strange file name: $($a.name)" }
    $package = $assets[$name]
    if (-not $package) { Stop-With "$($a.name) belongs to no file of the release." }
    # The release workflow uploads the packages. A file from anybody else,
    # you included, was not built by it.
    foreach ($x in $a, $package) {
        if ($x.uploader.login -ne 'github-actions[bot]') { Stop-With "$($x.name) was uploaded by $($x.uploader.login), not by the release workflow." }
    }
    $file = Join-Path $dir $a.name
    Invoke-WebRequest $a.browser_download_url -OutFile $file -UseBasicParsing
    $line = [IO.File]::ReadAllText($file)
    if ($line -cnotmatch '^([0-9a-f]{64}) [ *]([^\r\n]+)\r?\n?$' -or $Matches[2] -cne $name) { Stop-With "$($a.name) is not the checksum of $name." }
    if ($package.digest -cne "sha256:$($Matches[1])") { Stop-With "$name is not the file that $($a.name) was made for." }
    $files += $file
}

Write-Host ''
Write-Host "$($release.name), published $($release.published_at)"
Write-Host "Notes: $($release.html_url)"
foreach ($f in $files) { Write-Host "  $([IO.Path]::GetFileName($f))" }
Write-Host ''
Write-Host 'Sign it only if you expected this release: every installed copy will trust it.'
if ((Read-Host "Type $Tag to sign it") -cne $Tag) { Stop-With 'nothing was signed.' }

& minisign -S -s $Key -t "NotepadEX $Tag" -m @files
if ($LASTEXITCODE -ne 0) { Stop-With 'minisign did not sign the files.' }
foreach ($f in $files) {
    & minisign -V -q -P $publicKey -m $f
    if ($LASTEXITCODE -ne 0) { Stop-With "the signature of $f is not good." }
}
$signatures = @($files | ForEach-Object { "$_.minisig" })

if ($NoUpload) { Write-Host "The signatures are in $dir"; exit 0 }
if (Get-Command gh -ErrorAction SilentlyContinue) {
    & gh release upload $Tag @signatures --repo $repo
    if ($LASTEXITCODE -eq 0) { Write-Host "$Tag is signed." -ForegroundColor Green; exit 0 }
    Write-Host 'gh could not upload them.' -ForegroundColor Yellow
}
Write-Host "Add the .minisig files in $dir to the release: drop them on its page and choose Update release."
Start-Process $dir
Start-Process "https://github.com/$repo/releases/edit/$Tag"
