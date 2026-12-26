# Installs an older NotepadEX, upgrades it to this one, and removes it, all
# silently, and checks what each step leaves on the computer. Needs an
# elevated shell.
#
#   pwsh installer/test/smoke.ps1 dist/NotepadEX-dev-windows-x64.msi target/installer/NotepadEX-old-windows-x64.msi
#
# With a third package, the newest published release, it also upgrades that
# one, as the people who have it will.
param([Parameter(Mandatory)][string]$Msi, [Parameter(Mandatory)][string]$Older, [string]$Released)
$ErrorActionPreference = 'Stop'
$Msi = (Resolve-Path $Msi).Path
$Older = (Resolve-Path $Older).Path
if ($Released) { $Released = (Resolve-Path $Released).Path }
$dir = Join-Path $env:ProgramFiles 'NotepadEX'
$logs = Join-Path (Split-Path $Msi) 'installer-logs'
New-Item -ItemType Directory -Force $logs | Out-Null
# Windows Installer must not close GitHub's own programs (close_no_programs in
# real_app.py says why).
if ($env:GITHUB_ACTIONS -eq 'true') {
    $policies = 'HKLM:\Software\Policies\Microsoft\Windows\Installer'
    New-Item -Path $policies -Force | Out-Null
    Set-ItemProperty $policies -Name DisableAutomaticApplicationShutdown -Value 1 -Type DWord
}

# What fails is noted, and the test goes on with the next line, so that one run
# shows all of it. Only without what it tests, NotepadEX installed as the next
# lines expect it, does it stop: then $stop is set.
$failures = @()
$stop = $false
function Add-Failure([string]$What) {
    $script:failures += $What
    # at once: the step can still run into its time limit
    if ($env:GITHUB_ACTIONS -eq 'true') { Write-Host "::error title=Installer::$($What -replace '\r?\n', ' ')" } else { Write-Host "FAILED: $What" }
}
function Exit-Failed {
    Write-Host "== the installer: $($failures.Count) failed =="
    $failures | ForEach-Object { Write-Host "  $_" }
    exit 1
}
trap {
    Add-Failure "line $($_.InvocationInfo.ScriptLineNumber): $_"
    if ($stop) {
        Write-Host 'the rest needs this and was not tried'
        Exit-Failed
    }
    continue
}

function Invoke-Msi([string[]]$Arguments, [string]$Log) {
    $p = Start-Process msiexec.exe -Wait -PassThru -ArgumentList ($Arguments + @('/qn', '/norestart', '/l*v', "`"$logs\$Log`""))
    if ($p.ExitCode -ne 0) { $script:stop = $true; throw "msiexec $Arguments failed with exit code $($p.ExitCode); see $Log" }
}
function Assert([bool]$Condition, [string]$What) {
    if ($Condition) { Write-Host "ok: $What" } else { Add-Failure $What }
}
# The context menu package, as Windows PowerShell's Appx module sees it
# (for the user running the test, or for every user).
function Get-MenuPackage([switch]$AllUsers) {
    $all = if ($AllUsers) { '-AllUsers' } else { '' }
    $out = powershell.exe -NoProfile -NonInteractive -Command "Get-AppxPackage $all -Name NotepadEX.ContextMenu | ForEach-Object { `$_.PackageFullName }"
    @($out | Where-Object { $_ })
}
# Runs a script block in its own process and gives up after $Seconds, so a
# call that hangs (Explorer's verbs, COM activation) fails the test instead
# of the whole job.
function Invoke-Bounded([int]$Seconds, [scriptblock]$Block, [object[]]$Arguments = @()) {
    $job = Start-Job -ScriptBlock $Block -ArgumentList $Arguments
    if (-not (Wait-Job $job -Timeout $Seconds)) {
        Stop-Job $job; Remove-Job $job -Force
        throw "timed out after $Seconds s"
    }
    try { Receive-Job $job -ErrorAction Stop } finally { Remove-Job $job -Force }
}
# Waits up to $Seconds for the context menu package to be there or gone:
# the installer registers and removes it in the background.
function Wait-MenuPackage([int]$Count, [switch]$AllUsers, [int]$Seconds = 120) {
    $deadline = (Get-Date).AddSeconds($Seconds)
    do {
        $found = @(Get-MenuPackage -AllUsers:$AllUsers)
        if ($found.Count -eq $Count) { return $found }
        Start-Sleep -Seconds 2
    } while ((Get-Date) -lt $deadline)
    $found
}
# The outcome of the background registration, for this user.
$menuSettings = 'HKCU:\Software\NotepadEX'
function Clear-MenuStatus { Remove-ItemProperty $menuSettings -Name ContextMenu -ErrorAction SilentlyContinue }
function Wait-MenuStatus([int]$Seconds = 90) {
    $deadline = (Get-Date).AddSeconds($Seconds)
    do {
        $status = [Microsoft.Win32.Registry]::GetValue('HKEY_CURRENT_USER\Software\NotepadEX', 'ContextMenu', $null)
        if ($status) { return $status }
        Start-Sleep -Milliseconds 500
    } while ((Get-Date) -lt $deadline)
    'none'
}
function Test-ClassicHidden {
    $null -ne [Microsoft.Win32.Registry]::GetValue('HKEY_CURRENT_USER\Software\Classes\*\shell\NotepadEX', 'ProgrammaticAccessOnly', $null)
}
function Show-MenuLogs {
    foreach ($file in "$env:TEMP\NotepadEX-context-menu.log", "$env:SystemRoot\Temp\NotepadEX-context-menu.log", "$env:SystemRoot\SystemTemp\NotepadEX-context-menu.log") {
        if (Test-Path $file) { Write-Host "-- $file"; Get-Content $file | Write-Host }
    }
}
function Get-MenuCert {
    @(Get-ChildItem Cert:\LocalMachine\TrustedPeople | Where-Object { $_.Subject -eq 'CN=NotepadEX' })
}
$win11 = [Environment]::OSVersion.Version.Build -ge 22000
$classicMenu = 'HKLM:\Software\Classes\*\shell\NotepadEX'

# The Start menu entry: a plain shortcut to the installed program, which shows
# the program's own icon. An icon from C:\Windows\Installer\{product code}
# changes its path with every version and went blank in the Start menu.
Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class NexIcon {
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct SHFILEINFO {
        public IntPtr hIcon; public int iIcon; public uint dwAttributes;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 260)] public string szDisplayName;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 80)] public string szTypeName;
    }
    [DllImport("shell32.dll", CharSet = CharSet.Unicode)]
    static extern IntPtr SHGetFileInfo(string path, uint attributes, ref SHFILEINFO info, uint size, uint flags);
    [DllImport("comctl32.dll")] static extern IntPtr ImageList_GetIcon(IntPtr list, int index, uint flags);
    [DllImport("user32.dll")] static extern bool DestroyIcon(IntPtr icon);
    // The large icon Windows shows for the file, or for any file of that name
    // (SHGFI_USEFILEATTRIBUTES). It comes from the system image list
    // (SHGFI_SYSICONINDEX), because SHGFI_ICON draws the arrow of a shortcut
    // on it.
    public static IntPtr Of(string path, bool byNameOnly) {
        var info = new SHFILEINFO();
        var list = SHGetFileInfo(path, 0x80, ref info, (uint)Marshal.SizeOf(info), byNameOnly ? 0x4010u : 0x4000u);
        return list == IntPtr.Zero ? IntPtr.Zero : ImageList_GetIcon(list, info.iIcon & 0xffffff, 0);
    }
    public static void Free(IntPtr icon) { DestroyIcon(icon); }
}
'@
# The picture of that icon as text, to compare two of them.
function Get-ShellIcon([string]$Path, [switch]$ByNameOnly) {
    $handle = [NexIcon]::Of($Path, $ByNameOnly)
    if ($handle -eq [IntPtr]::Zero) { return 'none' }
    $bitmap = [System.Drawing.Icon]::FromHandle($handle).ToBitmap()
    $pixels = foreach ($y in 0..($bitmap.Height - 1)) { foreach ($x in 0..($bitmap.Width - 1)) { $bitmap.GetPixel($x, $y).ToArgb() } }
    $bitmap.Dispose()
    [NexIcon]::Free($handle)
    $pixels -join ','
}
function Test-StartMenuIcon {
    $lnk = "$env:ProgramData\Microsoft\Windows\Start Menu\Programs\NotepadEX.lnk"
    Assert (Test-Path $lnk) 'the Start menu shortcut exists'
    $shortcut = (New-Object -ComObject WScript.Shell).CreateShortcut($lnk)
    Assert ($shortcut.TargetPath -eq "$dir\notepadex.exe") "the Start menu shortcut starts the installed program ($($shortcut.TargetPath))"
    Assert ($shortcut.IconLocation -eq ',0') "the Start menu shortcut shows the icon of its program ($($shortcut.IconLocation))"
    $icon = Get-ShellIcon "$dir\notepadex.exe"
    Assert ($icon -ne 'none' -and $icon -ne (Get-ShellIcon 'any.exe' -ByNameOnly)) 'notepadex.exe has an icon of its own'
    Assert ((Get-ShellIcon $lnk) -eq $icon) 'Windows shows that icon for the Start menu shortcut'
}

# The notepadex and nex commands: what a new terminal finds, and on whose PATH.
function Test-OnPath([string]$Scope) {
    $entries = @([Environment]::GetEnvironmentVariable('PATH', $Scope) -split ';' | Where-Object { $_.TrimEnd('\') -eq "$dir\bin" })
    Assert ($entries.Count -le 1) "the bin folder is not on the $Scope PATH twice"
    $entries.Count -eq 1
}
function Test-Commands([bool]$On, [string]$When) {
    Assert (-not (Test-OnPath 'Machine')) "$When`: the bin folder is not on the system PATH"
    Assert ((Test-OnPath 'User') -eq $On) "$When`: the bin folder is $(if ($On) { '' } else { 'not ' })on the user's PATH"
    $before = $env:PATH
    $env:PATH = [Environment]::GetEnvironmentVariable('PATH', 'Machine') + ';' + [Environment]::GetEnvironmentVariable('PATH', 'User')
    foreach ($name in 'notepadex', 'nex') {
        $found = (Get-Command $name -ErrorAction SilentlyContinue).Source
        $wanted = if ($On) { "$dir\bin\$name.cmd" } else { $null }
        Assert ($found -eq $wanted) "$When`: `"$name`" runs $(if ($found) { $found } else { 'nothing' })"
    }
    $env:PATH = $before
}
# What Preferences > MISC. does.
function Set-Commands([string]$To) {
    $p = Start-Process "$dir\notepadex.exe" -Wait -PassThru -ArgumentList '--command-line-tools', $To
    Assert ($p.ExitCode -eq 0) "notepadex --command-line-tools $To"
}
# The user's PATH as it is written, with its variables, and its type.
function Get-RawUserPath {
    $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment')
    $value = $key.GetValue('Path', '', 'DoNotExpandEnvironmentNames')
    $kind = if ($null -ne $key.GetValue('Path')) { $key.GetValueKind('Path') } else { 'ExpandString' }
    $key.Dispose()
    "$kind $value"
}
$userPath = Get-RawUserPath

function Get-Installed {
    $roots = 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*',
             'HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*'
    @(Get-ItemProperty $roots -ErrorAction SilentlyContinue | Where-Object { $_.PSObject.Properties['DisplayName'] -and $_.DisplayName -eq 'NotepadEX' })
}

Write-Host '== install the older version =='
Clear-MenuStatus
Invoke-Msi @('/i', "`"$Older`"") 'install-older.log'
$olderVersion = (Get-Installed)[0].DisplayVersion
Write-Host "installed $olderVersion"
Test-Commands $false 'a new install'
Set-Commands 'on'
Test-Commands $true 'turned on in Preferences'
if ($win11) {
    # Let the older version's background registration finish first.
    Write-Host "older context menu package: $(Wait-MenuPackage 1), $(Wait-MenuStatus)"
}

Write-Host '== upgrade to this version =='
Clear-MenuStatus
# As the auto-updater does it (crates/notepadex/src/update/desktop.rs): the
# downloaded package is in its folder, and a copy of the installed program is
# started to install it.
$env:NOTEPADEX_CONFIG_DIR = Join-Path $logs 'config'
$updates = Join-Path $env:NOTEPADEX_CONFIG_DIR 'updates'
New-Item -ItemType Directory -Force $updates | Out-Null
# It keeps the name it has on the releases page: Windows Installer remembers
# it, and repairs only from a package of that name.
$package = Join-Path $updates (Split-Path $Msi -Leaf)
Copy-Item $Msi $package
Copy-Item "$dir\notepadex.exe" "$updates\notepadex-helper.exe"
$ready = @{ ready = @{
    version = '99.0.0'; kind = 'Msi'; file = $package; exe = "$dir\notepadex.exe"; automatic = $true
    sha256 = (Get-FileHash $Msi -Algorithm SHA256).Hash.ToLower()
    # NotepadEX checks the signature when it downloads the package
    signed = $true
} }
[IO.File]::WriteAllText("$updates\state.json", ($ready | ConvertTo-Json))
# Its standard input ends when the NotepadEX that started it has ended.
$nothing = "$updates\nothing"
New-Item -ItemType File $nothing | Out-Null
# NotepadEX that is in use is not updated: somebody holds the lock.
$lock = [IO.File]::Open("$updates\lock", 'Create', 'ReadWrite', 'ReadWrite')
$lock.Lock(0, 1)
$p = Start-Process "$updates\notepadex-helper.exe" -Wait -PassThru -RedirectStandardInput $nothing -ArgumentList '--finish-update', "`"$dir\notepadex.exe`""
Assert ($p.ExitCode -eq 1 -and (Get-Installed)[0].DisplayVersion -eq $olderVersion) 'no update while NotepadEX is in use'
$lock.Dispose()
$p = Start-Process "$updates\notepadex-helper.exe" -Wait -PassThru -RedirectStandardInput $nothing -ArgumentList '--finish-update', "`"$dir\notepadex.exe`""
$state = Get-Content -Raw "$updates\state.json"
Write-Host "the updater: exit code $($p.ExitCode), $state"
Copy-Item "$updates\install.log" "$logs\install.log"
if ($p.ExitCode -ne 0) { $stop = $true; throw "the updater did not install the new version: exit code $($p.ExitCode)" }
Assert ($null -eq ($state | ConvertFrom-Json).ready) 'the updater is done with the package'
Remove-Item Env:NOTEPADEX_CONFIG_DIR
Remove-Item -Recurse (Join-Path $logs 'config') -ErrorAction SilentlyContinue
Assert (Select-String -Path "$logs\install.log" -Pattern 'Doing action: RemoveExistingProducts' -Quiet) 'the upgrade removed the older version'
Assert ((Get-Installed)[0].DisplayVersion -ne $olderVersion) "the installed version changed from $olderVersion to $((Get-Installed)[0].DisplayVersion)"
Assert (Test-Path "$dir\notepadex.exe") 'notepadex.exe is installed'
Assert (Test-Path "$dir\LICENSE.txt") 'the licence is installed'
Assert (Test-Path "$dir\associate.cmd") 'associate.cmd is installed'
Assert (Test-Path "$dir\bin\notepadex.cmd") 'bin\notepadex.cmd is installed'
Assert (Test-Path "$dir\bin\notepadex") 'bin\notepadex (the WSL command) is installed'
Assert (-not ((Get-Content -Raw "$dir\bin\notepadex") -match "`r")) 'bin\notepadex has Unix line endings'
Test-Commands $true 'an update of who has the commands'
Assert ((Get-FileHash "$dir\bin\nex").Hash -eq (Get-FileHash "$dir\bin\notepadex").Hash) 'bin\nex (the WSL command) is bin\notepadex'
Test-StartMenuIcon
Assert ((Get-Installed).Count -eq 1) 'one entry in Installed apps'
$open = (Get-ItemProperty 'HKLM:\Software\Classes\NotepadEX.md\shell\open\command').'(default)'
Assert ($open -eq "`"$dir\notepadex.exe`" `"%1`"") "the .md file type opens NotepadEX ($open)"
$open = (Get-ItemProperty 'HKLM:\Software\Classes\NotepadEX.txt\shell\open\command').'(default)'
Assert ($open -eq "`"$dir\notepadex.exe`" `"%1`"") "the .txt file type opens NotepadEX ($open)"
foreach ($type in @(@('md', 104), @('rust', 106), @('pdf', 105))) {
  $icon = (Get-ItemProperty "HKLM:\Software\Classes\NotepadEX.$($type[0])\DefaultIcon").'(default)'
  Assert ($icon -eq "$dir\notepadex.exe,-$($type[1])") "the $($type[0]) file type has its icon ($icon)"
}
Add-Type -Namespace Nex -Name Icons -MemberDefinition '[DllImport("shell32.dll", CharSet = CharSet.Unicode)] public static extern uint ExtractIconExW(string file, int index, System.IntPtr[] large, System.IntPtr[] small, uint count);'
# (not icon 1: -1 is no icon to ExtractIconEx; Test-StartMenuIcon looks at that one)
foreach ($id in 100, 101, 106, 179) {
  $large = New-Object System.IntPtr[] 1
  $null = [Nex.Icons]::ExtractIconExW("$dir\notepadex.exe", -$id, $large, $null, 1)
  Assert ($large[0] -ne [System.IntPtr]::Zero) "notepadex.exe has icon $id"
}
Assert ((Get-ItemProperty 'HKLM:\Software\NotepadEX\Capabilities\FileAssociations').'.rs' -eq 'NotepadEX.rust') 'Default apps offers NotepadEX for .rs'
# Where a program offers to open them, Windows can ask what to open them with
# instead of running them. (Get-Item: an ItemProperty of '.bat' is no value of
# the key.) The older version may have offered itself for them.
function Test-ScriptsRun([string]$When) {
    $capabilities = (Get-Item 'HKLM:\Software\NotepadEX\Capabilities\FileAssociations').GetValueNames()
    foreach ($ext in '.bat', '.cmd', '.vbs', '.js', '.reg', '.ps1', '.py') {
        $offers = Get-Item "HKLM:\Software\Classes\$ext\OpenWithProgids" -ErrorAction SilentlyContinue
        $ours = @(if ($offers) { $offers.GetValueNames() -like 'NotepadEX*' })
        Assert ($ours.Count -eq 0 -and $capabilities -notcontains $ext) "$When`: NotepadEX does not offer to open $ext files"
    }
    foreach ($ext in '.bat', '.cmd') {
        $ran = Join-Path $logs "ran$ext.txt"
        $script = Join-Path $logs "runs$ext"
        Remove-Item $ran -ErrorAction SilentlyContinue
        Set-Content $script "@echo ran> `"$ran`""
        # ShellExecute, as Explorer does it
        $null = (New-Object -ComObject WScript.Shell).Run("`"$script`"", 0, $false)
        $deadline = (Get-Date).AddSeconds(30)
        while (-not (Test-Path $ran) -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 200 }
        Assert (Test-Path $ran) "$When`: a $ext file runs"
    }
}
Test-ScriptsRun 'after the upgrade'
Assert ($null -ne (Get-ItemProperty 'HKLM:\Software\RegisteredApplications').NotepadEX) 'NotepadEX is listed for Default apps'

Write-Host '== the context menu =='
Assert ((Get-ItemProperty -LiteralPath $classicMenu).'(default)' -eq 'Edit with NotepadEX') 'the classic menu says "Edit with NotepadEX"'
$open = (Get-ItemProperty -LiteralPath "$classicMenu\command").'(default)'
Assert ($open -eq "`"$dir\notepadex.exe`" `"%1`"") "the classic menu entry opens NotepadEX ($open)"
$status = Wait-MenuStatus
Show-MenuLogs
Assert ($status -match '^\S+ ok') "the background registration worked ($status)"
$sample = Join-Path $logs 'sample.txt'
Set-Content $sample 'hello'
$verbs = @(Invoke-Bounded 60 { param($Dir) (New-Object -ComObject Shell.Application).Namespace($Dir).ParseName('sample.txt').Verbs() | ForEach-Object { $_.Name -replace '&', '' } } @($logs))
Write-Host "Explorer's classic menu for a .txt file: $($verbs -join ', ')"
Assert ($verbs -contains 'Edit with NotepadEX') 'Explorer lists "Edit with NotepadEX" for a .txt file'
Assert (@($verbs -eq 'Edit with NotepadEX').Count -eq 1) 'Explorer lists it once'
Assert (Test-Path "$dir\notepadex_shell.dll") 'notepadex_shell.dll is installed'
Assert (Test-Path "$dir\notepadex-terminal.exe") 'notepadex-terminal.exe is installed'
Assert ((Get-MenuCert).Count -eq 1) 'one NotepadEX certificate in Trusted People (the older one was removed)'
if ($win11) {
    $package = Wait-MenuPackage 1
    Assert ($package.Count -eq 1) "the Windows 11 context menu package is registered ($package)"
    # Explorer creates the command out of process, from the package; so does this.
    $title, $icon = Invoke-Bounded 60 {
        Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
[ComImport, Guid("a08ce4d0-fa25-44ab-b57c-c7b1c323e0b9"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
public interface INexExplorerCommand {
    [PreserveSig] int GetTitle(IntPtr items, out IntPtr title);
    [PreserveSig] int GetIcon(IntPtr items, out IntPtr icon);
}
public static class NexMenu {
    static string Take(int hr, IntPtr p) {
        Marshal.ThrowExceptionForHR(hr);
        try { return Marshal.PtrToStringUni(p); } finally { Marshal.FreeCoTaskMem(p); }
    }
    public static string[] Query() {
        var type = Type.GetTypeFromCLSID(new Guid("A3BFED4C-3DA3-40BE-9315-A922F7809F00"), true);
        var command = (INexExplorerCommand)Activator.CreateInstance(type);
        IntPtr p;
        var title = Take(command.GetTitle(IntPtr.Zero, out p), p);
        var icon = Take(command.GetIcon(IntPtr.Zero, out p), p);
        Marshal.ReleaseComObject(command);
        return new[] { title, icon };
    }
}
'@
        [NexMenu]::Query()
    }
    Assert ($title -eq 'Edit with NotepadEX') "the Windows 11 menu command says `"$title`""
    Assert ($icon -eq "$dir\notepadex.exe,0") "the Windows 11 menu command shows the NotepadEX icon ($icon)"
    Assert (Test-ClassicHidden) 'the classic entry is hidden, so the entry is not shown twice'

    # A registration that fails must leave the classic entry visible and say why.
    $script = "$dir\context-menu.ps1"
    $empty = Join-Path $logs 'no-package'
    New-Item -ItemType Directory -Force $empty | Out-Null
    Clear-MenuStatus
    powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $script register -Folder $empty
    $status = Wait-MenuStatus
    Assert ($status -match 'failed: ') "a failed registration is reported ($status)"
    Assert (-not (Test-ClassicHidden)) 'the classic entry is visible after a failed registration'
    Clear-MenuStatus
    powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $script register
    $status = Wait-MenuStatus
    Assert ($status -match '^\S+ ok') "registering again repairs it ($status)"
} else {
    Write-Host 'skipped: the Windows 11 context menu package (this is not Windows 11)'
}

Write-Host '== the finish page ticks =='
$env:NEX_NO_SETTINGS = '1'
# The same command line the finish page runs.
Start-Process cmd.exe -Wait -WindowStyle Hidden -ArgumentList "/d /s /c `"`"$dir\associate.cmd`" .md .txt`""
foreach ($ext in '.md', '.txt') {
    $progid = (Get-ItemProperty "HKCU:\Software\Classes\$ext").'(default)'
    Assert ($progid -eq "NotepadEX$ext") "$ext points at NotepadEX$ext for this user"
}

Write-Host '== repair =='
Clear-MenuStatus
# v: from this package. Otherwise Windows Installer looks for the one that was
# installed, which the updater had downloaded and which is gone by now.
Invoke-Msi @('/fav', "`"$Msi`"") 'repair.log'
Assert (Test-Path "$dir\notepadex.exe") 'notepadex.exe is still installed'
Assert ((Get-Installed).Count -eq 1) 'still one entry in Installed apps'
Test-StartMenuIcon
Write-Host "context menu after the repair: $(Wait-MenuStatus)"
Test-Commands $true 'a repair'

Write-Host '== remove =='
Invoke-Msi @('/x', "`"$Msi`"") 'remove.log'
Assert (-not (Test-Path $dir)) 'the install folder is gone'
Assert (-not (Test-Path "$env:ProgramData\Microsoft\Windows\Start Menu\Programs\NotepadEX.lnk")) 'the Start menu shortcut is gone'
Test-Commands $false 'removed'
Assert ((Get-RawUserPath) -eq $userPath) "the user's PATH is as it was before"
Assert (-not (Test-Path 'HKLM:\Software\Classes\NotepadEX.md')) 'the .md file type is gone'
Assert (-not (Test-Path 'HKLM:\Software\Classes\NotepadEX.rust')) 'the .rs file type is gone'
Assert (-not (Test-Path 'HKLM:\Software\NotepadEX')) 'the Default apps registration is gone'
Assert ((Get-Installed).Count -eq 0) 'no entry in Installed apps'
Assert (-not (Test-Path -LiteralPath $classicMenu)) 'the classic context menu entry is gone'
Assert ((Wait-MenuPackage 0 -AllUsers).Count -eq 0) 'the Windows 11 context menu package is gone'
Show-MenuLogs
if ($win11) {
    $deadline = (Get-Date).AddSeconds(30)
    while ((Test-ClassicHidden) -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 500 }
    Assert (-not (Test-ClassicHidden)) 'nothing is left that would hide the classic entry of a later install'
}
Assert ((Get-MenuCert).Count -eq 0) 'the NotepadEX certificate is gone from Trusted People'
Remove-Item 'HKCU:\Software\Classes\.md', 'HKCU:\Software\Classes\.txt' -Recurse -ErrorAction SilentlyContinue

Write-Host '== back to the older version =='
Invoke-Msi @('/i', "`"$Msi`"") 'install-before-back.log'
$refused = $false
try { Invoke-Msi @('/i', "`"$Older`"") 'older-refused.log' } catch { $refused = $true; $stop = $false }
Assert ($refused -and (Get-Installed)[0].DisplayVersion -ne $olderVersion) 'an older package does not replace a newer version by itself'
# As NotepadEX does it after an update that did not start (update/install.rs).
Invoke-Msi @('/i', "`"$Older`"", 'NEX_GO_BACK=1', 'REINSTALLMODE=amus') 'back.log'
Assert ((Get-Installed).Count -eq 1 -and (Get-Installed)[0].DisplayVersion -eq $olderVersion) "back at $olderVersion"
Assert (Test-Path (Join-Path $dir 'notepadex.exe')) 'the program is there after going back'
Invoke-Msi @('/x', "`"$Older`"") 'remove-older.log'

Write-Host '== without the commands, and with them from the command line =='
# Waits for the background registration each time, as it uses the installed files.
function Invoke-Install([string[]]$Arguments, [string]$Log) {
    Clear-MenuStatus
    Invoke-Msi $Arguments $Log
    Write-Host "context menu: $(Wait-MenuStatus)"
}
Invoke-Install @('/i', "`"$Older`"") 'install-off.log'
Invoke-Install @('/i', "`"$Msi`"") 'upgrade-off.log'
Test-Commands $false 'an update of who does not have the commands'
Invoke-Msi @('/x', "`"$Msi`"") 'remove-off.log'
Invoke-Install @('/i', "`"$Msi`"", 'NEX_CLI=1') 'install-cli.log'
Test-Commands $true 'installed with NEX_CLI=1'
Set-Commands 'off'
Test-Commands $false 'turned off in Preferences'
Invoke-Install @('/i', "`"$Msi`"") 'upgrade-turned-off.log'
Test-Commands $false 'an update of who turned the commands off'
Invoke-Msi @('/x', "`"$Msi`"") 'remove-cli.log'

Write-Host '== installed by winget =='
function Get-InstalledBy { [Microsoft.Win32.Registry]::GetValue('HKEY_LOCAL_MACHINE\Software\NotepadEX', 'InstalledBy', $null) }
# The switch that winget adds comes from the manifest.
$manifest = Get-Content -Raw (Join-Path $PSScriptRoot '../../packaging/winget/New-WingetManifests.ps1')
$switch = [regex]::Match($manifest, '(?m)^  Custom: (\S+)').Groups[1].Value
Assert ($switch -eq 'NEX_INSTALLED_BY=winget') "the winget manifest says who installs ($switch)"
Invoke-Install @('/i', "`"$Msi`"", $switch) 'install-winget.log'
Assert ((Get-InstalledBy) -eq 'winget') 'the installation remembers winget'
Invoke-Msi @('/fav', "`"$Msi`"") 'repair-winget.log'
Assert ((Get-InstalledBy) -eq 'winget') 'a repair keeps that'
# An update that is ready, as one from before: winget's copy leaves it alone.
$env:NOTEPADEX_CONFIG_DIR = Join-Path $logs 'config'
$updates = Join-Path $env:NOTEPADEX_CONFIG_DIR 'updates'
New-Item -ItemType Directory -Force $updates | Out-Null
$ready.ready.file = $Msi
[IO.File]::WriteAllText("$updates\state.json", ($ready | ConvertTo-Json))
New-Item -ItemType File "$updates\nothing" | Out-Null
Copy-Item "$dir\notepadex.exe" "$updates\notepadex-helper.exe"
$p = Start-Process "$updates\notepadex-helper.exe" -Wait -PassThru -RedirectStandardInput "$updates\nothing" -ArgumentList '--finish-update', "`"$dir\notepadex.exe`""
$state = Get-Content -Raw "$updates\state.json" | ConvertFrom-Json
Assert ($p.ExitCode -eq 1 -and $null -eq $state.ready -and -not (Test-Path "$updates\install.log")) "the updater does not touch winget's copy"
Remove-Item Env:NOTEPADEX_CONFIG_DIR
Remove-Item -Recurse (Join-Path $logs 'config') -ErrorAction SilentlyContinue
Invoke-Msi @('/x', "`"$Msi`"") 'remove-winget.log'
Invoke-Install @('/i', "`"$Older`"", $switch) 'install-older-winget.log'
Invoke-Install @('/i', "`"$Msi`"") 'by-hand-over-winget.log'
Assert (-not (Get-InstalledBy)) "a package that is run by hand over winget's copy updates itself again"
Invoke-Msi @('/x', "`"$Msi`"") 'remove-by-hand.log'

if ($Released) {
    Write-Host '== upgrade the newest release =='
    Clear-MenuStatus
    Invoke-Msi @('/i', "`"$Released`"") 'install-released.log'
    Write-Host "installed $((Get-Installed)[0].DisplayVersion), $(Wait-MenuStatus)"
    # Up to 0.6.7 every install had the commands, on the system PATH. An
    # update keeps them.
    $had = (Test-OnPath 'Machine') -or (Test-OnPath 'User')
    Clear-MenuStatus
    Invoke-Msi @('/i', "`"$Msi`"") 'upgrade-released.log'
    Test-ScriptsRun 'an update of the newest release'
    Test-Commands $had "an update of the newest release (it had the commands: $had)"
    Assert ((Get-Installed).Count -eq 1) "one entry in Installed apps, $((Get-Installed)[0].DisplayVersion)"
    Test-StartMenuIcon
    Write-Host "context menu after the upgrade: $(Wait-MenuStatus)"
    Invoke-Msi @('/x', "`"$Msi`"") 'remove-upgraded.log'
    Assert (-not (Test-Path $dir)) 'the install folder is gone'
    Test-Commands $false 'removed after the update'
    Assert ((Wait-MenuPackage 0 -AllUsers).Count -eq 0) 'the Windows 11 context menu package is gone'
}
if ($failures) { Exit-Failed }
Write-Host 'The installer passed.'
