# Registers or removes the sparse package that puts "Edit with NotepadEX" in
# the Windows 11 context menu (installer/shell/AppxManifest.xml).
#
#   context-menu.ps1 register     for the user running it
#   context-menu.ps1 unregister   for every user (needs an administrator)
#
# The .msi runs it from a custom action, and NotepadEX itself runs "register"
# for a user it did not work for yet (crates/notepadex/src/shell_menu.rs):
# another account than the one that installed it, or a failed attempt.
#
# The classic registry entry is hidden only once the packaged command is
# known to work, so one of the two is always there. The outcome goes to
# HKCU\Software\NotepadEX, value ContextMenu ("<version> ok" or
# "<version> failed: <why>"), which ? > Debug Info shows.
#
# Windows' package deployment must not run inside the Windows Installer
# transaction (it waits on it, and the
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

# The registry verb of this user's classes. Its only value here hides the
# entry the .msi wrote for the whole computer. (.NET calls, because "*" is a
# wildcard to PowerShell's registry provider.)
$verb = 'Software\Classes\*\shell\NotepadEX'
$settings = 'Software\NotepadEX'

function Set-UserValue([string]$Key, [string]$Name, [string]$Value) {
    $opened = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey($Key)
    try { $opened.SetValue($Name, $Value) } finally { $opened.Dispose() }
}

function Write-Status([string]$Text) {
    $version = (Get-Item -LiteralPath (Join-Path $Folder 'notepadex.exe') -ErrorAction SilentlyContinue).VersionInfo.ProductVersion
    $Text = "$version $($Text -replace '\s+', ' ')"
    Set-UserValue $settings 'ContextMenu' $Text.Substring(0, [Math]::Min($Text.Length, 600))
}

# Asks the packaged command for its text, out of process as Explorer does.
$probe = @'
using System;
using System.Runtime.InteropServices;
[ComImport, Guid("a08ce4d0-fa25-44ab-b57c-c7b1c323e0b9"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
public interface INexCommand {
    [PreserveSig] int GetTitle(IntPtr items, out IntPtr title);
}
public static class NexCommand {
    [DllImport("shell32.dll")]
    static extern void SHChangeNotify(int id, uint flags, IntPtr a, IntPtr b);
    public static string Title() {
        var type = Type.GetTypeFromCLSID(new Guid("A3BFED4C-3DA3-40BE-9315-A922F7809F00"), true);
        var command = (INexCommand)Activator.CreateInstance(type);
        try {
            IntPtr p;
            Marshal.ThrowExceptionForHR(command.GetTitle(IntPtr.Zero, out p));
            try { return Marshal.PtrToStringUni(p); } finally { Marshal.FreeCoTaskMem(p); }
        } finally { Marshal.ReleaseComObject(command); }
    }
    // SHCNE_ASSOCCHANGED: Explorer reads its menus again.
    public static void Refresh() { SHChangeNotify(0x08000000, 0, IntPtr.Zero, IntPtr.Zero); }
}
'@

function Test-Command {
    for ($try = 1; ; $try++) {
        try {
            $title = [NexCommand]::Title()
            if (-not $title) { throw 'the command has no text' }
            return
        } catch {
            if ($try -ge 5) { throw "the package is registered, but its command does not start: $_" }
            Start-Sleep -Seconds 1
        }
    }
}

# Ends the COM surrogates that run the packaged command (nothing else runs in
# them; Explorer starts another when it needs one).
function Stop-Surrogate {
    foreach ($process in @(Get-Process dllhost -ErrorAction SilentlyContinue)) {
        try {
            if ($process.Modules.ModuleName -contains 'notepadex_shell.dll') {
                $process.Kill()
                [void]$process.WaitForExit(5000)
            }
        } catch { } # another user's, or already gone
    }
}

# Windows does not register the package while a surrogate runs its command
# (0x80073D02, "resources it modifies are currently in use"), which is so for
# minutes after the menu was opened. Not -ForceApplicationShutdown: that could
# close NotepadEX itself, which belongs to the package.
function Add-Package([string]$Msix) {
    for ($try = 1; ; $try++) {
        Stop-Surrogate
        try {
            Add-AppxPackage -Path $Msix -ExternalLocation $Folder -ForceUpdateFromAnyVersion
            return
        } catch {
            if ($try -ge 5 -or "$_" -notmatch '0x80073D02') { throw }
            Write-Log "the package is in use, trying again: $_"
            Start-Sleep -Seconds 2
        }
    }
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
        # The installer and NotepadEX may both be at it.
        $turn = New-Object System.Threading.Mutex($false, 'Local\NotepadEX-context-menu')
        try { [void]$turn.WaitOne(120000) } catch [System.Threading.AbandonedMutexException] { }
        # Show the classic entry until the packaged one is known to work.
        [Microsoft.Win32.Registry]::CurrentUser.DeleteSubKeyTree($verb, $false)
        if ([Environment]::OSVersion.Version.Build -lt 22000) {
            Write-Log 'skipped: the Windows 11 context menu needs Windows 11'
            Write-Status 'ok (classic menu only: not Windows 11)'
        } else {
            $msix = Join-Path $Folder 'NotepadEX-ContextMenu.msix'
            Add-Type -TypeDefinition $probe
            Add-Package $msix
            Write-Log "registered $msix with $Folder"
            Test-Command
            # Windows lists the packaged command under "Show more options"
            # too; hide the registry verb there for this user, so the entry
            # is not shown twice.
            Set-UserValue $verb 'ProgrammaticAccessOnly' ''
            [NexCommand]::Refresh()
            # The surrogate would keep notepadex_shell.dll open for minutes.
            Stop-Surrogate
            Write-Log 'the command works'
            Write-Status 'ok'
        }
    } else {
        $packages = @(Get-AppxPackage -AllUsers -Name $name)
        foreach ($package in $packages) {
            Remove-AppxPackage -Package $package.PackageFullName -AllUsers
        }
        # What "register" left for the users who are signed in, so that a
        # later install never starts with its classic entry hidden.
        foreach ($user in [Microsoft.Win32.Registry]::Users.GetSubKeyNames()) {
            if ($user -like '*_Classes') { continue }
            try {
                [Microsoft.Win32.Registry]::Users.DeleteSubKeyTree("$user\$verb", $false)
                $opened = [Microsoft.Win32.Registry]::Users.OpenSubKey("$user\$settings", $true)
                if ($opened) {
                    $opened.DeleteValue('ContextMenu', $false)
                    $opened.DeleteValue('ContextMenuTried', $false)
                    $opened.Dispose()
                }
            } catch { Write-Log "could not clean up ${user}: $_" }
        }
        Write-Log "removed $($packages.Count) package(s)"
    }
} catch {
    Write-Log "failed: $_"
    if ($Action -eq 'register') { Write-Status "failed: $_" }
} finally {
    if ($turn) { try { $turn.ReleaseMutex() } catch { } }
    Remove-Item -LiteralPath $PSCommandPath -Force -ErrorAction SilentlyContinue
}
