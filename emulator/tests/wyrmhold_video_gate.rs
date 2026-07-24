// Gate test for pe-t6fr: the real, unmodified WYRMHOLD.COM (from the real
// disk.img) must drive the memory-mapped video card, and the emulator's
// VideoCard model must correctly capture what it writes.
//
// This is the bead's core acceptance criterion, so it boots real rom.hex +
// disk.img and runs the real binary -- not a synthetic ROM -- per this
// rig's standing lesson ("Gate tests vs. real firmware": reproduce against
// real artifacts, not just step_one() on a synthetic fixture.
//
// SCOPE NOTE (important, discovered while writing this test): wyrmhold's
// title screen blocks on a keypress before the in-game viewport
// (render_view) ever runs. An earlier version of this test tried to get
// past that by injecting bytes into ACIA RX, the same way m1/m4/m5's gate
// tests drive Supermon/DOS65 -- it hung for 150M cycles with zero
// progress. Root cause, confirmed by reading the actual dispatch table
// (not assumed): wyrmhold's `getkey` (DOS65_OS/software/wyrmhold/ui.asm)
// calls `FARCALL FC_CHRIN`, and `FC_CHRIN`/`FC_CHROUT`
// (DOS65_OS/software/wyrmhold/defines.asm:35-36) are hardcoded to function
// numbers 19/20 in PC6502_firmware_source/dos65drv.asm's dispatch table --
// the WRVID/video-keyboard group -- NOT the CONSOLE-variable-mediated
// generic functions 0-3 (`DFT_CONSOLE`, dos65drv.asm:42-45) that DOS/65's
// own command line uses and that m4/m5's ZP-$3A redirect trick affects.
// So wyrmhold's own keyboard reads are permanently bound to the video
// console's (PS/2) keyboard, which this emulator has no scancode-injection
// path for at all (a separate, pre-existing, explicitly out-of-scope gap
// per specifications/memory-mapped-video-investigation.md §6.3) --
// regardless of ROM bank or console redirection. Bytes typed at a real
// ACIA/serial terminal would hit exactly the same wall a real human would.
// This is likely also what the bead's own "wyrmhold-keyboard saga (6+
// occurrences)" warning refers to.
//
// Given that, this test targets what IS real, substantial, and reachable
// without solving that separate problem: wyrmhold's startup sequence
// (chargen_init uploading every custom tile glyph, then title.asm's
// draw_title_scene painting a full scene) runs unconditionally, before
// the title screen's keypress wait, entirely via direct-VRAM writes and
// the character-generator upload protocol -- exactly the two mechanisms
// this bead's VideoCard model exists to support. Reaching the in-game
// viewport itself is not asserted here; see the bead's close report for
// how this was verified in a real interactive session instead.
//
// UPDATE (pe-ke69): the scancode-injection gap named above is now closed --
// see `wyrmhold_injected_scancode_dismisses_title_and_reaches_new_game`
// below, which drives the real Multi-I/O keyboard controller model
// (`Bus::push_scancode`, decoded by the real, unmodified bios_multi.asm
// KBD_DECODE engine) and proves the title screen actually dismisses.

use emulator::bus::Bus;
use emulator::config::{Config, RomBank};
use emulator::cpu::Cpu;
use emulator::disk::DiskImage;
use emulator::emulator::Machine;
use emulator::rom::Rom;
use emulator::video::TEXT_BANK;
use emulator::video_server::decode_frame;

fn rom_hex_path() -> String {
    std::env::var("PC6502_ROM_HEX").unwrap_or_else(|_| {
        let manifest = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        manifest
            .ancestors()
            .map(|dir| dir.join("PC6502_firmware_source/rom.hex"))
            .find(|candidate| candidate.exists())
            .unwrap_or_else(|| manifest.join("PC6502_firmware_source/rom.hex"))
            .to_str()
            .unwrap()
            .to_string()
    })
}

fn disk_image_path() -> String {
    std::env::var("PC6502_DISK_IMG")
        .unwrap_or_else(|_| format!("{}/disk_image/disk.img", env!("CARGO_MANIFEST_DIR")))
}

/// Boot real rom.hex (Video bank, for unattended disk auto-boot) + real
/// disk.img to the DOS/65 `A>` prompt. Mirrors m5_disk_io_gate.rs's
/// boot_to_a_prompt: redirects ZP $3A from the video-console function ($13)
/// to ACIA ($04) once the banner proves the UART is alive, so the rest of
/// the session's DOS/65 console text is observable in ACIA output for
/// this test's own diagnostics. This redirect has no effect on wyrmhold's
/// OWN direct-VRAM writes (video.asm's vid_enter path never goes through
/// the OS driver/ZP $3A at all), which is what this test actually asserts on.
fn boot_to_a_prompt() -> Option<Machine> {
    let rom_path = rom_hex_path();
    let disk_path = disk_image_path();
    if !std::path::Path::new(&rom_path).exists() || !std::path::Path::new(&disk_path).exists() {
        return None;
    }

    let rom = Rom::load_hex(&rom_path, RomBank::Video).expect("failed to load rom.hex for Video bank");
    let disk = DiskImage::load(&disk_path).expect("failed to load disk.img");
    let mut machine = Machine::from_parts(Cpu::new(), Bus::new(&Config::default(), rom, Some(disk)));
    {
        let bus = &mut machine.bus;
        machine.cpu.reset(|addr| bus.read(addr));
    }

    const MAX_CYCLES: u64 = 50_000_000;
    let mut total: u64 = 0;
    let mut acia_redirected = false;
    while total < MAX_CYCLES {
        total += machine.step_one() as u64;
        if !acia_redirected && !machine.bus.acia().output().is_empty() {
            machine.bus.write(0x003A, 0x04);
            acia_redirected = true;
        }
        if machine.bus.acia().output().windows(2).any(|w| w == b"A>") {
            return Some(machine);
        }
    }
    panic!(
        "boot_to_a_prompt: 'A>' not seen after {} cycles; output: {:?}",
        MAX_CYCLES,
        String::from_utf8_lossy(machine.bus.acia().output())
    );
}

#[test]
fn wyrmhold_startup_uploads_chargen_and_paints_title_scene_to_video_card() {
    let Some(mut machine) = boot_to_a_prompt() else {
        eprintln!(
            "wyrmhold_startup_uploads_chargen_and_paints_title_scene_to_video_card: \
             skipped (rom.hex/disk.img not found)"
        );
        return;
    };

    // Launch WYRMHOLD (bare filename -> DOS/65's CCM defaults to .COM,
    // same convention m5_disk_io_gate.rs's m5_com_load uses for S19).
    machine.bus.acia_mut().inject_rx_bytes(b"WYRMHOLD\r");

    const MAX_DISPATCH_CYCLES: u64 = 20_000_000;
    let mut total: u64 = 0;
    let mut dispatched = false;
    while total < MAX_DISPATCH_CYCLES {
        total += machine.step_one() as u64;
        if machine.cpu.pc == 0x0800 {
            dispatched = true;
            break;
        }
    }
    assert!(
        dispatched,
        "WYRMHOLD was not dispatched to the TEA ($0800) within {} cycles; ACIA output: {:?}",
        MAX_DISPATCH_CYCLES,
        String::from_utf8_lossy(machine.bus.acia().output())
    );

    // Win condition: title.asm's draw_title_scene ground band (rows 16-23)
    // fills every column with the custom G_GRASS glyph/C_GRASS color via
    // fillrow_vram -- direct-VRAM, unconditional, no keypress needed. Poll
    // row 16 col 0 in bank $F9 (TEXT_BANK).
    const G_GRASS: u8 = 1; // DOS65_OS/software/wyrmhold/defines.asm:158
    const C_GRASS: u8 = 0x2A; // COLOR(CO_BRGREEN, CO_GREEN) = (2<<4)|0xA, defines.asm:83
    const GROUND_ROW: usize = 16;

    let ground_painted = |video: &emulator::video::VideoCard| -> bool {
        let cell = (GROUND_ROW * 80) as u16; // col 0
        video.bank_byte(TEXT_BANK, 0x000 + cell) == G_GRASS
            && video.bank_byte(TEXT_BANK, 0x800 + cell) == C_GRASS
    };

    const MAX_STARTUP_CYCLES: u64 = 20_000_000;
    let mut total: u64 = 0;
    let mut painted = false;
    while total < MAX_STARTUP_CYCLES {
        total += machine.step_one() as u64;
        if ground_painted(machine.bus.video()) {
            painted = true;
            break;
        }
    }
    assert!(
        painted,
        "draw_title_scene's ground band (G_GRASS/C_GRASS) not seen at row {GROUND_ROW} col 0 \
         of VRAM bank $F9 within {MAX_STARTUP_CYCLES} cycles post-dispatch; chargen_init/\
         draw_title_scene did not run as expected. ACIA output so far: {:?}",
        String::from_utf8_lossy(machine.bus.acia().output())
    );

    // Stronger, independent check: the G_GRASS character generator entry
    // itself must match tiles.asm's authored bitmap, bit-reversed exactly
    // as chargen_init's reverse_glyph_byte does before upload (hardware
    // quirk: bit0, not bit7, is the leftmost displayed pixel). Authored
    // bytes (tiles.asm glyphtab, code G_GRASS): 00,10,02,40,08,00,20,04 (hex);
    // reversing each byte's bit order gives the expected stored rows below.
    let expected_grass_glyph: [u8; 8] = [0x00, 0x08, 0x40, 0x02, 0x10, 0x00, 0x04, 0x20];
    for (row, &expected) in expected_grass_glyph.iter().enumerate() {
        let got = machine.bus.video().glyph_row(G_GRASS, row);
        assert_eq!(
            got, expected,
            "G_GRASS chargen row {row}: expected {expected:#04x} (tiles.asm's authored byte, \
             bit-reversed by real firmware's reverse_glyph_byte), got {got:#04x} -- chargen \
             upload protocol did not reproduce real firmware's real upload correctly"
        );
    }

    // The decode path used by the real HTTP/WS server must handle this
    // real video-card state without panicking and produce a non-blank
    // frame (sanity check that this isn't a degenerate all-background image).
    let rgb = decode_frame(machine.bus.video());
    assert!(rgb.iter().any(|&b| b != 0), "decoded frame must not be entirely black/blank");
}

// pe-ke69: real, hardware-accurate keyboard input reaching the running 6502
// program. Drives the real, unmodified WYRMHOLD.COM's title screen past its
// keypress wait using only `Bus::push_scancode` -- the same Multi-I/O
// output-buffer queue a real WebSocket-relayed browser keystroke lands in
// (video_server.rs's WS reader thread -> the keyboard channel ->
// `Machine::run_loop` -> this same call) -- decoded by the real,
// unmodified bios_multi.asm KBD_DECODE engine, not a bypass into wyrmhold's
// input variables directly.
#[test]
fn wyrmhold_injected_scancode_dismisses_title_and_reaches_new_game() {
    let Some(mut machine) = boot_to_a_prompt() else {
        eprintln!(
            "wyrmhold_injected_scancode_dismisses_title_and_reaches_new_game: \
             skipped (rom.hex/disk.img not found)"
        );
        return;
    };

    machine.bus.acia_mut().inject_rx_bytes(b"WYRMHOLD\r");

    const MAX_DISPATCH_CYCLES: u64 = 20_000_000;
    let mut total: u64 = 0;
    let mut dispatched = false;
    while total < MAX_DISPATCH_CYCLES {
        total += machine.step_one() as u64;
        if machine.cpu.pc == 0x0800 {
            dispatched = true;
            break;
        }
    }
    assert!(
        dispatched,
        "WYRMHOLD was not dispatched to the TEA ($0800) within {MAX_DISPATCH_CYCLES} cycles"
    );

    // new_game's real assembled address (wyrmhold.lst:590, "000851  1
    // new_game:" -- ca65 listing addresses match CPU addresses directly
    // since the program is .ORG $0800 with no further relocation). Reached
    // only via title_loop_outer's `JSR title_screen` returning, i.e. only
    // after a real decoded keypress dismisses the title's @spin wait
    // (wyrmhold.asm:35-38,65-69).
    const NEW_GAME_PC: u16 = 0x0824;

    // title_screen (wyrmhold.asm:45-73) spends its first ~40 ticks plus a
    // drainkeys call deliberately discarding any keys (the "no intro on
    // 2nd run" fix -- swallows a stray Enter from program launch) before it
    // ever looks at a key to dismiss the screen. A single injected scancode
    // could land during that discard window and be silently thrown away,
    // so this re-injects periodically (like a human holding a key down)
    // rather than assuming an exact cycle count for that window -- the
    // same reason the browser JS resends the make code on OS key-repeat.
    //
    // 'w' make/break (bios_multi.asm KBD_MAPSTD scancode $1D -> 'w', the
    // "move up" key per wyrmhold.asm:128-134) -- the exact bytes the
    // browser JS sends for a real W keydown+keyup.
    const MAX_TOTAL_CYCLES: u64 = 30_000_000;
    const REINJECT_EVERY_CYCLES: u64 = 200_000;
    let mut total: u64 = 0;
    let mut next_inject_at: u64 = 0;
    let mut reached_new_game = false;
    while total < MAX_TOTAL_CYCLES {
        if total >= next_inject_at {
            machine.bus.push_scancode(0x1D); // 'w' make
            machine.bus.push_scancode(0xF0); // break prefix
            machine.bus.push_scancode(0x1D); // 'w' break
            next_inject_at = total + REINJECT_EVERY_CYCLES;
        }
        total += machine.step_one() as u64;
        if machine.cpu.pc == NEW_GAME_PC {
            reached_new_game = true;
            break;
        }
    }
    assert!(
        reached_new_game,
        "title screen never dismissed: PC did not reach new_game (${NEW_GAME_PC:04X}) within \
         {MAX_TOTAL_CYCLES} cycles after repeated 'w' scancode injection via Bus::push_scancode"
    );
}
