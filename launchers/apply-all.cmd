@echo off
rem Applies the optional split-screen patches too. Split-screen still does
rem not work (it crashes in client.dll); this is for experimenting only.
pushd "%~dp0.." || exit /b 1
python infra_mp.py apply --all %*
set "result=%errorlevel%"
popd
echo.
pause
exit /b %result%
