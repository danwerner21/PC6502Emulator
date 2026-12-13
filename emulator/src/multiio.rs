//! ISA Multi I/O card, board revision v1.1, modeled from
//! `Multiio_PROGRAMMERS_REFERENCE.md` (repo root).
//!
//! The PC6502 BIOS puts the card's 32-byte block at I/O base `$3E0`
//! (`bios_multi.asm`: `MULTIO_BASE = PC6502_IO+$3E0`), i.e. CPU
//! `$E3E0-$E3FF`. Offsets below are relative to that base:
//!
//! | Offset    | Read                         | Write                    |
//! |-----------|------------------------------|--------------------------|
//! | `$00-$0F` | IEC lines in                 | IEC lines out            |
//! | `$10`     | parallel data (pins)         | parallel data latch      |
//! | `$11`     | parallel status              | ignored                  |
//! | `$12`     | parallel control             | parallel control latch   |
//! | `$1E`     | keyboard controller data     | keyboard controller data |
//! | `$1F`     | keyboard controller status   | keyboard controller cmd  |
//!
//! The keyboard controller is an 8042-compatible VT82C42 with a PS/2
//! keyboard on one port and a PS/2 mouse on the other. Host keystrokes and
//! mouse motion come from the browser session (`video_server`).

use std::collections::VecDeque;
use std::fs::File;
use std::io::Write;

/// 8042 scan code translation (set 2 -> set 1) for codes `$00-$7F`; codes
/// `$80-$FF` pass through except `$83` (F7) -> `$41` and `$84` -> `$54`.
const XLAT: [u8; 128] = [
    0xff, 0x43, 0x41, 0x3f, 0x3d, 0x3b, 0x3c, 0x58, 0x64, 0x44, 0x42, 0x40, 0x3e, 0x0f, 0x29, 0x59,
    0x65, 0x38, 0x2a, 0x70, 0x1d, 0x10, 0x02, 0x5a, 0x66, 0x71, 0x2c, 0x1f, 0x1e, 0x11, 0x03, 0x5b,
    0x67, 0x2e, 0x2d, 0x20, 0x12, 0x05, 0x04, 0x5c, 0x68, 0x39, 0x2f, 0x21, 0x14, 0x13, 0x06, 0x5d,
    0x69, 0x31, 0x30, 0x23, 0x22, 0x15, 0x07, 0x5e, 0x6a, 0x72, 0x32, 0x24, 0x16, 0x08, 0x09, 0x5f,
    0x6b, 0x33, 0x25, 0x17, 0x18, 0x0b, 0x0a, 0x60, 0x6c, 0x34, 0x35, 0x26, 0x27, 0x19, 0x0c, 0x61,
    0x6d, 0x73, 0x28, 0x74, 0x1a, 0x0d, 0x62, 0x6e, 0x3a, 0x36, 0x1c, 0x1b, 0x75, 0x2b, 0x63, 0x76,
    0x55, 0x56, 0x77, 0x78, 0x79, 0x7a, 0x0e, 0x7b, 0x7c, 0x4f, 0x7d, 0x4b, 0x47, 0x7e, 0x7f, 0x6f,
    0x52, 0x53, 0x50, 0x4c, 0x4d, 0x48, 0x01, 0x45, 0x57, 0x4e, 0x51, 0x4a, 0x37, 0x49, 0x46, 0x54,
];

fn translate(code: u8) -> u8 {
    match code {
        0x00..=0x7F => XLAT[code as usize],
        0x83 => 0x41,
        0x84 => 0x54,
        _ => code,
    }
}

/// Status register bits (reference section 7.2).
const ST_OBF: u8 = 0x01;
const ST_SYS: u8 = 0x04;
const ST_A2: u8 = 0x08;
const ST_INH: u8 = 0x10;
const ST_AUXB: u8 = 0x20;

/// Command byte bits (reference section 7.4).
const CB_KBD_INT: u8 = 0x01;
const CB_AUX_INT: u8 = 0x02;
const CB_SYS: u8 = 0x04;
const CB_KBD_OFF: u8 = 0x10;
const CB_AUX_OFF: u8 = 0x20;
const CB_XLAT: u8 = 0x40;

/// Bytes a device holds while its port is disabled, and the most a busy
/// host can let pile up in the output buffer, before new input is dropped
/// (a real keyboard's internal buffer is about 16 bytes).
const HOLD_LIMIT: usize = 16;
const OUTPUT_LIMIT: usize = 64;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Source {
    Keyboard,
    Mouse,
}

/// What the next write to the data port (`$1E`) means.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum DataTarget {
    /// Ordinary data: goes to the keyboard.
    Keyboard,
    /// After `$60`: the new command byte.
    CommandByte,
    /// After `$61-$7F`, `$D1`: swallowed.
    Discard,
    /// After `$D2` / `$D3`: placed in the output buffer as if from the
    /// keyboard / mouse.
    EchoKeyboard,
    EchoMouse,
    /// After `$D4`: sent to the mouse.
    Mouse,
}

/// A keyboard or mouse command waiting for its argument byte.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ArgFor {
    None,
    Leds,
    Typematic,
    ScanSet,
    SampleRate,
    Resolution,
}

/// VT82C42 keyboard controller plus the PS/2 keyboard and mouse behind it.
pub struct Kbc {
    output: VecDeque<(u8, Source)>,
    command_byte: u8,
    last_write_was_command: bool,
    data_target: DataTarget,
    /// Set-2 `$F0` seen while translating: the next code is a release.
    xlat_break: bool,

    kbd_arg: ArgFor,
    kbd_scanning: bool,
    /// The keyboard's power-on self-test result (`$AA`) not yet sent. It
    /// arrives once the host has configured the controller -- real
    /// keyboards finish BAT about half a second after power-up, after the
    /// BIOS has run the controller self-test (`bios_multi.asm` reads it
    /// with "GOBBLE UP $AA FROM POWER UP, AS NEEDED").
    kbd_bat_pending: bool,
    kbd_hold: VecDeque<u8>,

    aux_arg: ArgFor,
    aux_reporting: bool,
    aux_rate: u8,
    aux_resolution: u8,
    aux_buttons: u8,
    aux_hold: VecDeque<u8>,
    /// `PC6502_KBD_TRACE`: log the guest's controller traffic to stderr.
    pub trace: bool,
}

impl Kbc {
    pub fn new() -> Self {
        Kbc {
            output: VecDeque::new(),
            command_byte: 0x00,
            last_write_was_command: false,
            data_target: DataTarget::Keyboard,
            xlat_break: false,
            kbd_arg: ArgFor::None,
            kbd_scanning: true,
            kbd_bat_pending: true,
            kbd_hold: VecDeque::new(),
            aux_arg: ArgFor::None,
            aux_reporting: false,
            aux_rate: 100,
            aux_resolution: 2,
            aux_buttons: 0,
            aux_hold: VecDeque::new(),
            trace: std::env::var_os("PC6502_KBD_TRACE").is_some(),
        }
    }

    /// Status register (`$1F` read). IBF is always clear: writes are
    /// processed at once. INH reads 1 ("not inhibited"); the reference says
    /// to ignore it. TIMEOUT and PARITY never occur.
    pub fn status(&self) -> u8 {
        let mut s = ST_INH;
        if let Some(&(_, src)) = self.output.front() {
            s |= ST_OBF;
            if src == Source::Mouse {
                s |= ST_AUXB;
            }
        }
        if self.command_byte & CB_SYS != 0 {
            s |= ST_SYS;
        }
        if self.last_write_was_command {
            s |= ST_A2;
        }
        s
    }

    /// Data register (`$1E` read): the next output-buffer byte. With
    /// nothing waiting, `empty` (the caller's open-bus value) is returned.
    pub fn read_data(&mut self, empty: u8) -> u8 {
        let b = self.output.pop_front();
        if self.trace {
            match b {
                Some((v, src)) => eprint!("[kbc] guest read {v:02X} ({src:?}), {} left\r\n", self.output.len()),
                None => eprint!("[kbc] guest read with nothing waiting\r\n"),
            }
        }
        b.map(|(v, _)| v).unwrap_or(empty)
    }

    /// The card's keyboard interrupt (jumper J2): a byte is waiting from a
    /// source whose interrupt is enabled in the command byte. It drops when
    /// the host reads `$1E`.
    pub fn irq(&self) -> bool {
        match self.output.front() {
            Some(&(_, Source::Keyboard)) => self.command_byte & CB_KBD_INT != 0,
            Some(&(_, Source::Mouse)) => self.command_byte & CB_AUX_INT != 0,
            None => false,
        }
    }

    pub fn command_byte(&self) -> u8 {
        self.command_byte
    }

    /// Controller command (`$1F` write).
    pub fn write_command(&mut self, cmd: u8) {
        if self.trace {
            eprint!("[kbc] guest command {cmd:02X}\r\n");
        }
        self.last_write_was_command = true;
        self.data_target = DataTarget::Keyboard;
        match cmd {
            0x20..=0x3F => {
                let v = if cmd == 0x20 { self.command_byte } else { 0x00 };
                self.output.push_back((v, Source::Keyboard));
            }
            0x60 => self.data_target = DataTarget::CommandByte,
            0x61..=0x7F => self.data_target = DataTarget::Discard,
            0xA7 => self.command_byte |= CB_AUX_OFF,
            0xA8 => {
                self.command_byte &= !CB_AUX_OFF;
                self.release_held();
            }
            0xA9 | 0xAB => self.output.push_back((0x00, Source::Keyboard)),
            0xAA => {
                // Controller self test: the interface resets and the
                // controller itself answers $55.
                self.output.clear();
                self.xlat_break = false;
                self.command_byte |= CB_SYS;
                self.output.push_back((0x55, Source::Keyboard));
            }
            0xAD => self.command_byte |= CB_KBD_OFF,
            0xAE => {
                self.command_byte &= !CB_KBD_OFF;
                self.send_bat_if_pending();
                self.release_held();
            }
            0xC0 => self.output.push_back((0xBF, Source::Keyboard)), // input port
            0xD0 => self.output.push_back((0xCF, Source::Keyboard)), // output port
            0xD1 => self.data_target = DataTarget::Discard, // "don't use" (section 7.3)
            0xD2 => self.data_target = DataTarget::EchoKeyboard,
            0xD3 => self.data_target = DataTarget::EchoMouse,
            0xD4 => self.data_target = DataTarget::Mouse,
            _ => {} // includes the $F0-$FF pulse commands: ignored
        }
    }

    /// Data (`$1E` write).
    pub fn write_data(&mut self, val: u8) {
        if self.trace {
            eprint!("[kbc] guest data {val:02X} -> {:?}\r\n", self.data_target);
        }
        self.last_write_was_command = false;
        let target = std::mem::replace(&mut self.data_target, DataTarget::Keyboard);
        match target {
            DataTarget::CommandByte => {
                self.command_byte = val;
                self.send_bat_if_pending();
                self.release_held();
            }
            DataTarget::Discard => {}
            DataTarget::EchoKeyboard => self.output.push_back((val, Source::Keyboard)),
            DataTarget::EchoMouse => self.output.push_back((val, Source::Mouse)),
            DataTarget::Mouse => self.mouse_command(val),
            DataTarget::Keyboard => self.keyboard_command(val),
        }
    }

    /// A raw set-2 byte the keyboard sends on its own (a host keystroke).
    /// Dropped while scanning is disabled or the buffers are full.
    pub fn key_from_host(&mut self, code: u8) {
        if self.kbd_scanning && self.output.len() < OUTPUT_LIMIT {
            self.from_keyboard(code);
            if self.trace && self.command_byte & CB_KBD_OFF != 0 {
                eprint!("[kbc] key {code:02X} held: keyboard port disabled (command byte {:02X})\r\n", self.command_byte);
            }
        } else if self.trace {
            eprint!(
                "[kbc] key {code:02X} dropped: scanning={} buffered={}\r\n",
                self.kbd_scanning,
                self.output.len()
            );
        }
    }

    /// Host mouse motion (screen sense: +dy is down) and button state
    /// (bit 0 left, 1 right, 2 middle). Sent as one 3-byte packet while
    /// data reporting is on.
    pub fn mouse_from_host(&mut self, dx: i32, dy: i32, buttons: u8) {
        self.aux_buttons = buttons & 0x07;
        if !self.aux_reporting || self.output.len() + 3 > OUTPUT_LIMIT {
            return;
        }
        let dy = -dy; // PS/2: positive Y is up
        let x_over = !(-256..=255).contains(&dx);
        let y_over = !(-256..=255).contains(&dy);
        let x = dx.clamp(-256, 255);
        let y = dy.clamp(-256, 255);
        let mut b0 = 0x08 | self.aux_buttons;
        if x < 0 {
            b0 |= 0x10;
        }
        if y < 0 {
            b0 |= 0x20;
        }
        if x_over {
            b0 |= 0x40;
        }
        if y_over {
            b0 |= 0x80;
        }
        self.from_mouse(b0);
        self.from_mouse(x as u8);
        self.from_mouse(y as u8);
    }

    fn send_bat_if_pending(&mut self) {
        if self.kbd_bat_pending && self.command_byte & CB_KBD_OFF == 0 {
            self.kbd_bat_pending = false;
            self.from_keyboard(0xAA);
        }
    }

    fn release_held(&mut self) {
        if self.command_byte & CB_KBD_OFF == 0 {
            while let Some(b) = self.kbd_hold.pop_front() {
                self.deliver_keyboard(b);
            }
        }
        if self.command_byte & CB_AUX_OFF == 0 {
            while let Some(b) = self.aux_hold.pop_front() {
                self.output.push_back((b, Source::Mouse));
            }
        }
    }

    /// A byte from the keyboard device: held while the port is disabled.
    fn from_keyboard(&mut self, b: u8) {
        if self.command_byte & CB_KBD_OFF != 0 {
            if self.kbd_hold.len() < HOLD_LIMIT {
                self.kbd_hold.push_back(b);
            }
            return;
        }
        self.deliver_keyboard(b);
    }

    /// Into the output buffer, translated to set 1 when enabled.
    fn deliver_keyboard(&mut self, b: u8) {
        if self.command_byte & CB_XLAT != 0 {
            if b == 0xF0 {
                self.xlat_break = true;
                return;
            }
            let mut t = translate(b);
            if self.xlat_break {
                t |= 0x80;
                self.xlat_break = false;
            }
            self.output.push_back((t, Source::Keyboard));
        } else {
            self.output.push_back((b, Source::Keyboard));
        }
    }

    fn from_mouse(&mut self, b: u8) {
        if self.command_byte & CB_AUX_OFF != 0 {
            if self.aux_hold.len() < HOLD_LIMIT {
                self.aux_hold.push_back(b);
            }
            return;
        }
        self.output.push_back((b, Source::Mouse));
    }

    /// A byte the host sends to the keyboard (reference section 7.6).
    fn keyboard_command(&mut self, val: u8) {
        match std::mem::replace(&mut self.kbd_arg, ArgFor::None) {
            ArgFor::Leds | ArgFor::Typematic => {
                self.from_keyboard(0xFA);
                return;
            }
            ArgFor::ScanSet => {
                self.from_keyboard(0xFA);
                if val == 0 {
                    self.from_keyboard(0x02); // only set 2 is modeled
                }
                return;
            }
            _ => {}
        }
        match val {
            0xFF => {
                self.kbd_scanning = true;
                self.from_keyboard(0xFA);
                self.from_keyboard(0xAA);
            }
            0xED => {
                self.from_keyboard(0xFA);
                self.kbd_arg = ArgFor::Leds;
            }
            0xF3 => {
                self.from_keyboard(0xFA);
                self.kbd_arg = ArgFor::Typematic;
            }
            0xF0 => {
                self.from_keyboard(0xFA);
                self.kbd_arg = ArgFor::ScanSet;
            }
            0xEE => self.from_keyboard(0xEE), // echo
            0xF2 => {
                self.from_keyboard(0xFA);
                self.from_keyboard(0xAB);
                self.from_keyboard(0x83);
            }
            0xF4 => {
                self.kbd_scanning = true;
                self.from_keyboard(0xFA);
            }
            0xF5 => {
                self.kbd_scanning = false;
                self.from_keyboard(0xFA);
            }
            0xF6..=0xFD => self.from_keyboard(0xFA),
            _ => {} // $FE resend and non-commands: no reply
        }
    }

    /// A byte the host sends to the mouse via `$D4` (reference section 7.7).
    fn mouse_command(&mut self, val: u8) {
        match std::mem::replace(&mut self.aux_arg, ArgFor::None) {
            ArgFor::SampleRate => {
                self.aux_rate = val;
                self.from_mouse(0xFA);
                return;
            }
            ArgFor::Resolution => {
                self.aux_resolution = val & 0x03;
                self.from_mouse(0xFA);
                return;
            }
            _ => {}
        }
        match val {
            0xFF => {
                self.aux_reporting = false;
                self.aux_rate = 100;
                self.aux_resolution = 2;
                self.from_mouse(0xFA);
                self.from_mouse(0xAA);
                self.from_mouse(0x00);
            }
            0xF6 => {
                self.aux_reporting = false;
                self.aux_rate = 100;
                self.aux_resolution = 2;
                self.from_mouse(0xFA);
            }
            0xF5 => {
                self.aux_reporting = false;
                self.from_mouse(0xFA);
            }
            0xF4 => {
                self.aux_reporting = true;
                self.from_mouse(0xFA);
            }
            0xF3 => {
                self.from_mouse(0xFA);
                self.aux_arg = ArgFor::SampleRate;
            }
            0xE8 => {
                self.from_mouse(0xFA);
                self.aux_arg = ArgFor::Resolution;
            }
            0xF2 => {
                self.from_mouse(0xFA);
                self.from_mouse(0x00); // standard PS/2 mouse ID
            }
            0xE9 => {
                // Status request: mode/enable/buttons, resolution, rate.
                let status = ((self.aux_reporting as u8) << 5) | self.aux_buttons;
                self.from_mouse(0xFA);
                self.from_mouse(status);
                self.from_mouse(self.aux_resolution);
                self.from_mouse(self.aux_rate);
            }
            0xEB => {
                self.from_mouse(0xFA);
                self.from_mouse(0x08 | self.aux_buttons);
                self.from_mouse(0x00);
                self.from_mouse(0x00);
            }
            _ => self.from_mouse(0xFA),
        }
    }
}

impl Default for Kbc {
    fn default() -> Self {
        Self::new()
    }
}

/// The whole card: IEC port, parallel port and keyboard controller.
pub struct MultiIo {
    open_bus: u8,
    pub kbc: Kbc,
    iec_out: u8,
    lpt_data: u8,
    lpt_ctrl: u8,
    /// Where printed bytes go; `None` = no printer attached.
    printer: Option<File>,
}

/// Parallel status with a ready printer attached: not busy, ACK high,
/// paper present, selected, no error.
const LPT_STATUS_READY: u8 = 0xD8;
/// With nothing attached: busy, offline, error -- BIOS `LPT_OUT` times out.
const LPT_STATUS_ABSENT: u8 = 0x00;

impl MultiIo {
    pub fn new(open_bus: u8, printer: Option<File>) -> Self {
        MultiIo {
            open_bus,
            kbc: Kbc::new(),
            iec_out: 0,
            lpt_data: 0,
            lpt_ctrl: 0,
            printer,
        }
    }

    /// Read at `offset` (0..$1F) from the card's base.
    pub fn read(&mut self, offset: u8) -> u8 {
        match offset & 0x1F {
            0x00..=0x0F => {
                // Bit 0 CLK, bit 1 DATA: high (1) unless this card pulls the
                // line (no other IEC device is attached). Bits 2-7 undefined.
                let clk = (self.iec_out & 0x02 == 0) as u8;
                let data = (self.iec_out & 0x04 == 0) as u8;
                (self.open_bus & 0xFC) | (data << 1) | clk
            }
            0x10 => {
                if self.lpt_ctrl & 0x20 != 0 {
                    0xFF // outputs off: nothing drives the lines
                } else {
                    self.lpt_data
                }
            }
            0x11 => {
                if self.printer.is_some() {
                    LPT_STATUS_READY
                } else {
                    LPT_STATUS_ABSENT
                }
            }
            0x12 => self.lpt_ctrl,
            0x1E => self.kbc.read_data(self.open_bus),
            0x1F => self.kbc.status(),
            _ => self.open_bus,
        }
    }

    /// Write at `offset` (0..$1F) from the card's base.
    pub fn write(&mut self, offset: u8, val: u8) {
        match offset & 0x1F {
            0x00..=0x0F => self.iec_out = val & 0x07,
            0x10 => self.lpt_data = val,
            0x12 => {
                let strobe_on = val & 0x01 != 0 && self.lpt_ctrl & 0x01 == 0;
                self.lpt_ctrl = val;
                if strobe_on {
                    if let Some(p) = self.printer.as_mut() {
                        let _ = p.write_all(&[self.lpt_data]);
                    }
                }
            }
            0x1E => self.kbc.write_data(val),
            0x1F => self.kbc.write_command(val),
            _ => {}
        }
    }

    pub fn irq(&self) -> bool {
        self.kbc.irq()
    }

    /// Last value written to the IEC output latch (bit 0 ATN, 1 CLK, 2 DATA).
    pub fn iec_out(&self) -> u8 {
        self.iec_out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAT: u8 = 0x1E;
    const CMD: u8 = 0x1F;

    fn card() -> MultiIo {
        MultiIo::new(0xEA, None)
    }

    #[test]
    fn selftest_queues_exactly_one_byte() {
        let mut m = card();
        m.write(CMD, 0xAA);
        assert_eq!(m.read(CMD) & 0x01, 0x01, "OBF set after $AA");
        assert_eq!(m.read(DAT), 0x55);
        assert_eq!(m.read(CMD) & 0x01, 0x00, "OBF clear after $55 consumed");
        assert_eq!(m.read(DAT), 0xEA, "open_bus once nothing is waiting");
    }

    #[test]
    fn status_reports_no_spurious_mouse_or_error_bits() {
        let mut m = card();
        let st = m.read(CMD);
        assert_eq!(st & 0xE2, 0x00, "AUXB/TIMEOUT/PARITY/IBF clear (open-bus $EA must not leak in)");
        m.write(CMD, 0xAA);
        assert_ne!(m.read(CMD) & 0x04, 0, "SYS set after a good self test");
        assert_ne!(m.read(CMD) & 0x08, 0, "A2: last write was a command");
    }

    #[test]
    fn bios_probe_sequence_gets_power_on_bat_then_acks() {
        // bios_multi.asm KBD_PROBE: $AA, $60/$20, wait for $AA, reset, LEDs, rate.
        let mut m = card();
        m.write(CMD, 0xAA);
        assert_eq!(m.read(DAT), 0x55);
        m.write(CMD, 0x60);
        m.write(DAT, 0x20);
        assert_eq!(m.read(DAT), 0xAA, "keyboard power-on BAT arrives once configured");
        m.write(DAT, 0xFF);
        assert_eq!(m.read(DAT), 0xFA);
        assert_eq!(m.read(DAT), 0xAA);
        m.write(DAT, 0xED);
        assert_eq!(m.read(DAT), 0xFA);
        m.write(DAT, 0x02);
        assert_eq!(m.read(DAT), 0xFA);
        m.write(DAT, 0xF3);
        assert_eq!(m.read(DAT), 0xFA);
        m.write(DAT, 0x40);
        assert_eq!(m.read(DAT), 0xFA);
        assert_eq!(m.read(CMD) & 0x01, 0x00);
        m.write(CMD, 0x60);
        m.write(DAT, 0x20);
        assert_eq!(m.read(CMD) & 0x01, 0x00, "BAT is sent only once");
    }

    #[test]
    fn read_command_byte() {
        let mut m = card();
        m.write(CMD, 0x60);
        m.write(DAT, 0x47);
        let _ = m.read(DAT); // BAT
        m.write(CMD, 0x20);
        assert_eq!(m.read(DAT), 0x47);
    }

    #[test]
    fn host_scancodes_are_fifo_raw_set_2() {
        let mut m = card();
        m.kbc.key_from_host(0x1D);
        m.kbc.key_from_host(0xF0);
        m.kbc.key_from_host(0x1D);
        assert_eq!(m.read(DAT), 0x1D);
        assert_eq!(m.read(DAT), 0xF0);
        assert_eq!(m.read(DAT), 0x1D);
        assert_eq!(m.read(CMD) & 0x01, 0x00);
    }

    #[test]
    fn translation_to_set_1() {
        let mut m = card();
        m.write(CMD, 0x60);
        m.write(DAT, 0x44); // polled, set 1 (reference 7.4)
        assert_eq!(m.read(DAT), 0xAA, "BAT passes through translation unchanged");
        for b in [0x1D, 0xF0, 0x1D, 0xE0, 0x75, 0xE0, 0xF0, 0x75] {
            m.kbc.key_from_host(b);
        }
        assert_eq!(m.read(DAT), 0x11, "W make");
        assert_eq!(m.read(DAT), 0x91, "W break");
        assert_eq!(m.read(DAT), 0xE0);
        assert_eq!(m.read(DAT), 0x48, "up arrow make");
        assert_eq!(m.read(DAT), 0xE0);
        assert_eq!(m.read(DAT), 0xC8, "up arrow break");
    }

    #[test]
    fn keyboard_interrupt_follows_command_byte() {
        let mut m = card();
        m.write(CMD, 0x60);
        m.write(DAT, 0x01);
        assert!(m.irq(), "BAT byte waiting with keyboard interrupts on");
        let _ = m.read(DAT);
        assert!(!m.irq(), "reading $1E drops the interrupt");
        m.write(CMD, 0x60);
        m.write(DAT, 0x00);
        m.kbc.key_from_host(0x1C);
        assert!(!m.irq());
    }

    #[test]
    fn mouse_reset_enable_and_packets() {
        let mut m = card();
        m.write(CMD, 0x60);
        m.write(DAT, 0x00);
        let _ = m.read(DAT); // BAT
        m.write(CMD, 0xD4);
        m.write(DAT, 0xFF);
        assert_eq!(m.read(CMD) & 0x21, 0x21, "mouse byte: OBF + AUXB");
        assert_eq!(m.read(DAT), 0xFA);
        assert_eq!(m.read(DAT), 0xAA);
        assert_eq!(m.read(DAT), 0x00);
        m.kbc.mouse_from_host(5, 5, 0);
        assert_eq!(m.read(CMD) & 0x01, 0, "no packets before $F4");
        m.write(CMD, 0xD4);
        m.write(DAT, 0xF4);
        assert_eq!(m.read(DAT), 0xFA);
        m.kbc.mouse_from_host(-3, 2, 0x01); // left button, 2 pixels down
        assert_eq!(m.read(DAT), 0x08 | 0x01 | 0x10 | 0x20);
        assert_eq!(m.read(DAT), (-3i8) as u8);
        assert_eq!(m.read(DAT), (-2i8) as u8, "PS/2 Y is positive up");
    }

    #[test]
    fn disabled_keyboard_port_holds_keys() {
        let mut m = card();
        m.write(CMD, 0x60);
        m.write(DAT, 0x00);
        let _ = m.read(DAT);
        m.write(CMD, 0xAD);
        m.kbc.key_from_host(0x1C);
        assert_eq!(m.read(CMD) & 0x01, 0);
        m.write(CMD, 0xAE);
        assert_eq!(m.read(DAT), 0x1C);
    }

    #[test]
    fn wrong_port_selftest_write_does_not_arm_response() {
        let mut m = card();
        m.write(DAT, 0xAA);
        assert_eq!(m.read(DAT), 0xEA, "no self-test response queued");
    }

    #[test]
    fn iec_lines_read_back_through_card_outputs() {
        let mut m = card();
        assert_eq!(m.read(0x00) & 0x03, 0x03, "released lines read high");
        m.write(0x00, 0x02); // pull CLK
        assert_eq!(m.read(0x00) & 0x03, 0x02);
        m.write(0x00, 0x04); // pull DATA
        assert_eq!(m.read(0x00) & 0x03, 0x01);
    }

    #[test]
    fn parallel_port_without_printer_reports_busy_and_reads_back() {
        let mut m = card();
        m.write(0x10, 0x55);
        assert_eq!(m.read(0x10), 0x55);
        assert_eq!(m.read(0x11) & 0x80, 0x00, "busy: BIOS LPT_OUT times out cleanly");
        m.write(0x12, 0x2C);
        assert_eq!(m.read(0x12), 0x2C);
        assert_eq!(m.read(0x10), 0xFF, "outputs off: nothing drives the lines");
    }
}
