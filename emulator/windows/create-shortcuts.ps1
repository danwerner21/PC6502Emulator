# Creates desktop shortcuts for the PC6502 emulator in the folder above this
# one (the unpacked release). Run by "Create Desktop Shortcuts.cmd"; run it
# again after moving the folder, since the shortcuts point at its location.
#
#   PC6502 Emulator          the serial console in a terminal window
#   PC6502 Emulator (Video)  the same, plus the video/keyboard/sound viewer
#                            opened in the default browser (--browser)
#
# -Desktop <folder> puts the shortcuts somewhere else (used by CI).

param([string]$Desktop = [Environment]::GetFolderPath('Desktop'))

$ErrorActionPreference = 'Stop'

$dir = Split-Path -Parent $PSScriptRoot
$exe = Join-Path $dir 'emulator.exe'
if (-not (Test-Path $exe)) {
    throw "emulator.exe was not found in $dir"
}

$shell = New-Object -ComObject WScript.Shell

function New-EmulatorShortcut([string]$Name, [string]$Arguments, [string]$Description) {
    $path = Join-Path $Desktop "$Name.lnk"
    $lnk = $shell.CreateShortcut($path)
    $lnk.TargetPath = $exe
    $lnk.Arguments = $Arguments
    # The emulator finds config\ beside emulator.exe, and DOS/65's disk writes
    # go to disk_image\ here, so start it in its own folder.
    $lnk.WorkingDirectory = $dir
    $lnk.IconLocation = "$exe,0"
    $lnk.Description = $Description
    $lnk.Save()
    Write-Host "Created: $path"
}

New-EmulatorShortcut 'PC6502 Emulator' '' 'PC6502 emulator: serial console'
New-EmulatorShortcut 'PC6502 Emulator (Video)' '--browser' 'PC6502 emulator with the video, keyboard and sound viewer in your browser'
