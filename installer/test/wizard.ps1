# Clicks through the installer wizard the way a person would, saves a picture
# of every page and checks what the finish page ticks do. Needs an elevated
# shell on a desktop session, with NotepadEX not installed.
#
#   pwsh installer/test/wizard.ps1 dist/NotepadEX-dev-windows-x64.msi target/installer/NotepadEX-old-windows-x64.msi dist/wizard
#
# It runs the wizard twice: a first install of the older package with every
# tick off, then this package, which upgrades it, with every tick on.
param([Parameter(Mandatory)][string]$Msi, [Parameter(Mandatory)][string]$Older, [Parameter(Mandatory)][string]$Out)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing, System.Windows.Forms
$Msi = (Resolve-Path $Msi).Path
$Older = (Resolve-Path $Older).Path
New-Item -ItemType Directory -Force $Out | Out-Null
$Out = (Resolve-Path $Out).Path

# The wizard pages are plain Win32 dialogs. Find their buttons and checkboxes
# by their text and click them with BM_CLICK, like a person would.
Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
public static class NexUi {
    delegate bool EnumProc(IntPtr hWnd, IntPtr lParam);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc f, IntPtr l);
    [DllImport("user32.dll")] static extern bool EnumChildWindows(IntPtr p, EnumProc f, IntPtr l);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] static extern bool IsWindowEnabled(IntPtr h);
    [DllImport("user32.dll")] static extern IntPtr GetParent(IntPtr h);
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] public static extern IntPtr SendMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
    static string Cls(IntPtr h) { var b = new StringBuilder(256); GetClassName(h, b, 256); return b.ToString(); }
    public static string Text(IntPtr h) { var b = new StringBuilder(512); GetWindowText(h, b, 512); return b.ToString().Replace("&", ""); }
    // Returns the dialog and the control, or zeros.
    public static IntPtr[] Find(string text) {
        var result = new IntPtr[] { IntPtr.Zero, IntPtr.Zero };
        EnumWindows((top, _) => {
            if (!IsWindowVisible(top) || !Cls(top).StartsWith("MsiDialog")) return true;
            EnumChildWindows(top, (c, __) => {
                if (Cls(c) == "Button" && Text(c) == text && IsWindowVisible(c) && IsWindowEnabled(c)) {
                    result[0] = top; result[1] = c; return false;
                }
                return true;
            }, IntPtr.Zero);
            return result[1] == IntPtr.Zero;
        }, IntPtr.Zero);
        return result;
    }
    public static IntPtr AnyDialog() {
        IntPtr found = IntPtr.Zero;
        EnumWindows((top, _) => {
            if (IsWindowVisible(top) && Cls(top).StartsWith("MsiDialog")) { found = top; return false; }
            return true;
        }, IntPtr.Zero);
        return found;
    }
}
'@

# Waits for a visible, enabled button or checkbox with this text.
function Wait-Control([string]$Name, [int]$Seconds = 120) {
    $deadline = (Get-Date).AddSeconds($Seconds)
    while ((Get-Date) -lt $deadline) {
        $found = [NexUi]::Find($Name)
        if ($found[1] -ne [IntPtr]::Zero) { return @{ Dialog = $found[0]; Control = $found[1] } }
        Start-Sleep -Milliseconds 200
    }
    throw "No enabled '$Name' control appeared within $Seconds seconds."
}
function Save-Page([IntPtr]$Dialog, [string]$Name) {
    [NexUi]::SetForegroundWindow($Dialog) | Out-Null
    Start-Sleep -Milliseconds 500
    $r = New-Object NexUi+RECT
    [NexUi]::GetWindowRect($Dialog, [ref]$r) | Out-Null
    $bitmap = New-Object System.Drawing.Bitmap ($r.Right - $r.Left), ($r.Bottom - $r.Top)
    $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
    $graphics.CopyFromScreen($r.Left, $r.Top, 0, 0, $bitmap.Size)
    $bitmap.Save((Join-Path $Out "$Name.png"), [System.Drawing.Imaging.ImageFormat]::Png)
    $graphics.Dispose(); $bitmap.Dispose()
    Write-Host "saved $Name.png"
}
function Push([IntPtr]$Control) {
    [NexUi]::PostMessage($Control, 0x00F5, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null
    Start-Sleep -Milliseconds 400
}
# BM_GETCHECK: 1 when ticked.
function Get-Ticked([IntPtr]$Control) { [int][NexUi]::SendMessage($Control, 0x00F0, [IntPtr]::Zero, [IntPtr]::Zero) -eq 1 }
function Tick([IntPtr]$Control) {
    if (-not (Get-Ticked $Control)) { Push $Control }
    if (-not (Get-Ticked $Control)) { throw "Could not tick '$([NexUi]::Text($Control))'." }
}
function Assert([bool]$Condition, [string]$What) {
    if ($Condition) { Write-Host "ok: $What" } else { Add-Failure $What }
}
# What fails is noted and the test goes on, so that one run shows all of it.
# A page that does not come ends it: the pages after it need that one.
$failures = @()
function Add-Failure([string]$What) {
    $script:failures += $What
    if ($env:GITHUB_ACTIONS -eq 'true') { Write-Host "::error title=Installer wizard::$($What -replace '\r?\n', ' ')" } else { Write-Host "FAILED: $What" }
}
function Exit-Failed {
    Write-Host "== the wizard: $($failures.Count) failed =="
    $failures | ForEach-Object { Write-Host "  $_" }
    exit 1
}
trap {
    Add-Failure "line $($_.InvocationInfo.ScriptLineNumber): $_"
    Exit-Failed
}

# What the wizard's answer about automatic updates left for NotepadEX.
function Get-Updates { [Microsoft.Win32.Registry]::GetValue('HKEY_CURRENT_USER\Software\NotepadEX', 'AutomaticUpdates', $null) }

function Invoke-Wizard([string]$Package, [string]$Prefix, [bool]$TickAll) {
    $env:NEX_NO_SETTINGS = '1'
    $setup = Start-Process msiexec.exe -PassThru -ArgumentList '/i', "`"$Package`"", '/l*v', "`"$Out\$Prefix.log`""

    $page = Wait-Control 'Next'
    Save-Page $page.Dialog "$Prefix-1-welcome"
    Push $page.Control

    $page = Wait-Control 'I accept the terms in the License Agreement'
    Save-Page $page.Dialog "$Prefix-2-licence"
    Tick $page.Control
    Push (Wait-Control 'Next').Control

    $page = Wait-Control 'Change...'
    Save-Page $page.Dialog "$Prefix-3-folder"
    Push (Wait-Control 'Next').Control

    $page = Wait-Control 'Install'
    Save-Page $page.Dialog "$Prefix-4-ready"
    Push $page.Control

    $page = Wait-Control 'Finish' 300
    $launch = (Wait-Control 'Launch NotepadEX').Control
    Assert (Get-Ticked $launch) "$Prefix`: the launch tick is on by default"
    $commands = (Wait-Control 'Install the notepadex and nex commands').Control
    Assert (-not (Get-Ticked $commands)) "$Prefix`: the commands are not ticked by default"
    # on at first, and later as it was answered the last time
    $updates = (Wait-Control 'Update NotepadEX automatically').Control
    $before = Get-Updates
    Assert ((Get-Ticked $updates) -eq ($before -notin 'off', 'setup-off')) "$Prefix`: the tick for automatic updates starts as it was (now '$before')"
    if ($TickAll) {
        Tick $updates
        Tick $commands
        Tick (Wait-Control 'Open .md files with NotepadEX').Control
        Tick (Wait-Control 'Open .txt files with NotepadEX').Control
    } else {
        Push $updates
        Assert (-not (Get-Ticked $updates)) "$Prefix`: the tick for automatic updates can be turned off"
        Push $launch
        Assert (-not (Get-Ticked $launch)) "$Prefix`: the launch tick can be turned off"
    }
    Save-Page $page.Dialog "$Prefix-5-finish"
    Push $page.Control
    if (-not $setup.WaitForExit(60000)) { throw 'Setup did not close after Finish.' }
    Assert ($setup.ExitCode -eq 0) "$Prefix`: Setup ended with exit code 0"
}

function Test-Commands {
    @([Environment]::GetEnvironmentVariable('PATH', 'User') -split ';' | Where-Object { $_.TrimEnd('\') -eq "$env:ProgramFiles\NotepadEX\bin" }).Count -eq 1
}
Remove-ItemProperty 'HKCU:\Software\NotepadEX' -Name AutomaticUpdates -ErrorAction SilentlyContinue
Invoke-Wizard $Older 'install' $false
Assert ((Get-Updates) -eq 'setup-off') 'with its tick off NotepadEX is told not to update itself'
Assert (-not (Test-Commands)) 'with their tick off the notepadex and nex commands are not installed'
Assert ($null -eq (Get-Process notepadex -ErrorAction SilentlyContinue)) 'with the launch tick off NotepadEX did not start'
Assert (-not (Test-Path 'HKCU:\Software\Classes\.md')) 'with the file type ticks off .md is untouched'

Register-CimIndicationEvent -Query "SELECT * FROM Win32_ProcessStartTrace WHERE ProcessName = 'notepadex.exe'" -SourceIdentifier NexStart
Invoke-Wizard $Msi 'upgrade' $true
# "on" once the NotepadEX that was launched has taken it over
Assert ((Get-Updates) -in 'setup-on', 'on') 'with its tick on NotepadEX is told to update itself'
Assert (Select-String -Path "$Out\upgrade.log" -Pattern 'Doing action: RemoveExistingProducts' -Quiet) 'the upgrade removed the previous version'
Assert (Test-Commands) 'the tick installed the notepadex and nex commands'
foreach ($ext in '.md', '.txt') {
    $progid = (Get-ItemProperty "HKCU:\Software\Classes\$ext" -ErrorAction SilentlyContinue).'(default)'
    Assert ($progid -eq "NotepadEX$ext") "the $ext tick made NotepadEX$ext the user's choice"
}
# The CI runners have no GPU, so NotepadEX may start and close again before
# a process list sees it: check the process start events instead. The first
# one is the finish page setting up the commands (--command-line-tools).
$started = $null
foreach ($i in 1..100) {
    $started = Get-Event -SourceIdentifier NexStart -ErrorAction SilentlyContinue | Select-Object -Skip 1 -First 1
    if ($started) { break }
    Start-Sleep -Milliseconds 200
}
Unregister-Event -SourceIdentifier NexStart
Assert ($null -ne $started) 'the launch tick started NotepadEX'
Get-Process notepadex -ErrorAction SilentlyContinue | Stop-Process -Force
if ($started) { Get-WinEvent -FilterHashtable @{ LogName = 'Application'; StartTime = $started.TimeGenerated.AddSeconds(-5) } -ErrorAction SilentlyContinue |
    Where-Object { $_.Message -match 'notepadex' } | ForEach-Object { Write-Host "event log: $($_.ProviderName): $($_.Message.Split("`n")[0])" } }
Start-Sleep -Seconds 1

$remove = Start-Process msiexec.exe -Wait -PassThru -ArgumentList '/x', "`"$Msi`"", '/qn', '/norestart'
Assert ($remove.ExitCode -eq 0) 'NotepadEX was removed again'
Assert (-not (Test-Commands)) 'the notepadex and nex commands were removed too'
Remove-Item 'HKCU:\Software\Classes\.md', 'HKCU:\Software\Classes\.txt' -Recurse -ErrorAction SilentlyContinue
if ($failures) { Exit-Failed }
Write-Host 'The wizard passed.'
