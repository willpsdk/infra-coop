@echo off
setlocal
set "STEAM="
for /f "tokens=2,*" %%A in ('reg query "HKCU\Software\Valve\Steam" /v SteamPath 2^>nul') do set "STEAM=%%B"
if not defined STEAM (
    echo Steam was not found on this PC.
    pause
    exit /b 1
)
set "STEAM=%STEAM:/=\%"
set "GAME="
call :look "%STEAM%"
if exist "%STEAM%\steamapps\libraryfolders.vdf" (
    for /f "usebackq tokens=1,*" %%A in ("%STEAM%\steamapps\libraryfolders.vdf") do if /i "%%~A"=="path" call :look %%B
)
if not defined GAME (
    echo INFRA was not found in any Steam library.
    pause
    exit /b 1
)
start "" /d "%GAME%" "%GAME%\infra.exe" -allowmultiple -windowed -w 960 -h 540
exit /b 0

:look
if defined GAME exit /b
set "LIB=%~1"
set "LIB=%LIB:\\=\%"
if exist "%LIB%\steamapps\common\infra\infra.exe" set "GAME=%LIB%\steamapps\common\infra"
exit /b
