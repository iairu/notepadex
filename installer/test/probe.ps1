# Debug: one slice of the smoke test per CI job, to find what stops the runner.
param([string]$Probe, [string]$Msi, [string]$Older)
$ErrorActionPreference = 'Continue'
$logs = Join-Path $PWD 'probe-logs'; New-Item -ItemType Directory -Force $logs | Out-Null
function Say($t) { Write-Host "$(Get-Date -Format HH:mm:ss) $t" }
function Msi([string[]]$A, [string]$L) {
    Say "msiexec $A"
    $p = Start-Process msiexec.exe -Wait -PassThru -ArgumentList ($A + @('/qn', '/norestart', '/l*v', "`"$logs\$L`""))
    Say "msiexec exit $($p.ExitCode)"
}
function State {
    Say ('packages: ' + (powershell.exe -NoProfile -Command "Get-AppxPackage -AllUsers -Name NotepadEX.ContextMenu | % PackageFullName"))
    Say ('certs: ' + (@(Get-ChildItem Cert:\LocalMachine\TrustedPeople | ? Subject -eq 'CN=NotepadEX').Count))
    foreach ($f in "$env:TEMP\NotepadEX-context-menu.log", "$env:SystemRoot\Temp\NotepadEX-context-menu.log", "$env:SystemRoot\SystemTemp\NotepadEX-context-menu.log") {
        if (Test-Path $f) { Say "-- $f"; Get-Content $f | % { Say $_ } }
    }
    Say ('processes: ' + ((Get-Process powershell, dllhost, msiexec -ErrorAction SilentlyContinue | % { "$($_.Name)/$($_.Id)" }) -join ' '))
}
Say "probe $Probe on build $([Environment]::OSVersion.Version)"
if ($Probe -eq 'upgrade') { Msi @('/i', "`"$Older`"") 'older.log'; Start-Sleep 20; State }
if ($Probe -eq 'full') { Say 'running smoke.ps1'; & "$PSScriptRoot\smoke.ps1" $Msi $Older *>&1 | % { Say $_ }; Say 'smoke.ps1 returned'; exit 0 }
if ($Probe -ne 'none') { Msi @('/i', "`"$Msi`"") 'install.log' }
foreach ($i in 1..6) { Start-Sleep 10; Say "alive $i" }
State
if ($Probe -eq 'verbs') {
    Set-Content "$logs\sample.txt" 'hi'
    $j = Start-Job { param($d) (New-Object -ComObject Shell.Application).Namespace($d).ParseName('sample.txt').Verbs() | % { $_.Name } } -ArgumentList $logs
    if (Wait-Job $j -Timeout 60) { Say ('verbs: ' + ((Receive-Job $j) -join ', ')) } else { Say 'verbs timed out' }
}
if ($Probe -in 'com', 'comonly', 'repair', 'repairkill') {
    $j = Start-Job { $t = [Type]::GetTypeFromCLSID([Guid]'A3BFED4C-3DA3-40BE-9315-A922F7809F00', $true); $o = [Activator]::CreateInstance($t); "created $o" }
    if (Wait-Job $j -Timeout 60) { Say ('com: ' + (Receive-Job $j 2>&1)) } else { Say 'com timed out' }
    State
}
if ($Probe -eq 'repairkill') { Get-Process dllhost -ErrorAction SilentlyContinue | Where-Object { $_.Modules.ModuleName -contains 'notepadex_shell.dll' } | ForEach-Object { Say "killing dllhost $($_.Id)"; Stop-Process $_ -Force }; Start-Sleep 2; State }
if ($Probe -in 'repair', 'repairkill') { Msi @('/fa', "`"$Msi`"") 'repair.log'; Say 'repair returned'; State }
if ($Probe -eq 'remove') { Msi @('/x', "`"$Msi`"") 'remove.log'; foreach ($i in 1..6) { Start-Sleep 10; Say "alive $i" }; State }
Say 'probe done'
