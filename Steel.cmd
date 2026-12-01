@echo off
rem Opens the VIctory LITE Steel launcher (launcher\Steel.ps1).
start "" powershell.exe -NoProfile -STA -ExecutionPolicy Bypass -WindowStyle Hidden -File "%~dp0launcher\Steel.ps1" %*
