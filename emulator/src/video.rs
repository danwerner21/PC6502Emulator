//! Memory-mapped video card: physical pages $F8-$FF (32 KiB), per
//! `PC6502_firmware_source/bios_video.asm:16-51` and
//! `specifications/memory-mapped-video-investigation.md` §3, §7 (M7).
//!
//! Bank $F8 (the first 4 KiB) doubles as the register file (offsets
//! $00-$0E, `bios_video.asm:24-41`) sitting in front of otherwise-unused
//! storage. Two of those registers additionally drive a side, non-linearly
//! addressed character generator:
//!   - `$02` (`REG_CHARGEN_OFFSET`) selects glyph N ($00-$FF) and resets
//!     the write row to 0.
//!   - `$03` (`REG_CHARGEN_DATA`) writes one scanline byte to glyph N's
//!     current row, then advances the row (0..7, wrapping).
//! `DOS65_OS/software/wyrmhold/tiles.asm:1-19` is the authoritative
//! real-firmware user of this upload protocol, and documents the display
//! quirk that bit0 (not bit7) is the leftmost pixel of a scanline byte.
//!
//! Banks $F9-$FF are undifferentiated byte-addressable VRAM; any
//! "text page" / "color page" / hires-bitmap meaning is a firmware-side
//! addressing convention (see `bios_video.asm` CLEARSCREEN/GETVIDEOADDRESS
//! and `wyrmhold/video.asm` rowbase), not something the hardware enforces.

/// First physical page occupied by the video card.
pub const VIDEO_PHYSICAL_PAGE_START: u8 = 0xF8;
/// Physical base address of the video card (`$F8000`).
pub const VIDEO_PHYSICAL_BASE: u32 = (VIDEO_PHYSICAL_PAGE_START as u32) << 12;
/// Total addressable size: 8 banks x 4 KiB.
pub const VIDEO_SIZE: usize = 8 * 4096;

pub const REG_SCANLINE: u8 = 0x00;
pub const REG_DISPLAY_PAGE: u8 = 0x01;
pub const REG_CHARGEN_OFFSET: u8 = 0x02;
pub const REG_CHARGEN_DATA: u8 = 0x03;
pub const REG_EXECUTE: u8 = 0x04;
pub const REG_TEXT_MODE: u8 = 0x05;
pub const REG_LORES: u8 = 0x06;
pub const REG_DOUBLE_LORES: u8 = 0x07;
pub const REG_HIRES: u8 = 0x08;
pub const REG_DOUBLE_HIRES: u8 = 0x09;
pub const REG_80COL: u8 = 0x0A;
pub const REG_MIXED: u8 = 0x0B;
pub const REG_QUAD_HIRES: u8 = 0x0C;
pub const REG_MONO_HIRES: u8 = 0x0D;
pub const REG_MULTICOLOR: u8 = 0x0E;

/// Bank index (0 = physical `$F8`) firmware conventionally maps as the
/// primary text/color page (`VIDEOBANK+1` = `$F9` in both
/// `bios_video.asm` CLEARSCREEN and `wyrmhold/video.asm` VIDTEXT_PAGE).
/// Within this bank, offset `$000-$7FF` is the character cell grid and
/// `$800-$FFF` is the parallel per-cell color byte (`(bg<<4)|fg`).
pub const TEXT_BANK: u8 = 1;
pub const TEXT_CHAR_BASE: u16 = 0x000;
pub const TEXT_COLOR_BASE: u16 = 0x800;

const CHARGEN_GLYPHS: usize = 256;
const CHARGEN_ROWS: usize = 8;

#[derive(Clone)]
pub struct VideoCard {
    /// Flat store for all 8 banks; index 0 = physical `$F8000`.
    mem: [u8; VIDEO_SIZE],
    chargen: [[u8; CHARGEN_ROWS]; CHARGEN_GLYPHS],
    chargen_index: u8,
    chargen_row: usize,
}

impl VideoCard {
    pub fn new() -> Self {
        VideoCard {
            mem: [0u8; VIDEO_SIZE],
            chargen: crate::font::default_chargen(),
            chargen_index: 0,
            chargen_row: 0,
        }
    }

    /// Read a byte at `offset` (0..`VIDEO_SIZE`) within the card's own
    /// address space, i.e. `offset = physical_address - VIDEO_PHYSICAL_BASE`.
    pub fn read(&self, offset: u32) -> u8 {
        self.mem[(offset as usize) & (VIDEO_SIZE - 1)]
    }

    pub fn write(&mut self, offset: u32, val: u8) {
        let idx = (offset as usize) & (VIDEO_SIZE - 1);
        self.mem[idx] = val;
        if idx == REG_CHARGEN_OFFSET as usize {
            self.chargen_index = val;
            self.chargen_row = 0;
        } else if idx == REG_CHARGEN_DATA as usize {
            self.chargen[self.chargen_index as usize][self.chargen_row] = val;
            self.chargen_row = (self.chargen_row + 1) % CHARGEN_ROWS;
        }
    }

    /// Read register `offset` ($00-$0E) directly. Equivalent to
    /// `read(offset as u32)`, exposed for gate tests / the video server.
    pub fn register(&self, offset: u8) -> u8 {
        self.mem[offset as usize]
    }

    /// Read a byte at `offset_in_bank` (0..$FFF) of `bank` (0 = `$F8`).
    pub fn bank_byte(&self, bank: u8, offset_in_bank: u16) -> u8 {
        let idx = ((bank as usize) << 12) | (offset_in_bank as usize & 0x0FFF);
        self.mem[idx & (VIDEO_SIZE - 1)]
    }

    /// One scanline (bit0 = leftmost displayed pixel, per the hardware
    /// quirk `wyrmhold/tiles.asm:11-13` works around) of character
    /// generator glyph `code`, row `row` (0..7, wraps).
    pub fn glyph_row(&self, code: u8, row: usize) -> u8 {
        self.chargen[code as usize][row & (CHARGEN_ROWS - 1)]
    }
}

impl Default for VideoCard {
    fn default() -> Self {
        Self::new()
    }
}
