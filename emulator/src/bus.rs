use crate::acia::Acia;
use crate::config::Config;
use crate::disk::DiskImage;
use crate::mmu::{Mmu, IO_PHYSICAL_PAGE, ROM_PHYSICAL_PAGE};
use crate::peripherals::Peripherals;
use crate::rom::Rom;
use crate::rtc::Rtc;
use crate::sound::SoundCard;
use crate::video::{VideoCard, VIDEO_PHYSICAL_BASE, VIDEO_PHYSICAL_PAGE_START};
pub use crate::xt_ide::XtIde;

/// PC6502 system bus.
///
/// CPU address map (MMU disabled / identity task-0):
///   $0000–$DFFF  — 56 KiB SRAM (physical $00000–$0DFFF)
///   $E000–$EFFF  — I/O overlay (decoded below)
///   $F000–$FFFF  — ROM (4 KiB, write-protected)
///
/// Physical address space (20-bit, 1 MiB):
///   $00000–$7FFFF — 512 KiB SRAM
///   $80000–$F7FFF — ISA memory space, unclaimed (reads open-bus)
///   $F8000–$FFFFF — video card window (Video_PROGRAMMERS_REFERENCE.md)
///   I/O and ROM overlap at CPU-visible addresses when MMU is disabled.
///
/// I/O sub-map ($E000–$EFFF):
///   $E100–$E102  — Dual ESP (absent device stub)
///   $E230–$E23F  — ISA sound card 8255 (default `sound_io_base`; four
///                  registers mirrored, Sound_PROGRAMMERS_REFERENCE.md)
///   $E260–$E261  — CH375 (absent device stub)
///   $E300–$E30E  — XT-IDE
///   $E3E0–$E3FF  — Multi-I/O card: IEC, LPT, VT82C42 keyboard/mouse
///                  (Multiio_PROGRAMMERS_REFERENCE.md)
///   $EF84–$EF87  — ACIA 6551
///   $EF90–$EF9F  — RTC-72421/72423
///   $EFD0–$EFDF  — MMU edit window
///   $EFE0–$EFE7  — MMU control registers
///   All other $E000–$EFFF — open-bus (read) / discard (write)
pub struct Bus {
    ram: Vec<u8>,
    rom: Rom,
    acia: Acia,
    mmu: Mmu,
    xt_ide: XtIde,
    rtc: Rtc,
    peripherals: Peripherals,
    video: VideoCard,
    sound: SoundCard,
    /// CPU address of the sound card's 16-byte block (`$E000 + io base`).
    sound_base: u16,
    /// CPU cycles executed so far; `Machine::step_one` advances it. The
    /// sound card uses it to time register writes.
    pub clock: u64,
    open_bus: u8,
    /// OQ-R0.7 — when true, I/O/ROM decode is derived from the *physical*
    /// page after MMU translation for every address, so a task that remaps a
    /// low logical page onto physical `$0E`/`$0F` still reaches I/O/ROM
    /// instead of aliasing into RAM. When false (default), only the identity
    /// case is honored: `$E000-$FFFF` decode as I/O/ROM by CPU address alone,
    /// matching the one case confirmed on hardware (MEM §3.2, R0.7).
    io_rom_always: bool,
    /// See `Config::isa_ram_writes_visible`.
    isa_ram_writes_visible: bool,
}

impl Bus {
    pub fn new(cfg: &Config, rom: Rom, disk: Option<DiskImage>) -> Self {
        let open_bus = cfg.open_bus.value;
        let printer = cfg.printer_output.as_ref().and_then(|p| {
            match std::fs::OpenOptions::new().create(true).append(true).open(p) {
                Ok(f) => Some(f),
                Err(e) => {
                    eprintln!("Printer: ERROR — cannot open '{p}': {e} (no printer attached)");
                    None
                }
            }
        });
        Bus {
            ram: vec![0u8; 512 * 1024],
            rom,
            acia: Acia::new(cfg),
            mmu: Mmu::new(cfg),
            xt_ide: XtIde::new(disk, open_bus),
            rtc: Rtc::new(cfg),
            peripherals: Peripherals::with_printer(open_bus, printer),
            video: VideoCard::new(),
            sound: SoundCard::new(cfg.cpu_hz),
            sound_base: 0xE000 | (cfg.sound_io_base & 0x3F0),
            clock: 0,
            open_bus,
            io_rom_always: cfg.io_rom_always,
            isa_ram_writes_visible: cfg.isa_ram_writes_visible,
        }
    }

    pub fn read(&mut self, addr: u16) -> u8 {
        if self.io_rom_always {
            if let Some(phys) = self.mmu.translate_addr(addr) {
                return self.read_physical(phys);
            }
        }
        match addr {
            0xF000..=0xFFFF => self.rom.read(addr - 0xF000),
            0xE000..=0xEFFF => self.io_read(addr),
            _ => self.phys_read(self.translate_ram(addr)),
        }
    }

    pub fn write(&mut self, addr: u16, val: u8) {
        if self.io_rom_always {
            if let Some(phys) = self.mmu.translate_addr(addr) {
                self.write_physical(phys, val);
                return;
            }
        }
        match addr {
            0xF000..=0xFFFF => {} // ROM write protection (BR-8)
            0xE000..=0xEFFF => self.io_write(addr, val),
            _ => self.ram_write(self.translate_ram(addr), val),
        }
    }

    /// Decode a translated physical address by *physical* page, giving I/O
    /// and ROM overlays precedence over RAM regardless of which logical
    /// address reached them (OQ-R0.7, `io_rom_always` path only).
    fn read_physical(&mut self, phys: u32) -> u8 {
        let page = (phys >> 12) as u8;
        let offset = (phys & 0x0FFF) as u16;
        match page {
            IO_PHYSICAL_PAGE => self.io_read(0xE000 | offset),
            ROM_PHYSICAL_PAGE => self.rom.read(offset),
            _ => self.phys_read(phys as usize),
        }
    }

    fn write_physical(&mut self, phys: u32, val: u8) {
        let page = (phys >> 12) as u8;
        let offset = (phys & 0x0FFF) as u16;
        match page {
            IO_PHYSICAL_PAGE => self.io_write(0xE000 | offset, val),
            ROM_PHYSICAL_PAGE => {} // ROM write protection (BR-8)
            _ => self.ram_write(phys as usize, val),
        }
    }

    /// Route a physical memory write: the video window (`$F8`-`$FF`), RAM,
    /// or an unclaimed ISA memory page. Shared by both bus paths:
    /// `write_physical`'s catch-all (`io_rom_always`) and the default
    /// identity-mapped path.
    ///
    /// The video card's Pico sees every ISA memory write: those outside its
    /// window land in its write-only `$8000-$9FFF` area
    /// (Video_PROGRAMMERS_REFERENCE.md section 2.1).
    fn ram_write(&mut self, phys: usize, val: u8) {
        let phys = phys & 0xFFFFF;
        if (phys >> 12) as u8 >= VIDEO_PHYSICAL_PAGE_START {
            self.video.write(phys as u32 - VIDEO_PHYSICAL_BASE, val);
            return;
        }
        if phys < self.ram.len() {
            self.ram[phys] = val;
            if self.isa_ram_writes_visible {
                self.video.write_outside(phys as u32, val);
            }
            return;
        }
        self.video.write_outside(phys as u32, val);
    }

    fn translate_ram(&self, addr: u16) -> usize {
        // When MMU is enabled, translate through the active task's map.
        // Identity map: physical = logical for task-0 in CPU $0000–$DFFF.
        // Physical pages above $7F are holes (BR-9); those reads return open-bus
        // (handled by the caller checking against ram.len()).
        match self.mmu.translate_addr(addr) {
            Some(phys) => phys as usize,
            None => addr as usize,
        }
    }

    fn io_read(&mut self, addr: u16) -> u8 {
        let lo = (addr & 0xFF) as u8;
        match addr {
            // Sound card 8255 (16-byte block, registers mirrored every 4)
            a if a & 0xFFF0 == self.sound_base => self.sound.read((a & 3) as u8),
            // XT-IDE $E300–$E30E
            0xE300..=0xE30E => self.xt_ide.read((addr - 0xE300) as u8),
            // Probe tolerance: $E30F–$E330 are silently ignored on reads too
            0xE30F..=0xE330 => self.open_bus,
            // ESP $E100–$E102
            0xE100..=0xE102 => self.peripherals.esp_read(lo),
            // CH375 $E260–$E261
            0xE260..=0xE261 => self.peripherals.ch375_read(lo),
            // Multi-I/O $E3E0–$E3FF
            0xE3E0..=0xE3FF => self.peripherals.multiio_read((addr - 0xE3E0) as u8),
            // ACIA $EF84–$EF87
            0xEF84..=0xEF87 => self.acia.read((addr - 0xEF84) as u8),
            // RTC $EF90–$EF9F
            0xEF90..=0xEF9F => self.rtc.read((addr - 0xEF90) as u8),
            // MMU edit window $EFD0–$EFDF
            0xEFD0..=0xEFDF => self.mmu.io_read((addr - 0xEFD0) as u8),
            // MMU control $EFE0–$EFE7
            0xEFE0..=0xEFE7 => self.mmu.io_read(0x10 + (addr - 0xEFE0) as u8),
            // Open-bus regions (BR-6)
            _ => self.open_bus,
        }
    }

    fn io_write(&mut self, addr: u16, val: u8) {
        let lo = (addr & 0xFF) as u8;
        match addr {
            // Sound card 8255
            a if a & 0xFFF0 == self.sound_base => self.sound.write((a & 3) as u8, val, self.clock),
            // XT-IDE $E300–$E330 (probe writes must not crash: BR-5)
            0xE300..=0xE330 => self.xt_ide.write((addr - 0xE300) as u8, val),
            // ESP
            0xE100..=0xE102 => self.peripherals.esp_write(lo, val),
            // CH375
            0xE260..=0xE261 => self.peripherals.ch375_write(lo, val),
            // Multi-I/O
            0xE3E0..=0xE3FF => self.peripherals.multiio_write((addr - 0xE3E0) as u8, val),
            // ACIA
            0xEF84..=0xEF87 => self.acia.write((addr - 0xEF84) as u8, val),
            // RTC
            0xEF90..=0xEF9F => self.rtc.write((addr - 0xEF90) as u8, val),
            // MMU edit window
            0xEFD0..=0xEFDF => self.mmu.io_write((addr - 0xEFD0) as u8, val),
            // MMU control
            0xEFE0..=0xEFE7 => self.mmu.io_write(0x10 + (addr - 0xEFE0) as u8, val),
            // Everything else: silently discard
            _ => {}
        }
    }

    pub fn acia(&self) -> &Acia {
        &self.acia
    }

    pub fn acia_mut(&mut self) -> &mut Acia {
        &mut self.acia
    }

    pub fn mmu(&self) -> &Mmu {
        &self.mmu
    }

    pub fn xt_ide_mut(&mut self) -> &mut XtIde {
        &mut self.xt_ide
    }

    /// Read directly from physical memory by physical address, bypassing
    /// MMU translation and I/O/ROM decode. Used internally once a physical
    /// page is already known to be plain RAM or video (BR-9 holes and pages
    /// below the video card still fall through to open-bus), and by gate
    /// tests to verify physical memory written through MMU mappings.
    pub fn phys_read(&self, phys: usize) -> u8 {
        if (phys >> 12) as u8 >= VIDEO_PHYSICAL_PAGE_START {
            return self.video.read(phys as u32 - VIDEO_PHYSICAL_BASE);
        }
        if phys < self.ram.len() {
            self.ram[phys]
        } else {
            self.open_bus
        }
    }

    /// The memory-mapped video card (physical pages `$F8`-`$FF`), for the
    /// video server / frame-rendering frontend and gate tests.
    pub fn video(&self) -> &VideoCard {
        &self.video
    }

    pub fn video_mut(&mut self) -> &mut VideoCard {
        &mut self.video
    }

    pub fn peripherals(&self) -> &Peripherals {
        &self.peripherals
    }

    /// Deliver one raw PS/2 (set 2) byte from the host keyboard to the
    /// Multi-I/O keyboard controller, as if the keyboard sent it (pe-ke69).
    /// The run loop feeds browser keystrokes through here; gate tests call
    /// it directly to drive the same $E3FE/$E3FF path firmware polls.
    pub fn push_scancode(&mut self, byte: u8) {
        self.peripherals.push_scancode(byte);
    }

    /// Host mouse motion (screen sense, +dy down) and buttons (bit 0 left,
    /// 1 right, 2 middle) for the Multi-I/O PS/2 mouse port.
    pub fn push_mouse(&mut self, dx: i32, dy: i32, buttons: u8) {
        self.peripherals.push_mouse(dx, dy, buttons);
    }

    /// The ISA sound card.
    pub fn sound(&self) -> &SoundCard {
        &self.sound
    }

    pub fn sound_mut(&mut self) -> &mut SoundCard {
        &mut self.sound
    }

    /// Bring the sound card up to the current CPU cycle and take the audio
    /// it rendered (interleaved stereo `i16`, `sound::SAMPLE_RATE`).
    pub fn take_audio(&mut self) -> Vec<i16> {
        self.sound.catch_up(self.clock);
        self.sound.take_samples()
    }

    /// Buttons held on joystick `port` (0 or 1): bit 0 up, 1 down, 2 left,
    /// 3 right, 4 fire A, 5 fire B; 1 = pressed.
    pub fn set_joystick(&mut self, port: u8, pressed: u8) {
        self.sound.set_joystick(port, pressed);
    }

    /// Level of the CPU's IRQ line: any slot card requesting an interrupt.
    /// Only the Multi-I/O keyboard controller can (when its command byte
    /// enables it); the shipped BIOS polls with interrupts off.
    pub fn irq_line(&self) -> bool {
        self.peripherals.irq()
    }
}
