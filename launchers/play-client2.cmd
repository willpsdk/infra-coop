@echo off
rem Launches a SECOND INFRA process on this machine as a network client.
rem Start the host first and get a map running (map infra_ee_hallway).
pushd "%~dp0.." || exit /b 1
python infra_mp.py client %*
set "result=%errorlevel%"
popd
echo.
pause
exit /b %result%
