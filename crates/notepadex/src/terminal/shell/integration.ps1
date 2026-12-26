# NotepadEX's terminal: marks each prompt, command and result (OSC 133) and
# says which folder the shell is in. Read after the profile, for
# PowerShell 7 and Windows PowerShell.
if (-not (Test-Path variable:global:__NexPrompt)) {
    if ($env:NOTEPADEX_RESTRICTED) {
        # its file is closed in Restricted Mode
        try { Set-PSReadLineOption -HistorySaveStyle SaveNothing } catch { }
    }
    $Global:__NexPrompt = $function:prompt
    $Global:__NexLast = -1
    $Global:__NexStarted = $false

    function Global:__NexEscape([string]$s) {
        [regex]::Replace($s, '[\x00-\x1f;\\]', { param($m) '\x{0:x2}' -f [int][char]$m.Value })
    }

    function Global:prompt {
        $ok = $global:?
        $code = $global:LASTEXITCODE
        $e = [char]27
        $a = [char]7
        $out = ''
        $h = Get-History -Count 1
        $id = if ($h) { $h.Id } else { -1 }
        if ($Global:__NexStarted -or ($id -ne $Global:__NexLast -and $Global:__NexLast -ne -1)) {
            $result = if ($ok) { 0 } elseif ($code) { $code } else { 1 }
            $out += "$e]133;D;$result$a"
        }
        $Global:__NexStarted = $false
        $Global:__NexLast = if ($id -eq -1) { 0 } else { $id }
        if ($pwd.Provider.Name -eq 'FileSystem') {
            $out += "$e]633;P;Cwd=$(__NexEscape $pwd.ProviderPath)$a"
        }
        $out += "$e]133;A$a"
        $global:LASTEXITCODE = $code
        # the prompt sees the command's own result
        if (-not $ok) { Write-Error 'failed' -ErrorAction Ignore }
        $out += -join (& $Global:__NexPrompt)
        $out += "$e]133;B$a"
        $global:LASTEXITCODE = $code
        $out
    }

    if (Test-Path function:PSConsoleHostReadLine) {
        $Global:__NexReadLine = $function:PSConsoleHostReadLine
        function Global:PSConsoleHostReadLine {
            $line = & $Global:__NexReadLine
            if ("$line".Trim()) {
                $e = [char]27
                $a = [char]7
                $Global:__NexStarted = $true
                [Console]::Write("$e]633;E;$(__NexEscape $line)$a$e]133;C$a")
            }
            $line
        }
    }
}
