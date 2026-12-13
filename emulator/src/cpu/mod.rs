pub mod flags;
pub mod opcodes;

use flags::Flags;

/// 65C02 CPU state.
///
/// The instruction set is the WDC W65C02S's: every program in this repo
/// that uses CMOS-only opcodes (PHX/PLX, STZ, BRA, `(zp)` addressing --
/// wyrmhold, speedscript) assumes a 65C02, so CMOS behavior is
/// unconditional: decimal-mode flags are valid, `JMP ($xxFF)` does not wrap
/// within the page, BRK/IRQ clear D, and undefined opcodes are NOPs of the
/// documented lengths.
#[derive(Debug, Default)]
pub struct Cpu {
    pub a: u8,
    pub x: u8,
    pub y: u8,
    pub sp: u8,
    pub pc: u16,
    pub p: Flags,
    /// Set by WAI: no instructions execute until an IRQ or NMI arrives.
    pub waiting: bool,
    /// Set by STP: the clock is stopped until the next RESET.
    pub stopped: bool,
}

impl Cpu {
    pub fn new() -> Self {
        Cpu {
            sp: 0xFF,
            ..Default::default()
        }
    }

    /// Execute one instruction.  Returns cycles consumed. While halted by
    /// WAI or STP, returns 1 (one idle clock) without executing anything.
    pub fn step<R, W>(&mut self, mut read: R, mut write: W) -> u32
    where
        R: FnMut(u16) -> u8,
        W: FnMut(u16, u8),
    {
        if self.stopped || self.waiting {
            return 1;
        }
        opcodes::execute(self, &mut read, &mut write)
    }

    /// Drive the RESET sequence: load PC from $FFFC/$FFFD, set I, clear D.
    pub fn reset<R>(&mut self, mut read: R)
    where
        R: FnMut(u16) -> u8,
    {
        let lo = read(0xFFFC) as u16;
        let hi = read(0xFFFD) as u16;
        self.pc = (hi << 8) | lo;
        self.p.set(flags::I, true);
        self.p.set(flags::D, false);
        self.sp = 0xFF;
        self.waiting = false;
        self.stopped = false;
    }

    /// Present an asserted (level-sensitive) IRQ line to the CPU, between
    /// instructions. Returns the cycles spent entering the handler, or 0
    /// when the interrupt is masked by the I flag. A pending IRQ always
    /// releases WAI, even when masked (execution then simply continues with
    /// the next instruction, as on the W65C02S).
    pub fn irq<R, W>(&mut self, mut read: R, mut write: W) -> u32
    where
        R: FnMut(u16) -> u8,
        W: FnMut(u16, u8),
    {
        if self.stopped {
            return 0;
        }
        self.waiting = false;
        if self.p.get(flags::I) {
            return 0;
        }
        opcodes::interrupt(self, &mut read, &mut write, 0xFFFE);
        7
    }

    /// Take a non-maskable interrupt (edge already detected by the caller).
    pub fn nmi<R, W>(&mut self, mut read: R, mut write: W) -> u32
    where
        R: FnMut(u16) -> u8,
        W: FnMut(u16, u8),
    {
        if self.stopped {
            return 0;
        }
        self.waiting = false;
        opcodes::interrupt(self, &mut read, &mut write, 0xFFFA);
        7
    }
}
