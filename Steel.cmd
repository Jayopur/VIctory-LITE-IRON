@echo off
rem VIctory LITE Steel: the only file to double-click. Opens the launcher (launcher\Steel.ps1).
if not exist "%~dp0launcher\Steel.ps1" (
  echo.
  echo  VIctory LITE Steel cannot find its files.
  echo.
  echo  Unzip the whole zip into a new folder first ^(right-click the zip, Extract All^),
  echo  then double-click Steel.cmd inside that folder. Running it from inside the zip does not work.
  echo.
  pause
  exit /b 1
)
start "" powershell.exe -NoProfile -STA -ExecutionPolicy Bypass -WindowStyle Hidden -File "%~dp0launcher\Steel.ps1" %*
