<#
What sign-release.ps1, withdraw-release.ps1 and update-keys.ps1 share: the two
signed files that tell installed copies which keys count and which versions were
withdrawn (crates/notepadex/src/update/trust.rs). It does nothing by itself.

Both files are beside the releases, in the pre-release "update-trust", and have
blocks of a minisign signature (4 lines) and the text that was signed.
#>
$repo = 'iairu/notepadex'
$trustTag = 'update-trust'
$listName = 'withdrawn-versions.txt'
$chainName = 'key-chain.txt'
$updateSource = Join-Path $PSScriptRoot '../crates/notepadex/src/update'
$listDays = 90
$keyPattern = '^RW[A-Za-z0-9+/]{54}$'

function Stop-With([string]$text) {
    Write-Host "Stopped: $text" -ForegroundColor Red
    exit 1
}

function Assert-Minisign {
    if (-not (Get-Command minisign -ErrorAction SilentlyContinue)) {
        Stop-With 'minisign is missing. Install it with "scoop install minisign", or from https://github.com/jedisct1/minisign/releases'
    }
}

# Makes a key. It returns nothing: minisign's questions would be taken for the
# result and not be shown.
function New-MinisignKey([string]$key) {
    $public = [IO.Path]::ChangeExtension($key, '.pub')
    if ((Test-Path -LiteralPath $key) -or (Test-Path -LiteralPath $public)) { Stop-With "$key or its .pub file is there already. Nothing was changed." }
    # Newer versions of minisign make another kind of key unless they get
    # -E, and the older ones do not know -E.
    $old = (& minisign -v) -match '^minisign 0\.([0-9]|1[0-2])(\.|$)'
    $options = @('-G', '-p', $public, '-s', $key)
    if (-not $old) { $options += '-E' }
    & minisign @options
    if ($LASTEXITCODE -ne 0 -or -not (Test-Path -LiteralPath $key) -or -not (Test-Path -LiteralPath $public)) { Stop-With 'minisign did not make the key.' }
    $line = Get-PublicKey $key
    if ($line -cnotmatch $keyPattern) { Stop-With "minisign made another kind of key than NotepadEX reads: $line" }
}

# The public half of the secret key in that file.
function Get-PublicKey([string]$key) {
    $public = [IO.Path]::ChangeExtension($key, '.pub')
    if (-not (Test-Path -LiteralPath $key) -or -not (Test-Path -LiteralPath $public)) { Stop-With "$key or $public is missing. Give the place of the key with -Key." }
    return @(Get-Content -LiteralPath $public)[1].Trim()
}

function New-TempFolder([string]$name) {
    $dir = Join-Path ([IO.Path]::GetTempPath()) "notepadex-$name-$([guid]::NewGuid().ToString('N').Substring(0, 8))"
    New-Item -ItemType Directory $dir | Out-Null
    return $dir
}

# Exactly this text: no BOM, no line end added.
function Write-Exact([string]$file, [string]$text) {
    [IO.File]::WriteAllText($file, $text, (New-Object Text.UTF8Encoding $false))
}

function Get-KeyLines([string]$file) {
    return @(Get-Content -LiteralPath (Join-Path $updateSource $file) | ForEach-Object { $_.Trim() } | Where-Object { $_ -and -not $_.StartsWith('#') })
}

# The keys that count at the end of the chain.
function Get-CurrentKeys([string]$chain) {
    $last = $chain.LastIndexOf('untrusted comment:')
    if ($last -lt 0) { return @(Get-KeyLines 'keys.txt') }
    return @($chain.Substring($last) -split "`n" | Where-Object { $_.StartsWith('key ') } | ForEach-Object { $_.Substring(4) })
}

function Get-RepoChain { return [IO.File]::ReadAllText((Join-Path $updateSource $chainName)) }

# A file of the pre-release, or '' when there is none yet. Any other failure
# stops the script: a list that starts anew would forget withdrawn versions.
function Get-Published([string]$name, [string]$dir) {
    $file = Join-Path $dir "published-$name"
    try {
        Invoke-WebRequest "https://github.com/$repo/releases/download/$trustTag/$name" -OutFile $file -UseBasicParsing
    } catch {
        $status = 0
        if ($_.Exception.PSObject.Properties['Response'] -and $_.Exception.Response) { $status = [int]$_.Exception.Response.StatusCode }
        if ($status -eq 404) { return '' }
        Stop-With "GitHub did not send ${name}: $($_.Exception.Message)"
    }
    return [IO.File]::ReadAllText($file)
}

# Whether that worked.
function Publish-Trust([string]$file) {
    $place = "https://github.com/$repo/releases/tag/$trustTag"
    if (Get-Command gh -ErrorAction SilentlyContinue) {
        # what gh writes to its error stream must not end the script (PowerShell 5)
        $ErrorActionPreference = 'Continue'
        & gh api "repos/$repo/releases/tags/$trustTag" --silent 2>&1 | Out-Null
        if ($LASTEXITCODE -ne 0) {
            & gh release create $trustTag --repo $repo --target main --prerelease --title 'Update keys and withdrawn versions' --notes 'Not a version of NotepadEX. Installed copies read here which keys updates are signed with and which versions were withdrawn. See docs/RELEASING.md.' | Out-Host
        }
        & gh release upload $trustTag $file --repo $repo --clobber | Out-Host
        if ($LASTEXITCODE -eq 0) { Write-Host "$([IO.Path]::GetFileName($file)) is published: $place" -ForegroundColor Green; return $true }
    }
    Write-Host "It was not uploaded. Log in with `"gh auth login`" and run this again, or put $file into the pre-release $trustTag yourself: $place" -ForegroundColor Yellow
    return $false
}

# The version and reason of each withdrawn version, by version.
function Read-List([string]$text) {
    $found = [ordered]@{}
    foreach ($line in ($text -split "`n")) {
        if ($line -cmatch '^withdrawn (\S+) ?(.*)$') { $found[$Matches[1]] = $Matches[2].Trim() }
    }
    return $found
}

function Get-Issued([string]$text) {
    if ($text -cmatch '(?m)^issued (\S+)$') { return $Matches[1] }
    return ''
}

# Whether the signature of the one block in $text is from one of $keys.
function Test-Signed([string]$text, [string[]]$keys, [string]$dir) {
    $lines = $text -split "`n"
    if ($lines.Count -lt 6) { return $false }
    $file = Join-Path $dir 'check.txt'
    Write-Exact "$file.minisig" (($lines[0..3] -join "`n") + "`n")
    Write-Exact $file ($lines[4..($lines.Count - 1)] -join "`n")
    foreach ($k in $keys) {
        $ErrorActionPreference = 'Continue'
        & minisign -V -q -P $k -m $file 2>&1 | Out-Null
        if ($LASTEXITCODE -eq 0) { return $true }
    }
    return $false
}

# The newest list there is: the published one, or the copy that this computer
# keeps beside the key. GitHub can lose or change its own.
function Get-List([string]$key, [string]$dir) {
    $trusted = @(Get-CurrentKeys (Get-RepoChain)) + @(Get-KeyLines 'recovery.txt') + @(Get-PublicKey $key)
    $best = ''
    $published = Get-Published $listName $dir
    $copy = Get-ListCopy $key
    $kept = if (Test-Path -LiteralPath $copy) { [IO.File]::ReadAllText($copy) } else { '' }
    if ($published -and (Test-Signed $published $trusted $dir)) { $best = $published }
    elseif ($published) { Write-Host 'Note: the published list of withdrawn versions is not signed with a key that counts, and is replaced.' -ForegroundColor Yellow }
    # the times are written so that the later one is also the greater text
    if ($kept -and ([string]::CompareOrdinal((Get-Issued $kept), (Get-Issued $best)) -gt 0)) {
        Write-Host 'Note: the copy of the list on this computer is newer than the published one, and is used.' -ForegroundColor Yellow
        $best = $kept
    }
    return $best
}

function Get-ListCopy([string]$key) { return Join-Path (Split-Path -Parent ([IO.Path]::GetFullPath($key))) 'notepadex-withdrawn-versions.txt' }

# Writes the list to be signed and returns its file.
function New-List($versions, [string]$dir) {
    $now = [DateTime]::UtcNow
    $culture = [Globalization.CultureInfo]::InvariantCulture
    $time = { param($t) $t.ToString("yyyy-MM-dd'T'HH:mm:ss'Z'", $culture) }
    $lines = @('NotepadEX withdrawn versions', "issued $(& $time $now)", "expires $(& $time $now.AddDays($listDays))")
    foreach ($v in $versions.Keys) { $lines += "withdrawn $v $($versions[$v])".TrimEnd() }
    $file = Join-Path $dir 'list.txt'
    Write-Exact $file (($lines -join "`n") + "`n")
    return $file
}

# The signature of $file and then its text, as NotepadEX reads it.
function Join-Signed([string]$file) {
    $signature = ([IO.File]::ReadAllText("$file.minisig") -replace "`r", '').TrimEnd("`n")
    return "$signature`n" + [IO.File]::ReadAllText($file)
}

# Publishes the signed list, and keeps a copy beside the key. Whether that worked.
function Publish-List([string]$file, [string]$key, [string]$dir, [bool]$upload) {
    $to = Join-Path $dir $listName
    Write-Exact $to (Join-Signed $file)
    Copy-Item -LiteralPath $to (Get-ListCopy $key) -Force
    if ($upload) { return Publish-Trust $to }
    Write-Host "The signed list is $to"
    return $true
}

function Show-List($versions) {
    if ($versions.Count -eq 0) { Write-Host 'Withdrawn versions: none'; return }
    Write-Host 'Withdrawn versions:'
    foreach ($v in $versions.Keys) { Write-Host "  $v  $($versions[$v])" }
}
