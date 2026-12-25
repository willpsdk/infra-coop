@echo off
rem Double-click wrapper for infra_mp.py status
pushd "%~dp0.." || exit /b 1
python infra_mp.py status %*
set "result=%errorlevel%"
popd
echo.
pause
exit /b %result%
