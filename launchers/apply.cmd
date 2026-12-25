@echo off
rem Double-click wrapper for infra_mp.py apply
pushd "%~dp0.." || exit /b 1
python infra_mp.py apply %*
set "result=%errorlevel%"
popd
echo.
pause
exit /b %result%
