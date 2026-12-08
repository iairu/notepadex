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
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Drawing, System.Windows.Forms
$Msi = (Resolve-Path $Msi).Path
New-Item -ItemType Directory -Force $Out | Out-Null
$Out = (Resolve-Path $Out).Path
$auto = [System.Windows.Automation.AutomationElement]
$tree = [System.Windows.Automation.TreeScope]

function Get-Dialogs {
    $all = $auto::RootElement.FindAll($tree::Children, [System.Windows.Automation.Condition]::TrueCondition)
    @($all | Where-Object { $_.Current.ClassName -like 'MsiDialog*' })
}
# Waits for an enabled control with this name on an installer page.
function Wait-Control([string]$Name, [int]$Seconds = 120) {
    $deadline = (Get-Date).AddSeconds($Seconds)
    $byName = New-Object System.Windows.Automation.PropertyCondition($auto::NameProperty, $Name)
    while ((Get-Date) -lt $deadline) {
        foreach ($dialog in Get-Dialogs) {
            foreach ($control in $dialog.FindAll($tree::Descendants, $byName)) {
                $type = $control.Current.ControlType.ProgrammaticName
                if ($control.Current.IsEnabled -and $type -match 'Button|CheckBox') { return @{ Dialog = $dialog; Control = $control } }
            }
        }
        Start-Sleep -Milliseconds 200
    }
    throw "No enabled '$Name' control appeared within $Seconds seconds."
}
function Save-Page($Dialog, [string]$Name) {
    Start-Sleep -Milliseconds 400
    $r = $Dialog.Current.BoundingRectangle
    $bitmap = New-Object System.Drawing.Bitmap ([int]$r.Width), ([int]$r.Height)
    $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
    $graphics.CopyFromScreen([int]$r.X, [int]$r.Y, 0, 0, $bitmap.Size)
    $bitmap.Save((Join-Path $Out "$Name.png"), [System.Drawing.Imaging.ImageFormat]::Png)
    $graphics.Dispose(); $bitmap.Dispose()
    Write-Host "saved $Name.png"
}
# Buttons and checkboxes are plain Win32 controls: click them with BM_CLICK.
Add-Type -Namespace Nex -Name Native -MemberDefinition '[DllImport("user32.dll")] public static extern bool PostMessage(IntPtr hWnd, uint msg, IntPtr wParam, IntPtr lParam);'
function Push($Control) {
    $handle = [IntPtr]$Control.Current.NativeWindowHandle
    if ($handle -eq [IntPtr]::Zero) { throw "'$($Control.Current.Name)' has no window to click." }
    [Nex.Native]::PostMessage($handle, 0x00F5, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null
    Start-Sleep -Milliseconds 300
}
function Tick($Control) { Push $Control }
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
    $progress = Get-Dialogs | Select-Object -First 1
    if ($progress) { Save-Page $progress "$Prefix-5-progress" }

    $page = Wait-Control 'Finish' 300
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
