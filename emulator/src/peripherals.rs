use crate::multiio::MultiIo;
use std::fs::File;

/// Optional ISA peripherals: the Multi-I/O card (`crate::multiio`) plus
/// safe stubs for the absent CH375 USB host ($E260-$E261) and dual ESP
/// Wi-Fi ($E100-$E102) boards.
///
/// ESP reads return values tuned so the DOS/65 driver's bit-test polling loops
/// all exit immediately rather than running 65K-cycle timeouts:
///
/// $E102 (status): 0x09 satisfies all six AND/branch patterns in the driver:
///   AND #$02; BEQ — bit1=0 (not busy)
///   AND #$01; BNE — bit0=1 (data available)
///   AND #$10; BEQ — bit4=0
///   AND #$08; BNE — bit3=1
///
/// $E100/$E101 (data registers): 0x01.  Driver fn 10 ($C948) sends command $03
/// and waits for a non-zero, non-$FF byte from $E100; if the response is $00 it
/// maps to $FF and fn 11 ($C95C) loops forever on `CMP #$FF; BEQ`.  Returning
/// 0x01 lets fn 10 return success and fn 11 exit cleanly.
///
/// CH375 returns 0x00 (no device present).
pub struct Peripherals {
    pub multiio: MultiIo,
}

impl Peripherals {
    pub fn new(open_bus: u8) -> Self {
        Self::with_printer(open_bus, None)
    }

    /// `printer`: file that receives bytes strobed out of the Multi-I/O
    /// parallel port, or `None` for no printer attached.
    pub fn with_printer(open_bus: u8, printer: Option<File>) -> Self {
        Peripherals { multiio: MultiIo::new(open_bus, printer) }
    }

    // --- CH375 $E260–$E261 ---

    pub fn ch375_read(&self, _offset: u8) -> u8 {
        0x00
    }

    pub fn ch375_write(&mut self, _offset: u8, _val: u8) {}

    // --- Dual ESP $E100–$E102 ---

    pub fn esp_read(&self, offset: u8) -> u8 {
        if offset == 2 { 0x09 } else { 0x01 }
    }

    pub fn esp_write(&mut self, _offset: u8, _val: u8) {}

    // --- Multi-I/O $E3E0–$E3FF (offset from the card's base) ---

    pub fn multiio_read(&mut self, offset: u8) -> u8 {
        self.multiio.read(offset)
    }

    pub fn multiio_write(&mut self, offset: u8, val: u8) {
        self.multiio.write(offset, val)
    }

    /// A raw PS/2 set-2 byte from the host keyboard (browser session).
    pub fn push_scancode(&mut self, byte: u8) {
        self.multiio.kbc.key_from_host(byte);
    }

    /// Host mouse motion (screen sense, +dy down) and buttons.
    pub fn push_mouse(&mut self, dx: i32, dy: i32, buttons: u8) {
        self.multiio.kbc.mouse_from_host(dx, dy, buttons);
    }

    /// Any interrupt request from these cards.
    pub fn irq(&self) -> bool {
        self.multiio.irq()
    }
}
