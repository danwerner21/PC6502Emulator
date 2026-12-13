//! ISA memory-mapped video card, board revision V1.6, modeled from
//! `Video_PROGRAMMERS_REFERENCE.md` (repo root).
//!
//! The real card is 32 KiB of SRAM in ISA memory space plus a Raspberry Pi
//! Pico that snoops every ISA memory write into its own copy of video
//! memory and draws the picture from that copy. Both halves are modeled:
//!
//! * `sram` (32 KiB) -- what the host reads back through the window. Only
//!   window writes reach it.
//! * `vram` (40 KiB, offsets `$0000-$9FFF`) -- the Pico's copy, which the
//!   renderer draws from. Window writes land at their offset; writes to any
//!   *other* ISA memory block land at `$8000 + (A14..A0)` when that is at or
//!   below `$9FFF` (reference section 2.1), and are write-only.
//!
//! On the PC6502 the window sits at physical `$F8000` (SW2 all OFF): BIOS
//! (`bios_video.asm`, `VIDEOBANK = $F8`) maps physical pages `$F8-$FF` into
//! a logical 4 KiB page through the MMU. All offsets below are relative to
//! the window base.
//!
//! Register writes act at once on the modeled state; the reference's "takes
//! effect at the start of the next frame" timing is reproduced by the
//! emulator publishing snapshots only at frame boundaries (`start_frame`),
//! which is also where the sprite table is latched (unless held).

/// First physical page occupied by the video window.
pub const VIDEO_PHYSICAL_PAGE_START: u8 = 0xF8;
/// Physical base address of the video window (`$F8000`).
pub const VIDEO_PHYSICAL_BASE: u32 = (VIDEO_PHYSICAL_PAGE_START as u32) << 12;
/// Size of the on-card SRAM / ISA window: 8 banks x 4 KiB.
pub const VIDEO_SIZE: usize = 0x8000;
/// Size of the Pico's video memory (`$0000-$9FFF`).
pub const VRAM_SIZE: usize = 0xA000;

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
pub const REG_PALETTE_SELECT: u8 = 0x10;
pub const REG_SCROLL_X_LO: u8 = 0x11;
pub const REG_SCROLL_X_HI: u8 = 0x12;
pub const REG_SCROLL_Y: u8 = 0x13;
pub const REG_SCROLL_MASK: u8 = 0x14;
pub const REG_SPRITE_BASE: u8 = 0x15;
pub const REG_SPRITES: u8 = 0x16;
pub const REG_SPRITE_HOLD: u8 = 0x17;

/// Custom palette table: 16 entries x (R, G, B).
pub const PALETTE_TABLE: usize = 0x0100;
/// Sprite table: 32 sprites x 8 bytes.
pub const SPRITE_TABLE: usize = 0x0200;

/// Bank index (0 = physical `$F8`) firmware maps as the text page:
/// window offset `$1000` = text page 1 characters, `$1800` = its colors.
pub const TEXT_BANK: u8 = 1;
pub const TEXT_CHAR_BASE: u16 = 0x000;
pub const TEXT_COLOR_BASE: u16 = 0x800;

/// Rendered picture size in Pico "source" pixels: every source line is
/// shown twice on the 640x480 VGA output (reference section 5).
pub const SRC_W: usize = 640;
pub const SRC_H: usize = 192;
/// Pixel value for the black border (not a palette entry).
pub const BORDER: u8 = 16;

const CHARGEN_SIZE: usize = 256 * 8;
const SPRITE_TABLE_SIZE: usize = 256;

/// Built-in palette (reference section 5.1).
pub const BUILTIN_PALETTE: [[u8; 3]; 16] = [
    [0x00, 0x00, 0x00], // 0 black
    [0x00, 0x00, 0xAA], // 1 blue
    [0x00, 0xAA, 0x00], // 2 green
    [0x00, 0xAA, 0xAA], // 3 cyan
    [0xAA, 0x00, 0x00], // 4 red
    [0xAA, 0x00, 0xAA], // 5 magenta
    [0xAA, 0x55, 0x00], // 6 brown
    [0xAA, 0xAA, 0xAA], // 7 light gray
    [0x55, 0x55, 0x55], // 8 dark gray
    [0x00, 0x00, 0xFF], // 9 bright blue
    [0x00, 0xFF, 0x00], // 10 bright green
    [0x00, 0xFF, 0xFF], // 11 bright cyan
    [0xFF, 0x00, 0x00], // 12 bright red
    [0xFF, 0x00, 0xFF], // 13 bright magenta
    [0xFF, 0xFF, 0x00], // 14 yellow
    [0xFF, 0xFF, 0xFF], // 15 white
];

/// Round an 8-bit channel to the card's 3-bit DAC (reference section 5.2).
pub fn quantize_channel(v: u8) -> u8 {
    const LEVELS: [u8; 8] = [0x00, 0x24, 0x49, 0x6D, 0x92, 0xB6, 0xDB, 0xFF];
    LEVELS[((v as u16 * 7 + 127) / 255) as usize]
}

/// The Pico's mode and feature flags, as set by the on/off registers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Modes {
    pub text: bool,
    pub lores: bool,
    pub double_lores: bool,
    pub hires: bool,
    pub double_hires: bool,
    pub col80: bool,
    pub mixed: bool,
    pub quad_hires: bool,
    pub mono_hires: bool,
    pub multicolor: bool,
    /// true = page 1, false = page 2.
    pub page1: bool,
    pub scanlines: bool,
    pub custom_palette: bool,
    pub sprites: bool,
    pub sprite_hold: bool,
}

impl Modes {
    /// Power-on state (reference section 4.3): text mode on, page 1,
    /// everything else off.
    fn power_on() -> Self {
        Modes {
            text: true,
            lores: false,
            double_lores: false,
            hires: false,
            double_hires: false,
            col80: false,
            mixed: false,
            quad_hires: false,
            mono_hires: false,
            multicolor: false,
            page1: true,
            scanlines: false,
            custom_palette: false,
            sprites: false,
            sprite_hold: false,
        }
    }
}

/// Apply an on/off register value: bit 0 on, bit 1 off, both = off,
/// neither = no change (reference section 4.2).
fn on_off(current: bool, val: u8) -> bool {
    if val & 0x02 != 0 {
        false
    } else if val & 0x01 != 0 {
        true
    } else {
        current
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MainMode {
    Text,
    Lores,
    Hires,
    Multicolor,
}

/// One rendered frame: `SRC_W` x `SRC_H` palette indices (or `BORDER`),
/// the effective palette, and whether scanline emulation is on.
#[derive(Clone)]
pub struct Frame {
    pub pixels: Vec<u8>,
    pub palette: [[u8; 3]; 16],
    pub scanlines: bool,
}

impl Frame {
    pub const VGA_W: usize = 640;
    pub const VGA_H: usize = 480;
    /// Black border above (and below) the 384 picture lines.
    pub const VGA_TOP: usize = 48;

    /// Expand to the card's 640x480 VGA output as RGB24: 48 black lines
    /// above and below, each source line drawn twice, the second copy black
    /// when scanline emulation is on.
    pub fn to_rgb(&self) -> Vec<u8> {
        let mut out = vec![0u8; Self::VGA_W * Self::VGA_H * 3];
        for sy in 0..SRC_H {
            for x in 0..SRC_W {
                let i = self.pixels[sy * SRC_W + x] as usize;
                let rgb = if i < 16 { self.palette[i] } else { [0, 0, 0] };
                for k in 0..2 {
                    if k == 1 && self.scanlines {
                        continue;
                    }
                    let y = Self::VGA_TOP + sy * 2 + k;
                    let o = (y * Self::VGA_W + x) * 3;
                    out[o..o + 3].copy_from_slice(&rgb);
                }
            }
        }
        out
    }
}

#[derive(Clone)]
pub struct VideoCard {
    /// On-card SRAM: the host reads this back through the window.
    sram: Vec<u8>,
    /// The Pico's video memory: what the picture is drawn from.
    vram: Vec<u8>,
    /// Character generator: 256 glyphs x 8 rows, flat.
    chargen: Vec<u8>,
    /// Load address for register `$03` (glyph x 8 + row), 0..2047.
    chargen_addr: u16,
    modes: Modes,
    /// Register `$11`: held until `$12` is written.
    scroll_x_lo: u8,
    scroll_x: u16,
    scroll_y: u8,
    scroll_mask: u8,
    sprite_base: u8,
    /// Sprite table and pattern base as copied at the last frame start.
    sprite_latch: Vec<u8>,
    sprite_base_latch: u8,
    /// Emulated flash: the saved configuration (scanlines + full chargen).
    saved_scanlines: bool,
    saved_chargen: Vec<u8>,
    frame: u64,
    /// Bumped on every change that can alter the picture, so observers can
    /// skip re-sending identical frames.
    generation: u64,
}

fn default_font() -> Vec<u8> {
    crate::font::default_chargen().iter().flat_map(|g| g.iter().copied()).collect()
}

impl VideoCard {
    pub fn new() -> Self {
        let font = default_font();
        VideoCard {
            sram: vec![0u8; VIDEO_SIZE],
            vram: vec![0u8; VRAM_SIZE],
            chargen: font.clone(),
            chargen_addr: 0,
            modes: Modes::power_on(),
            scroll_x_lo: 0,
            scroll_x: 0,
            scroll_y: 0,
            scroll_mask: 0,
            sprite_base: 0x40,
            sprite_latch: vec![0u8; SPRITE_TABLE_SIZE],
            sprite_base_latch: 0x40,
            saved_scanlines: false,
            saved_chargen: font,
            frame: 0,
            generation: 0,
        }
    }

    /// Host read through the window: `offset = physical - VIDEO_PHYSICAL_BASE`.
    /// Returns what the on-card SRAM holds (the last value written there).
    pub fn read(&self, offset: u32) -> u8 {
        self.sram[(offset as usize) & (VIDEO_SIZE - 1)]
    }

    /// Host write through the window: stored in SRAM and in the Pico's copy.
    pub fn write(&mut self, offset: u32, val: u8) {
        let off = (offset as usize) & (VIDEO_SIZE - 1);
        self.sram[off] = val;
        self.pico_write(off, val);
    }

    /// An ISA memory write *outside* the window (`phys` = its physical
    /// address). The Pico stores it at `$8000 + (A14..A0)` when that is at
    /// or below `$9FFF`, i.e. for the first 8 KiB of every 32 KiB block.
    pub fn write_outside(&mut self, phys: u32, val: u8) {
        let off = 0x8000 | (phys as usize & 0x7FFF);
        if off < VRAM_SIZE {
            self.pico_write(off, val);
        }
    }

    fn pico_write(&mut self, off: usize, val: u8) {
        self.vram[off] = val;
        self.generation = self.generation.wrapping_add(1);
        if off < 0x100 {
            self.register_write(off as u8, val);
        }
    }

    fn register_write(&mut self, reg: u8, val: u8) {
        let m = &mut self.modes;
        match reg {
            REG_SCANLINE => m.scanlines = on_off(m.scanlines, val),
            REG_DISPLAY_PAGE => m.page1 = on_off(m.page1, val),
            REG_CHARGEN_OFFSET => self.chargen_addr = val as u16 * 8,
            REG_CHARGEN_DATA => {
                self.chargen[self.chargen_addr as usize] = val;
                self.chargen_addr = (self.chargen_addr + 1) & (CHARGEN_SIZE as u16 - 1);
            }
            REG_EXECUTE => match val {
                0x00 => {
                    m.scanlines = false;
                    self.chargen = default_font();
                }
                0x01 => {
                    m.scanlines = self.saved_scanlines;
                    self.chargen = self.saved_chargen.clone();
                }
                0x02 => {
                    self.saved_scanlines = m.scanlines;
                    self.saved_chargen = self.chargen.clone();
                }
                _ => {}
            },
            REG_TEXT_MODE => m.text = on_off(m.text, val),
            REG_LORES => m.lores = on_off(m.lores, val),
            REG_DOUBLE_LORES => m.double_lores = on_off(m.double_lores, val),
            REG_HIRES => m.hires = on_off(m.hires, val),
            REG_DOUBLE_HIRES => m.double_hires = on_off(m.double_hires, val),
            REG_80COL => m.col80 = on_off(m.col80, val),
            REG_MIXED => m.mixed = on_off(m.mixed, val),
            REG_QUAD_HIRES => m.quad_hires = on_off(m.quad_hires, val),
            REG_MONO_HIRES => m.mono_hires = on_off(m.mono_hires, val),
            REG_MULTICOLOR => m.multicolor = on_off(m.multicolor, val),
            REG_PALETTE_SELECT => m.custom_palette = on_off(m.custom_palette, val),
            REG_SCROLL_X_LO => self.scroll_x_lo = val,
            REG_SCROLL_X_HI => self.scroll_x = (((val & 0x01) as u16) << 8) | self.scroll_x_lo as u16,
            REG_SCROLL_Y => self.scroll_y = val,
            REG_SCROLL_MASK => self.scroll_mask = val,
            REG_SPRITE_BASE => self.sprite_base = val,
            REG_SPRITES => m.sprites = on_off(m.sprites, val),
            REG_SPRITE_HOLD => m.sprite_hold = on_off(m.sprite_hold, val),
            _ => {} // $0F, $18-$FF: unassigned
        }
    }

    /// Start of a 60 Hz frame: copy the sprite table and pattern base
    /// unless held (reference section 7.8).
    pub fn start_frame(&mut self) {
        self.frame = self.frame.wrapping_add(1);
        if !self.modes.sprite_hold {
            let table = &self.vram[SPRITE_TABLE..SPRITE_TABLE + SPRITE_TABLE_SIZE];
            if self.sprite_latch.as_slice() != table || self.sprite_base_latch != self.sprite_base {
                self.sprite_latch.copy_from_slice(table);
                self.sprite_base_latch = self.sprite_base;
                self.generation = self.generation.wrapping_add(1);
            }
        }
        // With more than one main mode on, the card draws them in turn,
        // one per frame (reference section 4.5), so every frame differs.
        if self.main_modes().len() > 1 {
            self.generation = self.generation.wrapping_add(1);
        }
    }

    /// Changes whenever the rendered picture may have changed.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn modes(&self) -> Modes {
        self.modes
    }

    /// The window byte at `offset` as the host would read it back
    /// (registers are SRAM locations: a read returns the last value written).
    pub fn register(&self, offset: u8) -> u8 {
        self.sram[offset as usize]
    }

    /// The Pico's copy of video memory at `offset_in_bank` of `bank`
    /// (0 = window offset `$0000`, 1 = `$1000`, ...).
    pub fn bank_byte(&self, bank: u8, offset_in_bank: u16) -> u8 {
        let idx = ((bank as usize) << 12) | (offset_in_bank as usize & 0x0FFF);
        self.vb(idx)
    }

    /// The Pico's copy of video memory at `offset` (`$0000-$9FFF`).
    pub fn vram_byte(&self, offset: usize) -> u8 {
        self.vb(offset)
    }

    /// One row (0..7) of character generator glyph `code`. Text mode shows
    /// bits 0-6, bit 0 leftmost.
    pub fn glyph_row(&self, code: u8, row: usize) -> u8 {
        self.chargen[code as usize * 8 + (row & 7)]
    }

    /// The 16 colors in use, after rounding to the card's 9-bit DAC.
    pub fn palette(&self) -> [[u8; 3]; 16] {
        let mut out = [[0u8; 3]; 16];
        for (i, entry) in out.iter_mut().enumerate() {
            for (c, ch) in entry.iter_mut().enumerate() {
                let v = if self.modes.custom_palette {
                    self.vram[PALETTE_TABLE + i * 3 + c]
                } else {
                    BUILTIN_PALETTE[i][c]
                };
                *ch = quantize_channel(v);
            }
        }
        out
    }

    #[inline]
    fn vb(&self, off: usize) -> u8 {
        if off < VRAM_SIZE {
            self.vram[off]
        } else {
            0
        }
    }

    fn main_modes(&self) -> Vec<MainMode> {
        let m = &self.modes;
        let mut v = Vec::with_capacity(4);
        if m.text {
            v.push(MainMode::Text);
        }
        if m.lores {
            v.push(MainMode::Lores);
        }
        if m.hires {
            v.push(MainMode::Hires);
        }
        if m.multicolor {
            v.push(MainMode::Multicolor);
        }
        v
    }

    /// Draw the current picture.
    pub fn render(&self) -> Frame {
        let mut px = vec![BORDER; SRC_W * SRC_H];
        let modes = self.main_modes();
        if !modes.is_empty() {
            match modes[(self.frame % modes.len() as u64) as usize] {
                MainMode::Text => self.draw_text_rows(&mut px, 0, 24),
                MainMode::Lores => self.draw_lores(&mut px),
                MainMode::Hires => self.draw_hires(&mut px),
                MainMode::Multicolor => self.draw_multicolor(&mut px),
            }
        }
        Frame { pixels: px, palette: self.palette(), scanlines: self.modes.scanlines }
    }

    /// Text rows `row0..row1` of the selected text page: 7x8 cells, 560
    /// pixels wide after a 40 pixel left border (reference section 6).
    fn draw_text_rows(&self, px: &mut [u8], row0: usize, row1: usize) {
        let cols = if self.modes.col80 { 80 } else { 40 };
        let scale = 80 / cols;
        let (chars, colors) = if self.modes.page1 { (0x1000, 0x1800) } else { (0x2000, 0x2800) };
        for row in row0..row1 {
            for col in 0..cols {
                let cell = row * cols + col;
                let ch = self.vb(chars + cell) as usize;
                let attr = self.vb(colors + cell);
                let fg = attr & 0x0F;
                let bg = attr >> 4;
                for gy in 0..8 {
                    let bits = self.chargen[ch * 8 + gy];
                    let line = (row * 8 + gy) * SRC_W;
                    for gx in 0..7 {
                        let c = if (bits >> gx) & 1 != 0 { fg } else { bg };
                        let x0 = 40 + (col * 7 + gx) * scale;
                        for s in 0..scale {
                            px[line + x0 + s] = c;
                        }
                    }
                }
            }
        }
    }

    /// Lores / Double Lores (reference section 8). Page select is reversed.
    fn draw_lores(&self, px: &mut [u8]) {
        let dbl = self.modes.double_lores;
        let (bpr, bw) = if dbl { (80, 7) } else { (40, 14) };
        let base = if self.modes.page1 { 0x2000 } else { 0x1000 };
        let lines = if self.modes.mixed { 160 } else { 192 };
        for y in 0..lines {
            let row = y / 8;
            let lower = (y % 8) >= 4;
            for b in 0..bpr {
                let v = self.vb(base + row * bpr + b);
                let c = if lower { v >> 4 } else { v & 0x0F };
                let x0 = 40 + b * bw;
                for s in 0..bw {
                    px[y * SRC_W + x0 + s] = c;
                }
            }
        }
        if self.modes.mixed {
            self.draw_text_rows(px, 20, 24);
        }
    }

    /// Hires family (reference section 9). Mono beats Quad beats Double.
    fn draw_hires(&self, px: &mut [u8]) {
        let m = &self.modes;
        let lines = if m.mixed { 160 } else { 192 };
        let page_base = if m.page1 { 0x2000 } else { 0x6000 };
        for y in 0..lines {
            let line = y * SRC_W;
            if m.mono_hires {
                let base = page_base + y * 35;
                for p in 0..280 {
                    let bit = (self.vb(base + p / 8) >> (7 - (p % 8))) & 1;
                    let c = if bit != 0 { 15 } else { 0 };
                    px[line + 40 + p * 2] = c;
                    px[line + 40 + p * 2 + 1] = c;
                }
            } else if m.quad_hires {
                let base = page_base + y * 70;
                for p in 0..560 {
                    let bit = (self.vb(base + p / 8) >> (7 - (p % 8))) & 1;
                    px[line + 40 + p] = if bit != 0 { 15 } else { 0 };
                }
            } else if m.double_hires {
                let base = 0x2000 + y * 140; // one page only
                for p in 0..280 {
                    let b = self.vb(base + p / 2);
                    let c = if p & 1 == 0 { b & 0x0F } else { b >> 4 };
                    px[line + 40 + p * 2] = c;
                    px[line + 40 + p * 2 + 1] = c;
                }
            } else {
                let base = page_base + y * 70;
                for p in 0..140 {
                    let b = self.vb(base + p / 2);
                    let c = if p & 1 == 0 { b & 0x0F } else { b >> 4 };
                    for s in 0..4 {
                        px[line + 40 + p * 4 + s] = c;
                    }
                }
            }
        }
        if m.mixed {
            self.draw_text_rows(px, 20, 24);
        }
    }

    /// Multicolor tiles, scrolling, sprites and the scroll mask
    /// (reference section 7).
    fn draw_multicolor(&self, px: &mut [u8]) {
        let m = &self.modes;
        let cols = if m.col80 { 80 } else { 40 };
        let steps_per_tile = if m.col80 { 4 } else { 8 };
        let steps_per_px = steps_per_tile / 4;
        let area = if m.mixed { 160 } else { 192 };
        let (tiles, colors, multi) = if m.page1 { (0x1000, 0x1800, 0x3000) } else { (0x2000, 0x2800, 0x3800) };
        let sx0 = self.scroll_x as usize % 320;
        let sy0 = self.scroll_y as usize % area;

        for y in 0..area {
            let my = (y + sy0) % area;
            let trow = my / 8;
            let gy = my % 8;
            for step in 0..320 {
                let mx = (step + sx0) % 320;
                let cell = trow * cols + mx / steps_per_tile;
                let tp = (mx % steps_per_tile) / steps_per_px;
                let glyph = self.vb(tiles + cell) as usize;
                let color = self.vb(colors + cell);
                let mc = self.vb(multi + cell);
                let c = match (self.chargen[glyph * 8 + gy] >> (tp * 2)) & 0x03 {
                    0 => mc >> 4,       // BG2
                    1 => color >> 4,    // BG
                    2 => mc & 0x0F,     // FG2
                    _ => color & 0x0F,  // FG
                };
                px[y * SRC_W + step * 2] = c;
                px[y * SRC_W + step * 2 + 1] = c;
            }
        }

        if m.sprites {
            self.draw_sprites(px, area);
        }

        let mask_color = self.scroll_mask >> 4;
        if self.scroll_mask & 0x01 != 0 {
            let w = if m.col80 { 8 } else { 16 };
            for y in 0..area {
                for x in 0..w {
                    px[y * SRC_W + x] = mask_color;
                }
            }
        }
        if self.scroll_mask & 0x02 != 0 {
            for y in 0..8 {
                for x in 0..SRC_W {
                    px[y * SRC_W + x] = mask_color;
                }
            }
        }

        if m.mixed {
            self.draw_text_rows(px, 20, 24);
        }
    }

    /// Sprites from the latched table, sprite 0 in front (reference 7.8).
    /// Positions are in steps (2 screen pixels) and source lines.
    fn draw_sprites(&self, px: &mut [u8], area: usize) {
        for n in (0..32).rev() {
            let e = &self.sprite_latch[n * 8..n * 8 + 8];
            let flags = e[5];
            if flags & 0x01 == 0 {
                continue;
            }
            let x = i16::from_le_bytes([e[0], e[1]]) as i32;
            let y = i16::from_le_bytes([e[2], e[3]]) as i32;
            let addr = self.sprite_base_latch as usize * 0x100 + e[4] as usize * 128;
            if addr + 128 > VRAM_SIZE {
                continue; // pattern would run past $9FFF: not drawn
            }
            let scale: i32 = if flags & 0x08 != 0 { 2 } else { 1 };
            let size = 16 * scale;
            let offset = flags >> 4;
            for dy in 0..size {
                let sy = y + dy;
                if sy < 0 || sy >= area as i32 {
                    continue;
                }
                let mut r = (dy / scale) as usize;
                if flags & 0x04 != 0 {
                    r = 15 - r;
                }
                for dx in 0..size {
                    let sx = x + dx;
                    if !(0..320).contains(&sx) {
                        continue;
                    }
                    let mut c = (dx / scale) as usize;
                    if flags & 0x02 != 0 {
                        c = 15 - c;
                    }
                    let b = self.vram[addr + r * 8 + c / 2];
                    let v = if c & 1 == 0 { b & 0x0F } else { b >> 4 };
                    if v == 0 {
                        continue; // transparent
                    }
                    let color = (v + offset) & 0x0F;
                    let o = sy as usize * SRC_W + sx as usize * 2;
                    px[o] = color;
                    px[o + 1] = color;
                }
            }
        }
    }
}

impl Default for VideoCard {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(f: &Frame, x: usize, y: usize) -> u8 {
        f.pixels[y * SRC_W + x]
    }

    #[test]
    fn power_on_is_40_column_text_page_1() {
        let v = VideoCard::new();
        let m = v.modes();
        assert!(m.text && m.page1 && !m.col80 && !m.multicolor && !m.custom_palette);
    }

    #[test]
    fn on_off_registers_follow_bit_rules() {
        let mut v = VideoCard::new();
        v.write(REG_80COL as u32, 0x01);
        assert!(v.modes().col80);
        v.write(REG_80COL as u32, 0x00); // no change
        assert!(v.modes().col80);
        v.write(REG_80COL as u32, 0x03); // both bits: off
        assert!(!v.modes().col80);
        v.write(REG_DISPLAY_PAGE as u32, 0x02);
        assert!(!v.modes().page1);
    }

    #[test]
    fn chargen_address_auto_advances_into_next_glyph_and_wraps() {
        let mut v = VideoCard::new();
        v.write(REG_CHARGEN_OFFSET as u32, 0xFF);
        for i in 0..9u8 {
            v.write(REG_CHARGEN_DATA as u32, 0x10 + i);
        }
        assert_eq!(v.glyph_row(0xFF, 0), 0x10);
        assert_eq!(v.glyph_row(0xFF, 7), 0x17);
        assert_eq!(v.glyph_row(0x00, 0), 0x18, "address wraps from glyph 255 to glyph 0");
    }

    #[test]
    fn writes_outside_window_reach_only_upper_pico_memory() {
        let mut v = VideoCard::new();
        v.write_outside(0xF0000, 0x5A); // offset $8000
        v.write_outside(0xF1FFF, 0x5B); // offset $9FFF
        v.write_outside(0xF2000, 0x5C); // would be $A000: ignored
        assert_eq!(v.vram_byte(0x8000), 0x5A);
        assert_eq!(v.vram_byte(0x9FFF), 0x5B);
        assert_eq!(v.read(0x0000), 0x00, "outside writes never touch the SRAM");
    }

    #[test]
    fn text_80_column_layout_and_7_pixel_cells() {
        let mut v = VideoCard::new();
        v.write(REG_80COL as u32, 0x01);
        v.write(REG_CHARGEN_OFFSET as u32, 0x01);
        v.write(REG_CHARGEN_DATA as u32, 0b0100_0001); // row 0: pixels 0 and 6
        v.write(0x1000 + 2, 0x01); // row 0, col 2
        v.write(0x1800 + 2, 0x1F); // white on blue
        let f = v.render();
        let x0 = 40 + 2 * 7;
        assert_eq!(at(&f, x0, 0), 15);
        assert_eq!(at(&f, x0 + 1, 0), 1);
        assert_eq!(at(&f, x0 + 6, 0), 15);
        assert_eq!(at(&f, 0, 0), BORDER, "40 pixel left border");
        assert_eq!(at(&f, 600, 0), BORDER, "image ends at 600");
    }

    #[test]
    fn custom_palette_rounds_to_9_bit_color() {
        let mut v = VideoCard::new();
        v.write(PALETTE_TABLE as u32 + 3, 0xFF); // entry 1 red
        v.write(PALETTE_TABLE as u32 + 4, 0x80); // entry 1 green
        v.write(REG_PALETTE_SELECT as u32, 0x01);
        assert_eq!(v.palette()[1], [0xFF, 0x92, 0x00]);
        v.write(REG_PALETTE_SELECT as u32, 0x02);
        assert_eq!(v.palette()[15], [0xFF, 0xFF, 0xFF]);
    }

    #[test]
    fn multicolor_tile_pixels_and_scroll() {
        let mut v = VideoCard::new();
        v.write(REG_TEXT_MODE as u32, 0x02);
        v.write(REG_MULTICOLOR as u32, 0x01); // 40 column tiles
        v.write(REG_CHARGEN_OFFSET as u32, 0x80);
        v.write(REG_CHARGEN_DATA as u32, 0x1B); // FG, FG2, BG, BG2 left to right
        v.write(0x1000, 0x80);
        v.write(0x1800, 0x21); // BG=2, FG=1
        v.write(0x3000, 0x43); // BG2=4, FG2=3
        let f = v.render();
        assert_eq!(at(&f, 0, 0), 1);
        assert_eq!(at(&f, 4, 0), 3);
        assert_eq!(at(&f, 8, 0), 2);
        assert_eq!(at(&f, 12, 0), 4);

        // Scroll X by one tile pixel (2 steps in 40 column mode).
        v.write(REG_SCROLL_X_LO as u32, 2);
        assert_eq!(v.render().pixels[0], 1, "X low byte is held until $12");
        v.write(REG_SCROLL_X_HI as u32, 0);
        assert_eq!(at(&v.render(), 0, 0), 3);
    }

    #[test]
    fn sprites_draw_over_tiles_respect_hold_and_transparency() {
        let mut v = VideoCard::new();
        v.write(REG_TEXT_MODE as u32, 0x02);
        v.write(REG_MULTICOLOR as u32, 0x01);
        // Pattern 0 at $4000: row 0 = pixel 0 color 5, pixel 1 transparent.
        v.write(0x4000, 0x05);
        // Sprite 0 at X=10, Y=3, pattern 0, shown, color offset 1.
        let s = SPRITE_TABLE as u32;
        v.write(s, 10);
        v.write(s + 2, 3);
        v.write(s + 5, 0x11);
        v.write(REG_SPRITES as u32, 0x01);
        assert_eq!(at(&v.render(), 20, 3), 0, "table not latched before frame start");
        v.start_frame();
        let f = v.render();
        assert_eq!(at(&f, 20, 3), 6, "5 + offset 1");
        assert_eq!(at(&f, 21, 3), 6, "a sprite pixel is 2 screen pixels wide");
        assert_eq!(at(&f, 22, 3), 0, "pixel value 0 is transparent");

        v.write(REG_SPRITE_HOLD as u32, 0x01);
        v.write(s, 50);
        v.start_frame();
        assert_eq!(at(&v.render(), 20, 3), 6, "held table keeps the old position");
        v.write(REG_SPRITE_HOLD as u32, 0x02);
        v.start_frame();
        assert_eq!(at(&v.render(), 100, 3), 6);
    }

    #[test]
    fn hires_16_color_and_mono() {
        let mut v = VideoCard::new();
        v.write(REG_TEXT_MODE as u32, 0x02);
        v.write(REG_HIRES as u32, 0x01);
        v.write(0x2000, 0xA3); // left pixel 3, right pixel 10
        let f = v.render();
        assert_eq!(at(&f, 40, 0), 3);
        assert_eq!(at(&f, 44, 0), 10);
        v.write(REG_MONO_HIRES as u32, 0x01);
        v.write(0x2000 + 35, 0x80); // line 1, leftmost pixel
        let f = v.render();
        assert_eq!(at(&f, 40, 1), 15);
        assert_eq!(at(&f, 42, 1), 0);
    }

    #[test]
    fn device_command_save_and_load() {
        let mut v = VideoCard::new();
        v.write(REG_CHARGEN_OFFSET as u32, 0x41);
        v.write(REG_CHARGEN_DATA as u32, 0x7F);
        v.write(REG_EXECUTE as u32, 0x02); // save
        v.write(REG_EXECUTE as u32, 0x00); // defaults
        assert_ne!(v.glyph_row(0x41, 0), 0x7F);
        v.write(REG_EXECUTE as u32, 0x01); // load saved
        assert_eq!(v.glyph_row(0x41, 0), 0x7F);
    }
}
