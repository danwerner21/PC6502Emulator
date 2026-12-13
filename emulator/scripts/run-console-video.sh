#!/usr/bin/env bash
set -euo pipefail

# Starts the emulator's serial console AND the memory-mapped video card's
# web viewer as ONE on-demand Machine instance -- console (stdin/stdout)
# and video (HTTP+WS) observe the same running CPU/bus, sharing one process.
#
# This project has a standing rule against always-on daemons for interactive
# tools (a console-less background instance isn't useful and just squats the
# port): this script is meant to be run in the foreground, for as long as a
# human wants a session, and exited with Ctrl-] like the plain console
# path in QUICKSTART.md. It does not background itself or leave anything
# running after it exits.
#
# Usage:
#   scripts/run-console-video.sh [config-file]
#
# Defaults to config/default.toml (rom_bank="base", ACIA/serial console --
# DOS/65 and the monitor stay on serial by design; the video card is a
# separate, additive output path used only by applications that drive it
# directly, e.g. WYRMHOLD). At the Supermon prompt (blocks silently on
# input, no spontaneous '>'), type "G FB9A" to run the IDE boot loader and
# reach DOS/65's A> prompt (see QUICKSTART.md's Video section for why, and
# for the known title-screen keyboard-input limitation). Then run WYRMHOLD;
# its direct-VRAM rendering goes straight to the video card and will appear
# at the URL printed below.

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
CRATE_DIR="$(dirname "$SCRIPT_DIR")"
CONFIG_FILE="${1:-$CRATE_DIR/config/default.toml}"

# Reliable non-CIFS build target-dir (see scripts/ensure-local-cargo-target.sh
# and QUICKSTART.md Troubleshooting) -- safe/cheap to re-run every launch.
bash "$SCRIPT_DIR/ensure-local-cargo-target.sh" >/dev/null

cd "$CRATE_DIR"
echo "Config: $CONFIG_FILE"
echo "Video will be served per that config's video_addr (default 0.0.0.0:8090 -- browse to this host's real IP/hostname, not 127.0.0.1, from a remote machine)."
echo "Console is this terminal: at the Supermon prompt type 'G FB9A' to reach A>, then run WYRMHOLD."
echo "Ctrl-] exits the whole session (console + video). Ctrl-C/Ctrl-D go to DOS/65."
echo

exec cargo run --release -- --config "$CONFIG_FILE" --video
