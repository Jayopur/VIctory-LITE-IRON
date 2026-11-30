@echo off
rem Opens the VIctory LITE launcher window (launcher\Launcher.ps1).
start "" powershell.exe -NoProfile -STA -ExecutionPolicy Bypass -WindowStyle Hidden -File "%~dp0launcher\Launcher.ps1" %*
