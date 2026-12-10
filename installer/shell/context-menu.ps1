# Registers or removes the sparse package that puts "Edit with NotepadEX" in
# the Windows 11 context menu (installer/shell/AppxManifest.xml).
#
#   context-menu.ps1 register     for the user running it
#   context-menu.ps1 unregister   for every user (needs an administrator)
#
# The .msi runs it from a custom action. Windows' package deployment must
# not run inside the Windows Installer transaction (it waits on it, and the
# transaction waits on the custom action), so the script starts a copy of
# itself in the background and returns at once. The copy waits until no
# installation is in progress, does the work and logs it to
# %TEMP%\NotepadEX-context-menu.log. Notepad++ defers its own package the
# same way, to the next sign-in.
param([Parameter(Mandatory)][ValidateSet('register', 'unregister')][string]$Action, [string]$Folder)
$ErrorActionPreference = 'Stop'
$name = 'NotepadEX.ContextMenu'
$log = Join-Path $env:TEMP 'NotepadEX-context-menu.log'

if (-not $env:NEX_CONTEXT_MENU_DETACHED) {
    # The install folder goes away on removal: run a copy from %TEMP%.
    if (-not $Folder) { $Folder = $PSScriptRoot }
    $copy = Join-Path $env:TEMP "NotepadEX-context-menu-$PID.ps1"
    Copy-Item -LiteralPath $PSCommandPath -Destination $copy -Force
    $env:NEX_CONTEXT_MENU_DETACHED = '1'
    $powershell = Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'
    Start-Process -FilePath $powershell -WindowStyle Hidden -ArgumentList @(
        '-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass',
        '-File', "`"$copy`"", $Action, '-Folder', "`"$($Folder.TrimEnd('\'))`"")
    exit 0
}

function Write-Log([string]$Text) {
    Add-Content -LiteralPath $log -Value "$(Get-Date -Format s) $Action`: $Text"
}

try {
    # Wait (at most 10 minutes) for the installation to end: Windows
    # Installer holds this mutex while it runs.
    $deadline = (Get-Date).AddMinutes(10)
    while ((Get-Date) -lt $deadline) {
        $mutex = $null
        if (-not [System.Threading.Mutex]::TryOpenExisting('Global\_MSIExecute',
                [System.Security.AccessControl.MutexRights]::Synchronize, [ref]$mutex)) { break }
        $mutex.Dispose()
        Start-Sleep -Milliseconds 500
    }
    if ($Action -eq 'register') {
        if ([Environment]::OSVersion.Version.Build -lt 22000) {
            Write-Log 'skipped: the Windows 11 context menu needs Windows 11'
        } else {
            $msix = Join-Path $Folder 'NotepadEX-ContextMenu.msix'
            Add-AppxPackage -Path $msix -ExternalLocation $Folder -ForceUpdateFromAnyVersion
            Write-Log "registered $msix with $Folder"
            # Windows lists the packaged command under "Show more options"
            # too; hide the registry verb there for this user, so the entry
            # is not shown twice.
            $classic = 'HKCU:\Software\Classes\*\shell\NotepadEX'
            New-Item -Path $classic -Force | Out-Null
            New-ItemProperty -LiteralPath $classic -Name ProgrammaticAccessOnly -Value '' -PropertyType String -Force | Out-Null
        }
    } else {
        $packages = @(Get-AppxPackage -AllUsers -Name $name)
        foreach ($package in $packages) {
            Remove-AppxPackage -Package $package.PackageFullName -AllUsers
        }
        Write-Log "removed $($packages.Count) package(s)"
    }
} catch {
    Write-Log "failed: $_"
} finally {
    Remove-Item -LiteralPath $PSCommandPath -Force -ErrorAction SilentlyContinue
}
