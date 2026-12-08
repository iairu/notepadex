# Clicks through the installer wizard the way a person would, saves a picture
# of every page and checks what the finish page ticks do. Needs an elevated
# shell on a desktop session, with NotepadEX not installed.
#
#   pwsh installer/test/wizard.ps1 dist/NotepadEX-dev-x64.msi dist/wizard
#
# It runs the wizard twice: a first install, then the same package again,
# which is an upgrade that removes the first one.
param([Parameter(Mandatory)][string]$Msi, [Parameter(Mandatory)][string]$Out)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing, System.Windows.Forms
$Msi = (Resolve-Path $Msi).Path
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
    if (-not $Condition) { throw "FAILED: $What" }
    Write-Host "ok: $What"
}

function Invoke-Wizard([string]$Prefix, [bool]$TickFileTypes) {
    $env:NEX_NO_SETTINGS = '1'
    $setup = Start-Process msiexec.exe -PassThru -ArgumentList '/i', "`"$Msi`"", '/l*v', "`"$Out\$Prefix.log`""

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
    Start-Sleep -Milliseconds 700
    $progress = [NexUi]::AnyDialog()
    if ($progress -ne [IntPtr]::Zero) { Save-Page $progress "$Prefix-5-progress" }

    $page = Wait-Control 'Finish' 300
    Assert (Get-Ticked (Wait-Control 'Launch NotepadEX').Control) "$Prefix`: the launch tick is on by default"
    if ($TickFileTypes) {
        Tick (Wait-Control 'Open .md files with NotepadEX').Control
        Tick (Wait-Control 'Open .txt files with NotepadEX').Control
    }
    Save-Page $page.Dialog "$Prefix-6-finish"
    Push $page.Control
    if (-not $setup.WaitForExit(60000)) { throw 'Setup did not close after Finish.' }
    Assert ($setup.ExitCode -eq 0) "$Prefix`: Setup ended with exit code 0"
}

Invoke-Wizard 'install' $true
foreach ($ext in '.md', '.txt') {
    $progid = (Get-ItemProperty "HKCU:\Software\Classes\$ext" -ErrorAction SilentlyContinue).'(default)'
    Assert ($progid -eq "NotepadEX$ext") "the $ext tick made NotepadEX$ext the user's choice"
}
$app = $null
foreach ($i in 1..50) { $app = Get-Process notepadex -ErrorAction SilentlyContinue; if ($app) { break }; Start-Sleep -Milliseconds 200 }
Assert ($null -ne $app) 'the launch tick started NotepadEX'
Start-Sleep -Seconds 2
[System.Windows.Forms.SendKeys]::Flush()
$screen = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
$bitmap = New-Object System.Drawing.Bitmap $screen.Width, $screen.Height
$graphics = [System.Drawing.Graphics]::FromImage($bitmap)
$graphics.CopyFromScreen(0, 0, 0, 0, $bitmap.Size)
$bitmap.Save((Join-Path $Out 'install-7-launched.png'), [System.Drawing.Imaging.ImageFormat]::Png)
$graphics.Dispose(); $bitmap.Dispose()
$app | Stop-Process -Force
Start-Sleep -Seconds 1

Remove-Item 'HKCU:\Software\Classes\.md', 'HKCU:\Software\Classes\.txt' -Recurse -ErrorAction SilentlyContinue
Invoke-Wizard 'upgrade' $false
Assert (Select-String -Path "$Out\upgrade.log" -Pattern 'RemoveExistingProducts' -Quiet) 'the upgrade removed the previous version'
Assert (-not (Test-Path 'HKCU:\Software\Classes\.md')) 'file types stay untouched when the ticks are off'
Get-Process notepadex -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Seconds 1

$remove = Start-Process msiexec.exe -Wait -PassThru -ArgumentList '/x', "`"$Msi`"", '/qn', '/norestart'
Assert ($remove.ExitCode -eq 0) 'NotepadEX was removed again'
Write-Host 'The wizard passed.'
