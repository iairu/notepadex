# Removes what a test of the installer left when it failed, so that the next
# one can still run: NotepadEX, its settings and what it wrote in the registry.
# Only on GitHub's machines. Your own NotepadEX would be gone.
#
#   pwsh installer/test/remove.ps1
if ($env:GITHUB_ACTIONS -ne 'true') { throw 'This removes NotepadEX with its settings. It runs only on GitHub.' }
$ErrorActionPreference = 'Continue'
Get-Process notepadex, notepadex-helper, msiexec -ErrorAction SilentlyContinue | Where-Object { $_.SessionId -ne 0 } | Stop-Process -Force -ErrorAction SilentlyContinue
$roots = 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*', 'HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*'
Get-ItemProperty $roots -ErrorAction SilentlyContinue | Where-Object { $_.PSObject.Properties['DisplayName'] -and $_.DisplayName -eq 'NotepadEX' } | ForEach-Object {
    $p = Start-Process msiexec.exe -Wait -PassThru -ArgumentList '/x', $_.PSChildName, '/qn', '/norestart'
    Write-Host "removed NotepadEX $($_.DisplayVersion): exit code $($p.ExitCode)"
}
$left = "$env:ProgramFiles\NotepadEX", "$env:APPDATA\NotepadEX", 'HKCU:\Software\NotepadEX', 'HKCU:\Software\Classes\.md', 'HKCU:\Software\Classes\.txt'
foreach ($path in $left) {
    if (Test-Path $path) {
        Write-Host "removing $path"
        Remove-Item $path -Recurse -Force
    }
}
$bin = "$env:ProgramFiles\NotepadEX\bin"
$path = [Environment]::GetEnvironmentVariable('PATH', 'User')
$kept = @($path -split ';' | Where-Object { $_.TrimEnd('\') -ne $bin }) -join ';'
if ($kept -ne $path) { [Environment]::SetEnvironmentVariable('PATH', $kept, 'User') }
exit 0
