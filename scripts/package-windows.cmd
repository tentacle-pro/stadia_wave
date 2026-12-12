@echo off
setlocal
rem Use a process-scoped policy for the repository script on Parallels shares.
powershell.exe -NoLogo -NoProfile -ExecutionPolicy Bypass -File "%~dp0package-windows.ps1"
exit /b %ERRORLEVEL%
