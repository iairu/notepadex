@echo off
rem Makes NotepadEX the current user's default app for the given file types.
rem
rem   associate.cmd .md .txt
rem
rem The installer runs this from its finish page for each ticked file type.
rem The file types themselves (NotepadEX.md, NotepadEX.txt) are registered by
rem the installer for the whole computer; this only points the user at them.
rem
rem Windows 10 and 11 protect a default the user has already picked (the
rem UserChoice key) and no program may replace it. When that is the case the
rem script opens Settings on the NotepadEX page, where one click confirms it.
setlocal EnableExtensions
set "confirm="

:next
if "%~1"=="" goto done
set "ext=%~1"
set "progid=NotepadEX%ext%"
reg add "HKCU\Software\Classes\%ext%" /ve /d "%progid%" /f >nul 2>&1
reg add "HKCU\Software\Classes\%ext%\OpenWithProgids" /v "%progid%" /t REG_NONE /f >nul 2>&1
set "choice="
for /f "tokens=2,*" %%A in ('reg query "HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\%ext%\UserChoice" /v ProgId 2^>nul ^| find /i "ProgId"') do set "choice=%%B"
if defined choice if /i not "%choice%"=="%progid%" set "confirm=1"
shift
goto next

:done
rem The new defaults' icons, without waiting for Explorer to notice.
if exist "%SystemRoot%\System32\ie4uinit.exe" "%SystemRoot%\System32\ie4uinit.exe" -show >nul 2>&1
if defined confirm if not defined NEX_NO_SETTINGS start "" "ms-settings:defaultapps?registeredAppMachine=NotepadEX"
exit /b 0
