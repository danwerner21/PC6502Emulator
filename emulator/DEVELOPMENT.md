# PC6502 Emulator: Development Notes

For running and configuring the emulator, see [QUICKSTART.md](QUICKSTART.md).
This file covers building, testing, releases and implementation details.

## Building

- **Rust:** current stable (`rustup update stable`). The emulator uses no
  system libraries beyond the Rust standard library. It runs on Linux and
  Windows; on Windows the console uses crossterm's `windows` feature.
- **Firmware tools** (`ca65`, `ld65`, `srec_cat`): only needed to rebuild the
  ROM or DOS/65. Their sources are in the
  [6x0x-DOS65 repository](https://github.com/danwerner21/6x0x-DOS65)
  (`6502PC_firmware/`, outputs in `bin/6502PC/`). Pre-built copies of
  `rom.hex` and `pcdos65.s19` are in `disk_image/`.

```
cd emulator
cargo build --release
cargo run --release -- --help
```

`scripts/run-console-video.sh [config]` runs the emulator with `--video`
through cargo. It also runs `ensure-local-cargo-target.sh` first (see
[Building on a CIFS share](#building-on-a-cifs-share)).

## Tests

```
cd emulator
cargo test
```

- The tests load `disk_image/rom.hex` and `disk_image/disk.img` from the
  crate. `PC6502_ROM_HEX` and `PC6502_DISK_IMG` point them at other files.
  A missing file fails the test with its path.
- `tests/m1` to `tests/m8` are the milestone gate tests: serial, MMU, XT-IDE,
  DOS/65 boot, disk I/O, RTC and config, video core, and the video front end.
  They run the real ROM and disk image rather than synthetic fixtures.
- The M4 and M5 tests boot DOS/65 all the way, and the wyrmhold tests run a
  real program; each takes 15 to 20 seconds.
- `tests/config_load.rs` covers config parsing and path resolution, including
  a check that `config/default.toml` points at files that exist.
- From a git worktree, `disk_image/` may be missing; set `PC6502_DISK_IMG`
  and `PC6502_ROM_HEX` to absolute paths.

**Known failure:** `wyrmhold_settle_loop_completes_but_title_cannot_dismiss_pending_disk_img_fix`
pins the stale-driver failure mode of `disk.img` (see
[Boot image and driver versions](#boot-image-and-driver-versions)) and has
failed since commit `f6ce078` changed the ROM it loads. CI skips it until it
is updated.

## CI and releases

`.github/workflows/ci.yml` runs on pushes to `main`, pull requests, manual
runs and `v*` tags:

1. **Test:** `cargo test --locked` on Ubuntu 22.04 and Windows.
2. **Package:** release builds for `linux-x86_64` and `windows-x86_64`,
   assembled by `scripts/package-release.sh`. Each package is started from
   outside its own folder, to check that it finds its config, ROM, disk and
   boot image. On Windows it also checks that the exe has its embedded
   resources and that the shortcut script makes working shortcuts. The
   archives are kept as workflow artifacts.
3. **Release:** for a `v*` tag only, a GitHub Release with both archives.

The Windows build links the C runtime statically, so users don't need the
Visual C++ Redistributable. `--locked` means `Cargo.lock` must be up to date
before pushing.

### Windows icon and shortcuts

- `assets/pc6502.ico` is the program icon (16 to 256 px). It is drawn by
  `assets/make-icon.py` (needs Pillow): edit the script and run
  `python3 make-icon.py pc6502.ico preview.png` in `assets/` to change it.
- `build.rs` embeds the icon and version details (product name, copyright)
  into `emulator.exe` with the `winresource` crate. It only does this when
  building on Windows, because it needs the Windows SDK's resource compiler;
  Linux builds and cross-checks from Linux skip it.
- `windows/Create Desktop Shortcuts.cmd` runs `windows/create-shortcuts.ps1`,
  which makes the two desktop shortcuts. The package script puts the `.cmd`
  in the package root and the `.ps1` in `tools/`, converting both to CRLF.

`package-release.sh` builds this layout, which the default-config search
relies on:

```
pc6502-emulator-<version>-<os>/
  emulator[.exe]
  config/default.toml      disk_image rewritten to ../disk_image/DOS65_6502PC.IMG
  disk_image/rom.hex, pcdos65.s19, DOS65_6502PC.IMG
  QUICKSTART.md, LICENSE
  Create Desktop Shortcuts.cmd, tools/create-shortcuts.ps1     (Windows only)
```

To release, tag the commit (`v1.2.3`) and push the tag. The tag must point
at a commit whose workflow is the one you want to run.

## Implementation notes

### Boot image and driver versions

DOS/65 programs call the banked driver through FARCALL; the dispatcher at
task 1 `$C000` routes each function number. The driver lives in the disk's
boot area (LBA 0-59), which the real machine writes by loading
`pcdos65.s19` and running the ROM's WBOOT.

The boot areas of the `.IMG` files hold an older driver build that lacks
the video-console and keyboard functions (wyrmhold's FC_CHRIN, LOCATE,
COLOR...). The 6x0x-DOS65 Makefiles only copy files into the image with
`cpmcp`; nothing rewrites its boot tracks. So `boot_image` copies
`pcdos65.s19` into the boot area in memory at startup, as WBOOT would,
without changing the image file.

### Console routing

DOS/65's console functions 0-3 go through `DFT_CONSOLE`, which adds the
zero-page `CONSOLE` byte (`$3A`) to the function number: `$04` is the serial
port, `19` the video console and PS/2 keyboard. The base ROM bank sets `$04`;
the video bank sets `19` and boots automatically.

Programs such as wyrmhold call the video-console functions (19 and up)
directly, so their keyboard input always comes from the PS/2 keyboard,
whatever `CONSOLE` says.

If the ROM banner appears on the serial console but DOS/65's own output
does not, check that the task-1 driver copy at physical `$10000-$115B0` is
present (non-zero) and that `CONSOLE` is `$04`.

### Disk layout

- LBA 0-59: boot area (loader at `$0800`, kernel at `$1000-$3070`, driver at
  `$4000-$55B0`).
- LBA 60-255: rest of the reserved system tracks, filled with `$E5`.
- LBA 256 (`$0100`): the CP/M-style directory. Tools that scan from LBA 0
  for directory entries will miss it.
- The image covers drive A only (16,640 sectors). Drive B (LBA
  `$4100-$81FF`) is past the end of the file: writes there extend the disk in
  memory but are not saved.

### Monitor boot command

The monitor's `B` command runs the ROM's `BOOT` routine, the same 60-sector
loader the video ROM bank runs automatically. Older notes use `G FB9A`; that
is `BOOT`'s address in the current base-bank build and changes when the ROM
is reassembled, so use `B`.

## Building on a CIFS share

On a CIFS mount (such as `/mnt/fileserver`, `cache=strict,actimeo=1`), cargo
fails now and then with `could not execute process ... (never executed)` /
`Invalid argument (os error 22)`. It happens when a freshly written binary
is executed (or even copied) shortly after cargo writes `target/`. It is
intermittent: delays, `sync` or splitting build and run don't reliably avoid
it.

The fix is to keep build output on local disk. Run once per machine and
checkout:

```
bash emulator/scripts/ensure-local-cargo-target.sh
```

It writes the git-ignored `emulator/.cargo/config.toml` with `build.target-dir`
set to `${XDG_CACHE_HOME:-$HOME/.cache}/pc6502-emulator/cargo-target-<hash>`.
The hash comes from the crate's path, so each worktree gets its own build
folder. Sources are still read from the share.

This has to be a generated file because `.cargo/config.toml` does not expand
`~` or `${VAR}`, so no committed path can suit every user. When the share is
used from more than one machine, the file reflects whichever machine ran the
script last; re-run it if builds start failing with this error again. The
script is idempotent.
