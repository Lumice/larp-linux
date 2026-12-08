@echo off
rem Warp for Windows (experimental, untested on real Windows): starts the game.
rem Warp is a fork of larp (https://github.com/larpcity/larp), GPL-3.0-or-later.
rem Run setup.bat once first. Options: larp-options.ini (larp.exe reads it itself).
rem Everything Warp writes stays in this folder: cache, data (saves) and logs.
rem Arguments go to larp.exe after its run command, for example: play.bat --console series-s
rem Follows upstream larp's Windows launchers (docs/launchers in the source).
setlocal
title Warp (Windows, experimental)
set "LARP_ROOT=%~dp0"
if "%LARP_ROOT:~-1%"=="\" set "LARP_ROOT=%LARP_ROOT:~0,-1%"

if exist "%LARP_ROOT%\game-dir.txt" goto :have_dir_file
echo ERROR: game-dir.txt not found. Run setup.bat first.
pause
exit /b 1
:have_dir_file

rem game-dir.txt is UTF-8 (written by setup.ps1): read it with code page 65001, then restore.
set "LARP_OLD_CP="
for /f "tokens=2 delims=:." %%c in ('chcp') do set /a "LARP_OLD_CP=%%c"
chcp 65001 >nul
set /p "LARP_GAME_DIR="<"%LARP_ROOT%\game-dir.txt"
if defined LARP_OLD_CP chcp %LARP_OLD_CP% >nul
set "LARP_GAME_DIR=%LARP_GAME_DIR:"=%"
if "%LARP_GAME_DIR:~-1%"=="\" set "LARP_GAME_DIR=%LARP_GAME_DIR:~0,-1%"
set "LARP_GAME_EXE=%LARP_GAME_DIR%\game_scarlett_master.exe"

if exist "%LARP_GAME_EXE%" goto :have_game
echo ERROR: game_scarlett_master.exe not found at:
echo   "%LARP_GAME_EXE%"
echo Run setup.bat again and pick the right folder.
pause
exit /b 1
:have_game

if not exist "%LARP_ROOT%\cache" mkdir "%LARP_ROOT%\cache"
if not exist "%LARP_ROOT%\data" mkdir "%LARP_ROOT%\data"
if not exist "%LARP_ROOT%\logs" mkdir "%LARP_ROOT%\logs"

set "LARP_CACHE_DIR=%LARP_ROOT%\cache"
set "LARP_DATA_DIR=%LARP_ROOT%\data"
rem The DirectStorage disk store's cap (larp's own default is 256 GB), as the Linux launcher sets it.
if not defined LARP_DSTORAGE_CACHE_GB set "LARP_DSTORAGE_CACHE_GB=64"

set "LARP_LOG=%LARP_ROOT%\logs\play.log"
if exist "%LARP_LOG%" move /y "%LARP_LOG%" "%LARP_ROOT%\logs\play-previous.log" >nul

echo Starting Warp (Windows, EXPERIMENTAL and untested on real Windows)...
echo Game:     "%LARP_GAME_DIR%"
echo Data:     "%LARP_DATA_DIR%"
echo Cache:    "%LARP_CACHE_DIR%"
echo Log:      "%LARP_LOG%"
echo In-game:  F10 = Warp menu, F9 = performance panel, Alt+Enter = fullscreen
echo The first start compiles the game's shaders and takes much longer.
echo.

pushd "%LARP_ROOT%"
"%LARP_ROOT%\bin\larp.exe" run "%LARP_GAME_EXE%" --execute %* -- -skipToIIS > "%LARP_LOG%" 2>&1
set "RC=%ERRORLEVEL%"
popd
echo [larp exited with code %RC%]>> "%LARP_LOG%"
if "%RC%"=="0" exit /b 0
echo larp.exe exited with code %RC%. The log is "%LARP_LOG%"
echo To report a problem, run "bin\larp.exe zip-logs" in this folder and attach the zip it makes.
pause
exit /b %RC%
