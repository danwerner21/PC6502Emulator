# PC6502 Emulator: Quick Start

This guide covers running and configuring the emulator. For building it,
the test suite and how it works inside, see
[DEVELOPMENT.md](https://github.com/danwerner21/PC6502Emulator/blob/main/emulator/DEVELOPMENT.md).

## Starting the emulator

**From a release download:** unpack it and run `emulator.exe` (Windows) or
`./emulator` (Linux) in a terminal. You can start it from any folder; it
finds `config/default.toml` next to the program.

On Windows you can also double-click `emulator.exe`, or double-click
`Create Desktop Shortcuts.cmd` once to put two shortcuts on your desktop:
**PC6502 Emulator** (the serial console) and **PC6502 Emulator (Video)**
(the console plus the browser viewer, using `--browser`). The shortcuts
point at the unpacked folder; run the script again if you move it.

**From source:** with the [Rust toolchain](https://rustup.rs/) installed:

```
cd emulator
cargo run --release
```

Add options after `--`, for example `cargo run --release -- --video`.

On startup the emulator prints a few status lines (config, ROM, disk, boot
image, clock), then the board's monitor shows its banner and a line of CPU
registers and waits for a command.

## Booting DOS/65

At the monitor, type **`B`** and press **Enter**. The board loads DOS/65 from
the disk and shows the `A>` prompt. Try `DIR` to list the disk.

## The serial console

Your terminal window is the PC6502's serial port.

- Each key goes to the board as you press it.
- **Ctrl-]** quits the emulator.
- Ctrl-C and Ctrl-D are passed to DOS/65, which uses them.
- The CPU runs in real time at the board's 2 MHz.

You can also pipe a script of keystrokes into the emulator. Send them after
the banner appears: like a real serial chip, the board discards anything that
arrives before it has set up its serial port.

## Video, keyboard, mouse and sound

DOS/65 itself uses the serial console. Programs that draw on the video card,
such as the games on the disk (`WYRMHOLD`, `VANGUARD`, `SKYWATCH` and
others), need the browser viewer:

```
emulator --browser
```

This starts the viewer and opens **http://localhost:8090** in your default
browser. Boot DOS/65 in the terminal as usual and start the program.
`--video` starts the viewer without opening a browser.

- **Keyboard:** click the picture and type. Keys go to the video console's
  PS/2 keyboard, not the serial console.
- **Mouse:** double-click the picture to capture the mouse; Esc releases it.
- **Sound:** browsers only play audio after you click or press a key on the
  page. The status bar shows "sound on" once it is running.
- **Joysticks:** game controllers connected to the computer running the
  browser become the sound card's two joysticks (stick or d-pad; buttons 1
  and 2 are fire A and B). Some browsers only offer controllers to pages
  from `localhost` or `https`, so use `localhost` when you can.
- **Snapshot:** http://localhost:8090/frame returns the current screen as a
  BMP image.

By default the viewer accepts connections from other machines on your
network: browse to this computer's name or IP address, port 8090
(`127.0.0.1` and `0.0.0.0` only work on this computer itself). To allow only
this computer, use `--video-addr 127.0.0.1:8090`.

### Running DOS/65 on the video screen

`--rom-bank video` starts the board from its video ROM bank. It boots
DOS/65 without waiting for `B`, and DOS/65 then uses the video card's screen
and the PS/2 keyboard as its console; the serial console goes quiet after
the banner. Use it with `--video`:

```
emulator --video --rom-bank video
```

## Disk and ROM images

The emulator uses three files, all in `disk_image/` in a release download:

| File               | What it is |
|--------------------|------------|
| `rom.hex`          | The board's 8 KiB boot ROM, including the monitor |
| `pcdos65.s19`      | DOS/65 and its drivers, as the real machine writes to the disk's boot area |
| `DOS65_6502PC.IMG` | The disk image: drive `A:` with DOS/65's files and programs |

The emulator copies `pcdos65.s19` into the disk's boot area in memory each
time it starts, as the real machine's boot-writer does. The image file itself
is not changed by this. The startup line `Boot image:` confirms it was
loaded. Keep `pcdos65.s19` set: the boot areas of the `.IMG` files hold an
older driver that lacks the video console and keyboard functions.

**Disk writes are saved.** Changes DOS/65 makes to the disk go straight into
the image file, as on a real drive. Keep a copy of the original image, or set
`disk_write_back = false` to keep changes in memory only.

**Newer images** are built in the
[6x0x-DOS65 repository](https://github.com/danwerner21/6x0x-DOS65), in
[`bin/6502PC/`](https://github.com/danwerner21/6x0x-DOS65/tree/main/bin/6502PC).
Replace all three files together so the drivers match the programs on the
disk.

## Options

| Option | What it does |
|--------|--------------|
| `-c`, `--config <file>` | Use this config file instead of `config/default.toml` |
| `--rom <file>` | ROM file (overrides `rom_hex`) |
| `--disk <file>` | Disk image (overrides `disk_image`) |
| `--boot-image <file>` | Boot image (overrides `boot_image`) |
| `--rom-bank base\|video` | ROM bank at power-on (overrides `rom_bank`) |
| `--video` | Start the browser viewer |
| `--video-addr <addr>` | Viewer address, such as `127.0.0.1:8090`; also turns on `--video` |
| `--browser` | Start the viewer and open it in the default browser |
| `--debug` | Print diagnostic heartbeat lines |
| `-h`, `--help` | List the options |
| `-V`, `--version` | Print the version |

## Configuration

Settings come from four places. Each overrides the one before it:

1. Built-in defaults
2. The config file
3. Environment variables
4. Command-line options

Without `--config`, the emulator looks for `config/default.toml` in the
current folder, then next to the program and up to three folders above it.
To change settings, copy `config/default.toml`, edit the copy and pass it
with `--config`. Every key is explained in the file; keys you leave out use
the built-in defaults.

**Paths in a config file are relative to the folder the config file is in,**
not the current folder. That is why `config/default.toml` says
`../disk_image/rom.hex`. Paths on the command line and in environment
variables are relative to the current folder.

The settings most people change:

| Key | Default | What it does |
|-----|---------|--------------|
| `rom_hex` | — | ROM file |
| `disk_image` | — | Disk image file. Without one, every disk read returns zeros and `B` fails |
| `boot_image` | — | S-record copied into the disk's boot area at startup |
| `disk_write_back` | `true` | `false` keeps DOS/65's disk writes in memory only; they are lost on exit |
| `rom_bank` | `"base"` | `"video"` boots DOS/65 automatically onto the video screen |
| `cpu_hz` | `2_000_000` | CPU speed in Hz; it also sets the sound card's pitch. `0` runs as fast as possible |
| `video_addr` | `"0.0.0.0:8090"` | Address of the browser viewer |
| `printer_output` | — | File that printer output is appended to. Unset means no printer |
| `rtc_policy` | `"host"` | `"host"` follows this computer's clock; `"fixed"` or `"epoch"` use `rtc_epoch` |
| `sound_io_base` | `0x230` | Sound card I/O port (its SW2 switch setting) |

The rest of the keys describe board details that are not settled yet, such
as the open-bus value and MMU power-on contents. Leave them as they are
unless you are matching a specific board.

Environment variables:

| Variable | Same as |
|----------|---------|
| `PC6502_ROM_HEX` | `rom_hex` |
| `PC6502_DISK_IMG` | `disk_image` |
| `PC6502_BOOT_IMAGE` | `boot_image` |
| `PC6502_VIDEO_ADDR` | `video_addr` |
| `PC6502_PRINTER` | `printer_output` |
| `PC6502_KBD_TRACE` | Set to `1` to print every keyboard scancode received from the browser |

## Troubleshooting

Start with the status lines the emulator prints when it starts. They show
which config file, ROM, disk and boot image it loaded.

**Nothing appears at all.** Look for `ROM: blank ($FF-filled)`. It means no
ROM was found: check `rom_hex` in your config, and remember that paths in a
config file are relative to the config file's folder.

**`B` does nothing, or the emulator stops after the banner.** Look at the
`Disk:` line. If it says `none`, the disk image was not found.

**DOS/65 starts but programs fail or crash.** Check the `Boot image:` line,
and make sure `pcdos65.s19` and the disk image come from the same build.

**Still stuck.** Run with `--debug`. The heartbeat lines show where the CPU
is. A program counter stuck near `$FFFF` means the ROM is blank. A counter
going round the same few addresses means the program is waiting for a device
that never answers.

**The browser viewer won't open.** Check the `Video:` line. If the address is
in use, the emulator says so and runs without the viewer; pick another port
with `--video-addr`. From another machine, use this computer's real name or
IP address.

**No sound.** Click the page once. Browsers block audio until you do.
