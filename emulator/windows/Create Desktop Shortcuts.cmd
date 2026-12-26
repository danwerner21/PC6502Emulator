@echo off
rem Puts "PC6502 Emulator" shortcuts on your desktop for the emulator in this
rem folder. Run it again if you move the folder.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0tools\create-shortcuts.ps1"
echo.
pause
