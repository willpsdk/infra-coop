@echo off
title INFRA Co-op
if not exist "%~dp0files\setup.ps1" goto zip
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0files\setup.ps1"
goto end
:zip
echo.
echo   The zip has to be extracted first.
echo   Right-click the zip, choose "Extract All", then open the new folder
echo   and double-click Install there.
:end
echo.
pause
