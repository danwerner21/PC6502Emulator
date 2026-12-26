# PC6502 Emulator

An emulator for the **PC6502**, a 65C02 single-board computer with ISA
expansion cards, running the **DOS/65** operating system. It runs the real,
unmodified ROM and DOS/65 disk images, so software behaves as it does on the
real board.

What it emulates:

- **CPU and memory:** W65C02S at the board's 2 MHz, with the paged MMU
- **Serial console:** 6551 ACIA, connected to your terminal window
- **Disk:** XT-IDE controller, backed by a disk image file
- **Real-time clock:** follows your computer's clock
- **Multi-I/O card:** PS/2 keyboard and mouse, plus a parallel printer port
- **Video card:** shown in a web browser
- **Sound card:** AY-3-8910 sound chip and two joysticks, through the browser

## Download

**[Download the latest release](https://github.com/danwerner21/PC6502Emulator/releases/latest)**

| System  | File                                   |
|---------|----------------------------------------|
| Windows | `pc6502-emulator-<version>-windows-x86_64.zip` |
| Linux   | `pc6502-emulator-<version>-linux-x86_64.tar.gz` |

Each download is ready to run, with the ROM and a DOS/65 boot disk included.
Nothing else needs to be installed.

## Quick start

1. Unpack the download anywhere.
2. Start the emulator:
   - Windows: double-click `emulator.exe`. To get desktop icons, double-click
     **`Create Desktop Shortcuts.cmd`** once (see below).
   - Linux: run `./emulator` in a terminal.
3. The monitor banner and a line of CPU registers appear. Type **`B`** and
   press **Enter** to boot DOS/65 from the disk.
4. At the `A>` prompt, try `DIR`.
5. Press **Ctrl-]** to quit. (Ctrl-C goes to DOS/65, which uses it.)

Your terminal is the PC6502's serial console. Changes DOS/65 makes to the disk
are saved to `disk_image/DOS65_6502PC.IMG`, the same as on a real drive.
Keep a copy of the original if you want to go back to it.

### Windows desktop shortcuts

Double-click `Create Desktop Shortcuts.cmd` in the unpacked folder. It puts
two shortcuts on your desktop:

- **PC6502 Emulator:** the serial console in a terminal window.
- **PC6502 Emulator (Video):** the same, plus the video, keyboard and sound
  viewer opened in your browser.

The shortcuts point at the folder you unpacked, so keep it where it is, or
run the script again after moving it. The first time you run the script or
`emulator.exe`, Windows may ask you to confirm running a file downloaded from
the internet. On the blue SmartScreen screen, choose **More info**, then
**Run anyway**.

### Video, keyboard and sound

Programs that use the video card, such as the games on the disk, need the
browser viewer:

```
emulator --browser
```

This starts the viewer and opens **http://localhost:8090** in your browser.
(`--video` starts the viewer without opening the browser.)

- **Keyboard:** click the picture and type. Keys go to the video console's
  PS/2 keyboard, not the serial console.
- **Mouse:** double-click to capture the mouse. Press Esc to release it.
- **Sound:** browsers only start audio after you click or press a key on the
  page. The status bar shows "sound on" once it's running.
- **Joysticks:** game controllers connected to your computer work as the
  sound card's two joysticks.

The viewer is open to other machines on your network: browse to this
computer's address and port 8090. To allow only this computer, use
`--video-addr 127.0.0.1:8090`.

## Getting newer ROM and disk images

The ROM, the DOS/65 boot image and the disk image are built in the
**[6x0x-DOS65 repository](https://github.com/danwerner21/6x0x-DOS65)**.
The latest builds are in
**[`bin/6502PC/`](https://github.com/danwerner21/6x0x-DOS65/tree/main/bin/6502PC)**.

To update, download these three files and replace the ones in the
emulator's `disk_image/` folder:

| File               | What it is                                           |
|--------------------|------------------------------------------------------|
| `rom.hex`          | The board's boot ROM, including the monitor          |
| `pcdos65.s19`      | DOS/65 and its drivers, loaded into the disk's boot area at startup |
| `DOS65_6502PC.IMG` | The disk image: DOS/65's files and programs          |

Update `pcdos65.s19` together with the disk image. The emulator loads
`pcdos65.s19` into the disk's boot area each time it starts, without changing
the image file, which keeps the drivers in step with the programs on the disk.

## Options

Run `emulator --help` for the full list.

| Option | What it does |
|--------|--------------|
| `--config <file>` | Use a different config file (default: `config/default.toml` beside the program) |
| `--rom <file>` | Use a different ROM file |
| `--disk <file>` | Use a different disk image |
| `--boot-image <file>` | Use a different DOS/65 boot image |
| `--rom-bank video` | Start from the ROM's video bank: boots DOS/65 without typing `B`, with DOS/65 on the video card's screen instead of the serial console (use with `--video`) |
| `--video` | Start the browser viewer for video, keyboard and sound |
| `--video-addr <addr>` | Viewer address, such as `127.0.0.1:8090` (also turns on `--video`) |
| `--browser` | Start the viewer and open it in your default browser |
| `--debug` | Print diagnostic heartbeat lines |

The other settings are in `config/default.toml`, each with a comment. They
include the CPU speed, keeping disk writes in memory only (`disk_write_back`),
the printer output file and the clock. Paths in the config file are relative
to the config file's own folder.

## Building from source

You need the [Rust toolchain](https://rustup.rs/).

```
git clone https://github.com/danwerner21/PC6502Emulator.git
cd PC6502Emulator/emulator
cargo run --release
```

Add options after `--`, for example `cargo run --release -- --video`.
`cargo test` runs the test suite.

## More documentation

- [emulator/QUICKSTART.md](emulator/QUICKSTART.md): running and configuring the
  emulator in detail, plus troubleshooting
- [emulator/DEVELOPMENT.md](emulator/DEVELOPMENT.md): building, tests, CI and
  releases, and implementation notes
- Programmer's references for the expansion cards:
  [Video](Video_PROGRAMMERS_REFERENCE.md),
  [Sound](Sound_PROGRAMMERS_REFERENCE.md),
  [Multi-I/O](Multiio_PROGRAMMERS_REFERENCE.md)
- [specifications/](specifications/): hardware and memory-map notes

## License

The emulator is released under the [MIT License](LICENSE). The ROM and
DOS/65 images it ships with come from the
[6x0x-DOS65 repository](https://github.com/danwerner21/6x0x-DOS65) and are
covered by that project's terms.
