@echo off
rem Warp for Windows (experimental, untested on real Windows): runs setup.ps1.
rem Warp is a fork of larp (https://github.com/larpcity/larp), GPL-3.0-or-later.
rem Arguments go to setup.ps1, for example: setup.bat -GameDir "D:\Games\YourGame"
setlocal
title Warp setup (Windows, experimental)
powershell.exe -NoProfile -STA -ExecutionPolicy Bypass -File "%~dp0setup.ps1" %*
set "RC=%ERRORLEVEL%"
echo.
pause
exit /b %RC%
