@echo off
rem `notepadex`, and `nex` for short (the same file, installed as nex.cmd),
rem in cmd and PowerShell: the bin folder is on PATH. `nex .` opens the folder
rem as the project.
start "" "%~dp0..\notepadex.exe" %*
