#!/usr/bin/env bash
set -euo pipefail

# Assemble a ready-to-run release folder and archive it.
#
# Usage:
#   scripts/package-release.sh <binary> <name> <out-dir>
#
#   <binary>   the built emulator executable (emulator or emulator.exe)
#   <name>     folder/archive name, e.g. pc6502-emulator-v0.1.0-linux-x86_64
#   <out-dir>  where to put the folder and the archive
#
# Layout of the result (what Config::load's default-config search expects:
# config/ beside the executable, paths in default.toml relative to config/):
#
#   <name>/
#     emulator[.exe]
#     config/default.toml        disk_image rewritten to the bundled image
#     disk_image/rom.hex
#     disk_image/pcdos65.s19
#     disk_image/DOS65_6502PC.IMG
#     QUICKSTART.md
#     LICENSE
#     Create Desktop Shortcuts.cmd   Windows only, with tools/create-shortcuts.ps1
#
# Archive: <name>.zip when the binary ends in .exe, otherwise <name>.tar.gz.
# Used by .github/workflows/ci.yml on both the Linux and Windows runners
# (Git Bash on Windows); runnable by hand on Linux too.

BIN="$1"
NAME="$2"
OUT="$3"

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
CRATE_DIR="$(dirname "$SCRIPT_DIR")"
REPO_DIR="$(dirname "$CRATE_DIR")"

# The disk image default.toml boots from, as a path relative to config/.
DISK_SRC="$REPO_DIR/DOS65_6502PC.IMG"

mkdir -p "$OUT"
OUT="$(cd "$OUT" && pwd)"
PKG="$OUT/$NAME"
rm -rf "$PKG"
mkdir -p "$PKG/config" "$PKG/disk_image"

cp "$BIN" "$PKG/"
cp "$CRATE_DIR/disk_image/rom.hex" "$CRATE_DIR/disk_image/pcdos65.s19" "$PKG/disk_image/"
cp "$DISK_SRC" "$PKG/disk_image/"
cp "$CRATE_DIR/QUICKSTART.md" "$REPO_DIR/LICENSE" "$PKG/"

# Windows only: the desktop-shortcut script. Batch files need CRLF line
# endings to run reliably, and CI checks the repo out with LF.
case "$BIN" in
    *.exe)
        mkdir -p "$PKG/tools"
        sed 's/\r*$/\r/' "$CRATE_DIR/windows/Create Desktop Shortcuts.cmd" > "$PKG/Create Desktop Shortcuts.cmd"
        sed 's/\r*$/\r/' "$CRATE_DIR/windows/create-shortcuts.ps1" > "$PKG/tools/create-shortcuts.ps1"
        ;;
esac

# In the source tree the disk image sits two folders above config/; in the
# package it sits in disk_image/ with the ROM. Rewrite just that one key.
sed -E 's#^disk_image = .*#disk_image = "../disk_image/DOS65_6502PC.IMG"#' \
    "$CRATE_DIR/config/default.toml" > "$PKG/config/default.toml"
grep -q '^disk_image = "../disk_image/DOS65_6502PC.IMG"$' "$PKG/config/default.toml" \
    || { echo "package-release: failed to rewrite disk_image in default.toml" >&2; exit 1; }

# Every path the packaged config names must exist inside the package.
for key in rom_hex boot_image disk_image; do
    rel="$(sed -nE "s#^$key = \"(.*)\"#\1#p" "$PKG/config/default.toml")"
    [ -n "$rel" ] && [ -f "$PKG/config/$rel" ] \
        || { echo "package-release: $key -> '$rel' missing from package" >&2; exit 1; }
done

cd "$OUT"
case "$BIN" in
    *.exe)
        rm -f "$NAME.zip"
        if command -v 7z >/dev/null; then
            7z a -tzip "$NAME.zip" "$NAME" >/dev/null
        else
            powershell -NoProfile -Command "Compress-Archive -Path '$NAME' -DestinationPath '$NAME.zip'"
        fi
        echo "$OUT/$NAME.zip"
        ;;
    *)
        tar -czf "$NAME.tar.gz" "$NAME"
        echo "$OUT/$NAME.tar.gz"
        ;;
esac
