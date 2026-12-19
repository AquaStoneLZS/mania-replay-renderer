@echo off
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0tools\build-all.ps1" %*
exit /b %ERRORLEVEL%
