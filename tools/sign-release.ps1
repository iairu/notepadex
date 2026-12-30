<#
Signs a NotepadEX release, so that installed copies accept it as an update.
docs/RELEASING.md, "Signing updates", explains why and how.

  tools\sign-release.ps1 -NewKey        makes the key, once
  tools\sign-release.ps1                signs the newest release
  tools\sign-release.ps1 -Tag v0.7.0    signs that one
  tools\sign-release.ps1 -Rebuild       builds the Linux packages again first,
                                        in Docker, and compares them

Run it on your own computer, never in GitHub Actions: the point of the key is
that GitHub does not have it. It needs minisign (scoop install minisign), git
and GitHub's tool gh (scoop install gh), with which it logs in, checks what the
release was built from and uploads the signatures.
Files that are signed already are left alone, so it can run again when a
package was added later. It works in Windows PowerShell and PowerShell 7.
#>
param(
    [string]$Tag = '',
    [string]$Key = (Join-Path $HOME 'notepadex-update.key'),
    [switch]$NewKey,
    # The signatures are made but not uploaded.
    [switch]$NoUpload,
    # Builds the Linux packages again and signs only when they are the same.
    [switch]$Rebuild,
    # Signs a release without knowing what it was built from: one from before
    # GitHub signed that.
    [switch]$WithoutProof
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
$digests = [ordered]@{}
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
    $digests[$name] = "$($Matches[1])"
}

# Runs git or gh. What they write to their error stream must not end the
# script (PowerShell 5), so whoever calls this looks at $LASTEXITCODE.
function Invoke-Tool([string]$tool, [string[]]$arguments) {
    $ErrorActionPreference = 'Continue'
    & $tool @arguments 2>$null
}

# What GitHub signed about a file: which workflow made it, and what the
# workflow says about it. gh checks the signature.
function Get-Proofs([string]$file, [string]$type) {
    $fields = '[.[].verificationResult | {by: .signature.certificate, files: .statement.subject, says: .statement.predicate}]'
    $json = Invoke-Tool gh @('attestation', 'verify', $file, '--repo', $repo, '--predicate-type', $type,
        '--deny-self-hosted-runners', '--limit', '100', '--format', 'json', '--jq', $fields)
    if ($LASTEXITCODE -ne 0) { return @() }
    # (PowerShell 5 gives a list as one object)
    return @(($json -join "`n") | ConvertFrom-Json | ForEach-Object { $_ })
}

function Get-Commit([string]$ref) {
    Invoke-Tool git @('-C', $root, 'fetch', '--quiet', '--no-tags', "https://github.com/$repo", $ref) | Out-Null
    if ($LASTEXITCODE -ne 0) { return '' }
    return "$(Invoke-Tool git @('-C', $root, 'rev-parse', 'FETCH_HEAD^{commit}'))"
}

function Get-Changes([string]$from, [string]$to, [string[]]$of) {
    $changes = @(Invoke-Tool git (@('-C', $root, 'diff', '--name-only', $from, $to, '--') + $of))
    if ($LASTEXITCODE -ne 0) { Stop-With "git could not compare $from with $to." }
    return $changes
}

# Checks that this repository's own workflows built every file, from the code
# of the tag, and shows what changed in how it is built.
if ($WithoutProof) {
    if ($Rebuild) { Stop-With '-Rebuild needs what -WithoutProof leaves out.' }
    Write-Host "Note: nothing shows what $Tag was built from." -ForegroundColor Yellow
} else {
    foreach ($tool in 'gh', 'git') {
        if (-not (Get-Command $tool -ErrorAction SilentlyContinue)) { Stop-With "$tool is missing, which checks what the release was built from. Install it with `"scoop install $tool`"." }
    }
    $root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
    $commit = Get-Commit "refs/tags/$Tag"
    if (-not $commit) { Stop-With "git did not get $Tag from GitHub." }
    $tree = "$(Invoke-Tool git @('-C', $root, 'rev-parse', "$commit^{tree}"))"

    # GitHub signs the files of a run together. So the small lists of parts
    # are downloaded, and not every package.
    $made = @()
    $says = @()
    foreach ($a in @($release.assets | Where-Object { $_.name.EndsWith('.sbom.json') })) {
        if ($a.name -notmatch '^[A-Za-z0-9._+-]+$') { Stop-With "strange file name: $($a.name)" }
        $file = Join-Path $dir $a.name
        Invoke-WebRequest $a.browser_download_url -OutFile $file -UseBasicParsing
        $made += Get-Proofs $file 'https://slsa.dev/provenance/v1'
        $says += Get-Proofs $file 'https://www.notepadex.com/attestation/build/v1'
    }
    $build = $null
    $runs = @{}
    foreach ($name in $digests.Keys) {
        $isIt = { @($_.files | Where-Object { $_.name -ceq $name -and $_.digest.sha256 -ceq $digests[$name] }).Count -gt 0 }
        $by = @($made | Where-Object $isIt | ForEach-Object { $_.by } | Where-Object {
            $_.sourceRepositoryURI -ceq "https://github.com/$repo" -and
            $_.buildSignerURI -cmatch "^https://github\.com/$([regex]::Escape($repo))/\.github/workflows/(ci|release|macos)\.yml@refs/" })
        if (-not $by) { Stop-With "GitHub does not say that a workflow of $repo built $name. For a release from before it did, use -WithoutProof." }
        # the statement about the code, from the same run
        $right = @($says | Where-Object $isIt | Where-Object { $_.says.tree -ceq $tree } | Where-Object { @($by | ForEach-Object { $_.runInvocationURI }) -ccontains $_.by.runInvocationURI })
        if (-not $right) { Stop-With "$name was not built from the code of $Tag." }
        $runs[$right[0].by.runInvocationURI] = $right[0].by
        if ($right[0].says.systems.'linux-x64' -and $name -clike '*-linux-x64.tar.gz') { $build = $right[0].says }
    }
    Write-Host ''
    Write-Host "Every file was built by the workflows of $repo from the code of $Tag, $($commit.Substring(0, 12)):"
    foreach ($run in $runs.Values) {
        $workflow = $run.buildSignerURI -replace '^.*/workflows/', ''
        Write-Host "  $workflow, $($run.runInvocationURI)"
        # The workflow says what the code was, so the workflow has to be ours
        # too. A release runs the one of develop, which can be newer.
        $its = Get-Commit $run.buildSignerDigest
        if (-not $its -and $run.runInvocationURI -cmatch '/actions/runs/([0-9]+)/') {
            # The merge that a pull request was tested as is deleted with it.
            # GitHub still knows which commit the pull request had.
            $its = "$(Invoke-Tool gh @('api', "repos/$repo/actions/runs/$($Matches[1])", '--jq', '.head_sha'))"
            if ($its -cnotmatch '^[0-9a-f]{40}$') { $its = '' } else { $its = Get-Commit $its }
        }
        if (-not $its) { Stop-With "the workflow ran from $($run.buildSignerDigest), which GitHub no longer has." }
        $other = @(Get-Changes $commit $its @('.github'))
        if ($other -and $workflow -clike 'ci.yml@*') { Stop-With "$workflow was not the one of ${Tag}: $($other -join ', ')" }
        if ($other) {
            Write-Host "    It ran from $($its.Substring(0, 12)), where these are not as in ${Tag}:" -ForegroundColor Yellow
            foreach ($f in $other) { Write-Host "      $f" -ForegroundColor Yellow }
            Write-Host "    https://github.com/$repo/compare/$commit...$its" -ForegroundColor Yellow
        }
    }

    # What decides how a release is built, since the one before.
    $all = @(((Invoke-Tool gh @('api', "repos/$repo/releases?per_page=50", '--jq', '[.[] | select(.draft or .prerelease | not) | {tag_name, published_at, names: [.assets[].name]}]')) -join "`n") | ConvertFrom-Json | ForEach-Object { $_ })
    $before = $all | Where-Object { ($_.names -clike '*.minisig') -and [datetime]$_.published_at -lt [datetime]$release.published_at } | Sort-Object { [datetime]$_.published_at } | Select-Object -Last 1
    $old = if ($before) { Get-Commit "refs/tags/$($before.tag_name)" }
    if ($old) {
        $changed = @(Get-Changes $old $commit @('.github', '.cargo', 'installer', 'packaging', 'supply-chain', 'Cargo.lock', ':(glob)**/build.rs', 'website/build-app.sh', 'tools/rebuild*', 'tools/sign-release.ps1', 'crates/notepadex/src/update/keys.txt'))
        if ($changed) {
            Write-Host "Since $($before.tag_name), these changed in how it is built:"
            foreach ($f in $changed) { Write-Host "  $f" }
        } else {
            Write-Host "Since $($before.tag_name), nothing changed in how it is built."
        }
        Write-Host "All changes: https://github.com/$repo/compare/$($before.tag_name)...$Tag"
    } else {
        Write-Host 'Note: no signed release before this one was found, to show what changed since.' -ForegroundColor Yellow
    }
}

if ($Rebuild) {
    if (-not $build) { Stop-With "the Linux packages of $Tag are signed already or not there, so there is nothing to build again." }
    if (-not (Get-Command docker -ErrorAction SilentlyContinue)) { Stop-With 'docker is missing, in which the packages are built: https://www.docker.com/products/docker-desktop/' }
    $again = Join-Path $dir 'rebuild'
    New-Item -ItemType Directory (Join-Path $again 'packages') | Out-Null
    foreach ($name in @($digests.Keys | Where-Object { $_ -cmatch '-linux-x64\.(tar\.gz|AppImage)$|\.deb$' })) {
        $file = Join-Path $again "packages/$name"
        Invoke-WebRequest $assets[$name].browser_download_url -OutFile $file -UseBasicParsing
        if ((Get-FileHash $file -Algorithm SHA256).Hash -ne $digests[$name]) { Stop-With "$name is not the file that was built." }
    }
    # The scripts are those of this clone, and not of the release.
    foreach ($script in 'rebuild.py', 'rebuild-linux.sh') {
        $text = [IO.File]::ReadAllText((Join-Path $PSScriptRoot $script)).Replace("`r`n", "`n")
        [IO.File]::WriteAllText((Join-Path $again $script), $text)
    }
    [IO.File]::WriteAllText((Join-Path $again 'build.json'), ($build | ConvertTo-Json -Depth 10))
    # (with the line endings that the files have on GitHub)
    & git -C $root -c core.autocrlf=false -c core.eol=lf archive --format=tar -o (Join-Path $again 'source.tar') $commit
    if ($LASTEXITCODE -ne 0) { Stop-With 'git did not pack the code.' }
    Write-Host ''
    & docker run --rm -v "${again}:/rebuild" ubuntu:22.04 bash /rebuild/rebuild-linux.sh ($Tag -replace '^v', '')
    if ($LASTEXITCODE -eq 1) { Stop-With "the Linux packages built here are not the same as those of $Tag. docs/RELEASING.md says what that can mean." }
    if ($LASTEXITCODE -ne 0) { Stop-With 'the packages could not be built again.' }
    Write-Host "The Linux packages built here are the same as those of $Tag." -ForegroundColor Green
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
