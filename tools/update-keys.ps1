<#
Makes the recovery key, and changes the keys that updates may be signed with.
docs/RELEASING.md, "The recovery key" and "Replace the key", explains it.

  tools\update-keys.ps1 -NewRecoveryKey -Key E:\notepadex-recovery.key
      makes the recovery key, once, on a USB stick for example

  tools\update-keys.ps1 -Add RW...
  tools\update-keys.ps1 -Remove RW...
      also trusts a new key, or no longer an old one. It is signed with the
      update key (-Key gives its place)

  tools\update-keys.ps1 -Recover -Add RW... -Key E:\notepadex-recovery.key
      when the update key is lost or stolen: from now on only the key after
      -Add counts. It is signed with the recovery key

Run it on your own computer, never in GitHub Actions. It needs minisign and, to
upload the change, gh, as sign-release.ps1 does.
#>
param(
    [switch]$NewRecoveryKey,
    [switch]$Recover,
    [string]$Add = '',
    [string]$Remove = '',
    [string]$Key = (Join-Path $HOME 'notepadex-update.key'),
    # The change is signed but not uploaded.
    [switch]$NoUpload
)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
. (Join-Path $PSScriptRoot 'update-trust.ps1')

Assert-Minisign
if ($NewRecoveryKey) {
    if (-not $PSBoundParameters.ContainsKey('Key')) { Stop-With 'say where to put it, for example -Key E:\notepadex-recovery.key on a USB stick.' }
    $full = [IO.Path]::GetFullPath($Key)
    $clone = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
    if ($full.StartsWith($clone, [StringComparison]::OrdinalIgnoreCase)) { Stop-With 'that is in the folder of the source code. Choose a place outside it.' }
    New-MinisignKey $full
    $line = Get-PublicKey $full
    Write-Host ''
    Write-Host "The secret recovery key is $full"
    Write-Host 'Take the USB stick out and keep it in a safe place, not beside the update key. Keep its password in another place, and a second copy of both.'
    Write-Host 'Never put either on GitHub or into a chat.'
    Write-Host ''
    Write-Host 'The public half, which is no secret and goes into crates/notepadex/src/update/recovery.txt:'
    Write-Host $line -ForegroundColor Green
    exit 0
}

if ($Recover -and -not $Add) { Stop-With 'say with -Add which key counts from now on.' }
if (-not $Add -and -not $Remove) { Stop-With 'say what to change with -Add or -Remove.' }
foreach ($k in $Add, $Remove) {
    if ($k -and $k -cnotmatch $keyPattern) { Stop-With "$k is no public key. It is the line that begins with RW in the .pub file." }
}
$public = Get-PublicKey $Key
$dir = New-TempFolder 'keys'
$file = Join-Path $updateSource $chainName
$chain = Get-RepoChain
$published = Get-Published $chainName $dir
if ($published.StartsWith($chain, [StringComparison]::Ordinal)) { $chain = $published }
elseif (-not $chain.StartsWith($published, [StringComparison]::Ordinal)) {
    if (-not $Recover) { Stop-With 'the published chain of keys is not the one in this folder. Run "git pull" first. If it stays so, somebody else may have made it: see docs/RELEASING.md, "Replace the key".' }
    Write-Host 'Note: the published chain of keys is not the one in this folder, and is replaced by it.' -ForegroundColor Yellow
}

$before = @(Get-CurrentKeys $chain)
if ($Recover) {
    if (@(Get-KeyLines 'recovery.txt') -cnotcontains $public) { Stop-With 'that is not the recovery key in recovery.txt.' }
    $after = @($Add)
} else {
    if ($before -cnotcontains $public) { Stop-With "the key $public does not count, so it cannot change the keys." }
    $after = @($before | Where-Object { $_ -cne $Remove })
    if ($Remove -and $after.Count -eq $before.Count) { Stop-With "$Remove is not one of the keys." }
    if ($Add -and $after -cnotcontains $Add) { $after += $Add }
    if ($after.Count -eq 0) { Stop-With 'no key would be left.' }
}

$sha = [Security.Cryptography.SHA256]::Create()
$hash = -join ($sha.ComputeHash([Text.Encoding]::UTF8.GetBytes($chain)) | ForEach-Object { $_.ToString('x2') })
$step = Join-Path $dir 'step.txt'
Write-Exact $step (((@('NotepadEX update keys', "after $hash") + @($after | ForEach-Object { "key $_" })) -join "`n") + "`n")

Write-Host 'From now on updates may be signed with:'
foreach ($k in $after) { Write-Host "  $k" }
$answer = if ($Recover) { 'recover' } else { 'change' }
if ((Read-Host "Type $answer to sign this for every installed copy") -cne $answer) { Stop-With 'nothing was signed.' }
& minisign -S -s $Key -t 'NotepadEX update keys' -m $step
if ($LASTEXITCODE -ne 0) { Stop-With 'minisign did not sign it.' }
& minisign -V -q -P $public -m $step
if ($LASTEXITCODE -ne 0) { Stop-With 'the signature is not good.' }

$chain += Join-Signed $step
Write-Exact $file $chain
Write-Host "The change is in $file. Commit that file: new versions are built with it."
$to = Join-Path $dir $chainName
Write-Exact $to $chain
$published = if ($NoUpload) { Write-Host "It is not published. The file to publish is $to"; $true } else { Publish-Trust $to }
Write-Host 'Now sign the list of withdrawn versions with a key that counts: tools\withdraw-release.ps1 -Key <that key>'
if (-not $published) { exit 1 }
