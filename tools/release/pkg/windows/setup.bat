@echo off
rem larp-linux for Windows (experimental, untested on real Windows): runs setup.ps1.
rem Arguments go to setup.ps1, for example: setup.bat -GameDir "D:\Games\GTA VI"
setlocal
title larp-linux setup (Windows, experimental)
powershell.exe -NoProfile -STA -ExecutionPolicy Bypass -File "%~dp0setup.ps1" %*
set "RC=%ERRORLEVEL%"
echo.
pause
exit /b %RC%
