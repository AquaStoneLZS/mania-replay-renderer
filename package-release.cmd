@echo off
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0tools\package-release.ps1" %*
exit /b %ERRORLEVEL%
