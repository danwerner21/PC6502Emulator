// Gate test for the memory-mapped video card core model (pe-t6fr /
// specifications/memory-mapped-video-investigation.md §7, M7).
//
// Drives the bus directly (no ROM boot needed) the same way m2_mmu_gate.rs
// does: configure a task's MMU map by hand, then read/write the resulting
// logical window. Each assertion mirrors a real routine cited in
// PC6502_firmware_source/bios_video.asm or DOS65_OS/software/wyrmhold/*.asm:
//   1. VIDEOINIT's presence self-test (bios_video.asm:64-73): write $00 then
//      $FF to bank-$F8 offset $06, read back must match.
//   2. WRVID/CLEARSCREEN's char+color convention (bios_video.asm:293-313,
//      165-203): bank $F9, offset $000-$7FF = char cell, $800-$FFF = color.
//   3. SPEEK/SPOKE-equivalent round-trip across all 8 banks ($F8-$FF), with
//      no cross-bank aliasing.
//   4. Two logical-window addressing (bios_video.asm's own $B convention vs.
//      wyrmhold/speedscript's $A convention, investigation doc §3.3): same
//      physical byte, reachable through either logical page.
//   5. Character-generator upload protocol (wyrmhold/tiles.asm:18-19,61-88):
//      $02 selects glyph + resets row to 0, $03 writes a row and advances.

use emulator::bus::Bus;
use emulator::config::{Config, MmuPowerOnFill};
use emulator::rom::Rom;
use emulator::video::{TEXT_BANK, VIDEO_PHYSICAL_PAGE_START};

/// A bus with a blank ($FF-filled) ROM and no disk, for driving the video
/// card and MMU directly without booting real firmware.
fn blank_bus() -> Bus {
    let mut cfg = Config::default();
    cfg.mmu_power_on_fill = MmuPowerOnFill::Zero;
    let rom = Rom::blank(cfg.rom_bank.clone());
    Bus::new(&cfg, rom, None)
}

/// Map `logical_page` (CPU address top nibble) to `physical_page` for task 1,
/// then activate task 1 with the MMU enabled -- the SETPAGE ($FFF6) sequence
/// every video routine in bios_video.asm/wyrmhold uses.
fn setpage(bus: &mut Bus, logical_page: u8, physical_page: u8) {
    bus.write(0xEFE1, 0x01); // setup task = 1
    bus.write(0xEFD0 + logical_page as u16, physical_page);
    bus.write(0xEFE0, 0x01); // active task = 1
    bus.write(0xEFE2, 0x01); // enable MMU
}

#[test]
fn videoinit_presence_self_test_round_trips() {
    let mut bus = blank_bus();
    setpage(&mut bus, 0xB, VIDEO_PHYSICAL_PAGE_START); // task1 $B -> $F8

    bus.write(0xB006, 0x00);
    assert_eq!(bus.read(0xB006), 0x00, "self-test byte 1 ($00) must read back");

    bus.write(0xB006, 0xFF);
    assert_eq!(bus.read(0xB006), 0xFF, "self-test byte 2 ($FF) must read back");
}

#[test]
fn wrvid_char_and_color_land_at_getvideoaddress_offset() {
    let mut bus = blank_bus();
    setpage(&mut bus, 0xB, VIDEO_PHYSICAL_PAGE_START + 1); // task1 $B -> $F9

    // row=2, col=5, 80-col mode: offset = row*80+col = 165 ($A5).
    let offset: u16 = 2 * 80 + 5;
    bus.write(0xB000 + offset, b'X'); // char cell
    bus.write(0xB800 + offset, 0x1E); // color cell

    assert_eq!(bus.read(0xB000 + offset), b'X');
    assert_eq!(bus.read(0xB800 + offset), 0x1E);

    // Cross-check against the physical-page-level API the video server will
    // actually use, independent of the CPU-visible logical window.
    assert_eq!(bus.video().bank_byte(TEXT_BANK, offset), b'X');
    assert_eq!(bus.video().bank_byte(TEXT_BANK, 0x800 + offset), 0x1E);
}

#[test]
fn speek_spoke_round_trips_across_all_eight_banks_without_aliasing() {
    let mut bus = blank_bus();
    let probe_offset: u16 = 0x123;

    // Write a distinct byte into the same offset of every bank.
    for bank in 0u8..8 {
        setpage(&mut bus, 0xA, VIDEO_PHYSICAL_PAGE_START + bank);
        bus.write(0xA000 + probe_offset, 0x10 + bank);
    }

    // Every bank must still hold its own value -- no cross-bank aliasing.
    for bank in 0u8..8 {
        setpage(&mut bus, 0xA, VIDEO_PHYSICAL_PAGE_START + bank);
        let got = bus.read(0xA000 + probe_offset);
        assert_eq!(
            got,
            0x10 + bank,
            "bank {bank} (physical ${:02X}) offset ${:03X}: expected {:#04x}, got {:#04x}",
            VIDEO_PHYSICAL_PAGE_START + bank,
            probe_offset,
            0x10 + bank,
            got
        );
        assert_eq!(bus.video().bank_byte(bank, probe_offset), 0x10 + bank);
    }
}

#[test]
fn same_physical_page_reachable_through_either_logical_window() {
    // investigation doc §3.3: bios_video.asm always maps into logical $B;
    // every application-level direct-VRAM routine (speedscript, dbasic,
    // wyrmhold) instead maps into logical $A. Both must reach the same
    // physical bytes -- the video model must be addressed by physical page,
    // never hardcoded to one CPU window.
    let mut bus = blank_bus();
    bus.write(0xEFE1, 0x01); // setup task = 1
    bus.write(0xEFD0 + 0xA, VIDEO_PHYSICAL_PAGE_START); // logical $A -> $F8
    bus.write(0xEFD0 + 0xB, VIDEO_PHYSICAL_PAGE_START); // logical $B -> $F8 (same page)
    bus.write(0xEFE0, 0x01); // active task = 1
    bus.write(0xEFE2, 0x01); // enable MMU

    bus.write(0xA006, 0x77);
    assert_eq!(
        bus.read(0xB006),
        0x77,
        "a write through logical $A006 must be visible through logical $B006 \
         (same physical page $F8, different CPU window)"
    );
}

#[test]
fn chargen_offset_write_selects_glyph_and_resets_row() {
    let mut bus = blank_bus();
    setpage(&mut bus, 0xA, VIDEO_PHYSICAL_PAGE_START); // cg_enter's own convention

    // Upload glyph $41 ('A'), 8 ascending scanline bytes (tiles.asm chargen_init).
    bus.write(0xA002, 0x41);
    let pattern: [u8; 8] = [0x01, 0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x80];
    for &b in &pattern {
        bus.write(0xA003, b);
    }
    for (row, &expected) in pattern.iter().enumerate() {
        assert_eq!(
            bus.video().glyph_row(0x41, row),
            expected,
            "glyph $41 row {row}"
        );
    }

    // Re-selecting the offset register must reset the row to 0, not continue
    // from wherever the previous glyph's upload left off.
    bus.write(0xA002, 0x42);
    bus.write(0xA003, 0xAA);
    assert_eq!(
        bus.video().glyph_row(0x42, 0),
        0xAA,
        "writing offset then one data byte must land at row 0 of the new glyph"
    );
    // Glyph $41 must be untouched by glyph $42's upload.
    assert_eq!(bus.video().glyph_row(0x41, 0), 0x01);
}

#[test]
fn physical_page_just_below_video_card_is_unaffected() {
    // Regression guard for the >= VIDEO_PHYSICAL_PAGE_START boundary: page
    // $F7 is a pre-existing BR-9 RAM hole (RAM only backs pages $00-$7F) and
    // must keep discarding writes / returning open-bus, not alias into video.
    let mut bus = blank_bus();
    setpage(&mut bus, 0xA, VIDEO_PHYSICAL_PAGE_START - 1); // $F7

    let before = bus.read(0xA000);
    bus.write(0xA000, 0x99);
    assert_eq!(
        bus.read(0xA000),
        before,
        "physical page $F7 (just below the video card) must still discard \
         writes like any other unbacked hole"
    );
}
