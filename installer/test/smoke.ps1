# Installs an older NotepadEX, upgrades it to this one, and removes it, all
# silently, and checks what each step leaves on the computer. Needs an
# elevated shell.
#
#   pwsh installer/test/smoke.ps1 dist/NotepadEX-dev-x64.msi target/installer/NotepadEX-old-x64.msi
param([Parameter(Mandatory)][string]$Msi, [Parameter(Mandatory)][string]$Older)
$ErrorActionPreference = 'Stop'
$Msi = (Resolve-Path $Msi).Path
$Older = (Resolve-Path $Older).Path
$dir = Join-Path $env:ProgramFiles 'NotepadEX'
$logs = Join-Path (Split-Path $Msi) 'installer-logs'
New-Item -ItemType Directory -Force $logs | Out-Null

function Invoke-Msi([string[]]$Arguments, [string]$Log) {
    $p = Start-Process msiexec.exe -Wait -PassThru -ArgumentList ($Arguments + @('/qn', '/norestart', '/l*v', "`"$logs\$Log`""))
    if ($p.ExitCode -ne 0) { throw "msiexec $Arguments failed with exit code $($p.ExitCode); see $Log" }
}
function Assert([bool]$Condition, [string]$What) {
    if (-not $Condition) { throw "FAILED: $What" }
    Write-Host "ok: $What"
}
function Get-Installed {
    $roots = 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*',
             'HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*'
    @(Get-ItemProperty $roots -ErrorAction SilentlyContinue | Where-Object { $_.PSObject.Properties['DisplayName'] -and $_.DisplayName -eq 'NotepadEX' })
}

Write-Host '== install the older version =='
Invoke-Msi @('/i', "`"$Older`"") 'install-older.log'
$olderVersion = (Get-Installed)[0].DisplayVersion
Write-Host "installed $olderVersion"

Write-Host '== upgrade to this version =='
Invoke-Msi @('/i', "`"$Msi`"") 'install.log'
Assert (Select-String -Path "$logs\install.log" -Pattern 'Doing action: RemoveExistingProducts' -Quiet) 'the upgrade removed the older version'
Assert ((Get-Installed)[0].DisplayVersion -ne $olderVersion) "the installed version changed from $olderVersion to $((Get-Installed)[0].DisplayVersion)"
Assert (Test-Path "$dir\notepadex.exe") 'notepadex.exe is installed'
Assert (Test-Path "$dir\LICENSE.txt") 'the licence is installed'
Assert (Test-Path "$dir\associate.cmd") 'associate.cmd is installed'
Assert (Test-Path "$env:ProgramData\Microsoft\Windows\Start Menu\Programs\NotepadEX.lnk") 'the Start menu shortcut exists'
Assert ((Get-Installed).Count -eq 1) 'one entry in Installed apps'
$open = (Get-ItemProperty 'HKLM:\Software\Classes\NotepadEX.md\shell\open\command').'(default)'
Assert ($open -eq "`"$dir\notepadex.exe`" `"%1`"") "the .md file type opens NotepadEX ($open)"
$open = (Get-ItemProperty 'HKLM:\Software\Classes\NotepadEX.txt\shell\open\command').'(default)'
Assert ($open -eq "`"$dir\notepadex.exe`" `"%1`"") "the .txt file type opens NotepadEX ($open)"
Assert ($null -ne (Get-ItemProperty 'HKLM:\Software\RegisteredApplications').NotepadEX) 'NotepadEX is listed for Default apps'

Write-Host '== the finish page ticks =='
$env:NEX_NO_SETTINGS = '1'
# The same command line the finish page runs.
Start-Process cmd.exe -Wait -WindowStyle Hidden -ArgumentList "/d /s /c `"`"$dir\associate.cmd`" .md .txt`""
foreach ($ext in '.md', '.txt') {
    $progid = (Get-ItemProperty "HKCU:\Software\Classes\$ext").'(default)'
    Assert ($progid -eq "NotepadEX$ext") "$ext points at NotepadEX$ext for this user"
}

Write-Host '== repair =='
Invoke-Msi @('/fa', "`"$Msi`"") 'repair.log'
Assert (Test-Path "$dir\notepadex.exe") 'notepadex.exe is still installed'
Assert ((Get-Installed).Count -eq 1) 'still one entry in Installed apps'

Write-Host '== remove =='
Invoke-Msi @('/x', "`"$Msi`"") 'remove.log'
Assert (-not (Test-Path $dir)) 'the install folder is gone'
Assert (-not (Test-Path 'HKLM:\Software\Classes\NotepadEX.md')) 'the .md file type is gone'
Assert (-not (Test-Path 'HKLM:\Software\NotepadEX')) 'the Default apps registration is gone'
Assert ((Get-Installed).Count -eq 0) 'no entry in Installed apps'
Remove-Item 'HKCU:\Software\Classes\.md', 'HKCU:\Software\Classes\.txt' -Recurse -ErrorAction SilentlyContinue
Write-Host 'The installer passed.'
