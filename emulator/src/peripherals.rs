use std::collections::VecDeque;

/// Multi-I/O keyboard controller protocol state -- tracks which single-byte
/// argument (if any) the next `KBD_DAT` ($E3FE) write should be interpreted
/// as. Mirrors the real VT82C42/8042-plus-PS/2-keyboard command sequences
/// `bios_multi.asm` actually issues (`KBD_PROBE`:171-234, `KBD_RESET`:382-401,
/// `KBD_SETLEDS`:407-434, `KBD_SETRPT`:440-460) -- not a full generic 8042
/// command set, since nothing in this project's reviewed firmware ever
/// issues anything outside this subset (multio-card-investigation.md §7
/// item 6 explicitly scopes the rest out).
#[derive(Clone, Copy, PartialEq, Eq)]
enum KbdProtoState {
    Idle,
    /// `$60` written to `KBD_CMD`: the next `KBD_DAT` write is the
    /// controller command-byte argument, consumed silently -- real 8042
    /// controllers don't ACK this (`bios_multi.asm`:218-223).
    AwaitingControllerCommandByte,
    /// `$ED` (set LEDs) written to `KBD_DAT`: the next write is the
    /// LED-state data byte, ACKed like the command byte itself
    /// (`bios_multi.asm`:407-429).
    AwaitingLedByte,
    /// `$F3` (set typematic rate/delay) written to `KBD_DAT`: the next
    /// write is the rate/delay data byte, ACKed like the command byte
    /// itself (`bios_multi.asm`:440-457).
    AwaitingTypematicByte,
}

/// Safe no-op stubs for absent optional peripherals.
///
/// CH375 USB host at $E260–$E261
/// Dual ESP Wi-Fi at $E100–$E102
/// Multi-I/O keyboard at $E3FE–$E3FF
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
///
/// Multi-I/O keyboard ($E3FE=KBD_DAT, $E3FF=KBD_ST/KBD_CMD) models a real
/// VT82C42 controller plus PS/2 keyboard behind one output-buffer queue
/// (`kbd_output`): the self-test ($AA→$55), the LED/typematic-rate command
/// handshakes (each ACKed with $FA per `bios_multi.asm`), and real host
/// keystrokes injected via `push_scancode` (pe-ke69) all share this queue,
/// exactly as a real 8042's single output buffer would. $E3FF (KBD_ST)
/// bit0 (OBF) reflects whether the queue is non-empty; bit1 (IBF/busy) is
/// forced permanently clear since this model always processes writes
/// synchronously (mc-hpg); other bits mirror open_bus.
pub struct Peripherals {
    open_bus: u8,
    kbd_output: VecDeque<u8>,
    kbd_state: KbdProtoState,
}

impl Peripherals {
    pub fn new(open_bus: u8) -> Self {
        Peripherals { open_bus, kbd_output: VecDeque::new(), kbd_state: KbdProtoState::Idle }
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

    // --- Multi-I/O keyboard $E3FE–$E3FF ---

    pub fn multiio_read(&mut self, offset: u8) -> u8 {
        if offset == 0 {
            // KBD_DAT: pop the next queued output-buffer byte (self-test
            // response, command ACK, or a real host keystroke). Real
            // firmware only ever reads this after polling KBD_ST bit0, but
            // an unconditional/unpolled read (as some gate tests do) must
            // still behave sanely: open_bus when nothing is queued, same as
            // before this queue existed.
            return self.kbd_output.pop_front().unwrap_or(self.open_bus);
        }
        if offset == 1 {
            // KBD_ST: bit1 (IBF/"controller busy") is forced clear — this model
            // processes command/data writes synchronously, so the controller is
            // never busy. Bit0 (OBF/"output data pending") reflects whether the
            // output-buffer queue is non-empty. Firmware's KBD_PUTCMD/
            // KBD_PUTDATA (bios_multi.asm:269-323, AND #$02/BEQ on bit1) and
            // KBD_GETDATA (bios_multi.asm:326-363, AND #$01/BNE on bit0) poll
            // exactly these two bits with a finite timeout before giving up;
            // previously both bits floated on open_bus regardless of state, so
            // with the default open_bus ($EA, bit1=1) KBD_PUTCMD's busy-wait
            // always timed out before ever issuing the $AA write (mc-hpg).
            let obf = if self.kbd_output.is_empty() { 0x00 } else { 0x01 };
            return (self.open_bus & !0x03) | obf;
        }
        self.open_bus
    }

    pub fn multiio_write(&mut self, offset: u8, val: u8) {
        if offset == 1 {
            // KBD_CMD ($E3FF): controller-level command register. Real
            // firmware writes $AA here for the self-test (bios_multi.asm:
            // 173-174,292 KBD_PUTCMD's STA KBD_CMD) and $60 to set the
            // controller command byte (bios_multi.asm:218-220) before
            // sending its one-byte argument via KBD_DAT.
            match val {
                0xAA => {
                    // Controller self-test: real hardware resets the
                    // interface and the *controller itself* (not the PS/2
                    // device) responds $55. Deliberately queues only this
                    // one byte, not also a synthetic device power-on $AA --
                    // multiio_status_data_pending_tracks_selftest_state
                    // (m6_rtc_config_gate.rs) confirms real hardware timing
                    // here is unspecified/best-effort, and firmware's own
                    // "GOBBLE UP $AA FROM POWER UP, AS NEEDED" comment
                    // (bios_multi.asm:225) already treats it as optional --
                    // firmware bails out of the rest of KBD_PROBE (KBD_RESET/
                    // KBD_SETLEDS/KBD_SETRPT) via one bounded ~12.5K-iteration
                    // timeout if it's absent, printing nothing (KBD_ERROR has
                    // no message), so boot is unaffected either way (§ tested
                    // by m4_real_boot_far_call_and_sim_init).
                    self.kbd_output.clear();
                    self.kbd_output.push_back(0x55);
                    self.kbd_state = KbdProtoState::Idle;
                }
                0x60 => {
                    self.kbd_state = KbdProtoState::AwaitingControllerCommandByte;
                }
                _ => self.kbd_state = KbdProtoState::Idle,
            }
            return;
        }
        if offset == 0 {
            // KBD_DAT ($E3FE): passthrough to the PS/2 device once no
            // controller command byte is pending.
            match self.kbd_state {
                KbdProtoState::AwaitingControllerCommandByte => {
                    // Argument byte for $60 (e.g. $20, translate/mouse/IRQ
                    // disable) -- swallowed silently, no ACK, matching real
                    // 8042 behavior (bios_multi.asm:221-223 never checks
                    // for a response here).
                    self.kbd_state = KbdProtoState::Idle;
                }
                KbdProtoState::AwaitingLedByte | KbdProtoState::AwaitingTypematicByte => {
                    self.kbd_output.push_back(0xFA); // ACK the data byte
                    self.kbd_state = KbdProtoState::Idle;
                }
                KbdProtoState::Idle => match val {
                    0xFF => {
                        // KBD_RESET (bios_multi.asm:382-401): real keyboards
                        // ACK immediately, then report BAT-complete ($AA)
                        // after a self-test delay. Queuing both immediately
                        // is the closest deterministic analogue available --
                        // nothing else in this codebase's peripheral models
                        // (ESP/CH375 stubs included) models timed responses.
                        self.kbd_output.push_back(0xFA);
                        self.kbd_output.push_back(0xAA);
                    }
                    0xED => {
                        // KBD_SETLEDS (bios_multi.asm:407-429): ACK the
                        // command byte; the LED-state byte follows as a
                        // separate KBD_DAT write. Reached in real play
                        // whenever a toggle key (Caps/Num/Scroll Lock) is
                        // decoded (KBD_DEC8A calls this directly).
                        self.kbd_output.push_back(0xFA);
                        self.kbd_state = KbdProtoState::AwaitingLedByte;
                    }
                    0xF3 => {
                        // KBD_SETRPT (bios_multi.asm:440-457): same shape.
                        self.kbd_output.push_back(0xFA);
                        self.kbd_state = KbdProtoState::AwaitingTypematicByte;
                    }
                    _ => {} // no other device command is ever issued by this firmware
                },
            }
        }
    }

    /// Enqueue a raw PS/2 (Scan Code Set 2) scancode byte into the keyboard
    /// controller's output buffer, as if a real keyboard sent it unsolicited
    /// -- the delivery point for real host keystrokes relayed from the video
    /// server's WebSocket (pe-ke69). Shares `kbd_output` with self-test/ACK
    /// responses, exactly as a real 8042's single output buffer would.
    pub fn push_scancode(&mut self, byte: u8) {
        self.kbd_output.push_back(byte);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selftest_queues_exactly_one_byte() {
        let mut p = Peripherals::new(0xEA);
        p.multiio_write(1, 0xAA);
        assert_eq!(p.multiio_read(1) & 0x01, 0x01, "OBF set after $AA");
        assert_eq!(p.multiio_read(0), 0x55);
        assert_eq!(p.multiio_read(1) & 0x01, 0x00, "OBF clear after $55 consumed");
        assert_eq!(p.multiio_read(0), 0xEA, "open_bus once queue is empty");
    }

    #[test]
    fn set_command_byte_sequence_has_no_response() {
        let mut p = Peripherals::new(0xEA);
        p.multiio_write(1, 0x60); // KBD_CMD: set controller command byte
        p.multiio_write(0, 0x20); // KBD_DAT: xlat/mouse/IRQ-disable argument
        assert_eq!(p.multiio_read(1) & 0x01, 0x00, "no ACK for the command-byte argument");
    }

    #[test]
    fn reset_command_acks_then_reports_bat_pass() {
        let mut p = Peripherals::new(0xEA);
        p.multiio_write(0, 0xFF); // KBD_DAT: reset
        assert_eq!(p.multiio_read(0), 0xFA, "ack");
        assert_eq!(p.multiio_read(0), 0xAA, "BAT pass");
        assert_eq!(p.multiio_read(1) & 0x01, 0x00);
    }

    #[test]
    fn setleds_command_and_data_each_ack() {
        let mut p = Peripherals::new(0xEA);
        p.multiio_write(0, 0xED); // KBD_DAT: set LEDs
        assert_eq!(p.multiio_read(0), 0xFA, "ack for command byte");
        p.multiio_write(0, 0x07); // LED state byte
        assert_eq!(p.multiio_read(0), 0xFA, "ack for data byte");
        assert_eq!(p.multiio_read(1) & 0x01, 0x00);
    }

    #[test]
    fn setrpt_command_and_data_each_ack() {
        let mut p = Peripherals::new(0xEA);
        p.multiio_write(0, 0xF3); // KBD_DAT: set typematic rate/delay
        assert_eq!(p.multiio_read(0), 0xFA, "ack for command byte");
        p.multiio_write(0, 0x40); // rate/delay byte
        assert_eq!(p.multiio_read(0), 0xFA, "ack for data byte");
    }

    #[test]
    fn pushed_scancodes_are_fifo_and_visible_via_obf() {
        let mut p = Peripherals::new(0xEA);
        assert_eq!(p.multiio_read(1) & 0x01, 0x00, "no data pending initially");
        p.push_scancode(0x1D); // 'w' make
        p.push_scancode(0xF0); // break prefix
        p.push_scancode(0x1D); // 'w' break
        assert_eq!(p.multiio_read(1) & 0x01, 0x01);
        assert_eq!(p.multiio_read(0), 0x1D);
        assert_eq!(p.multiio_read(0), 0xF0);
        assert_eq!(p.multiio_read(0), 0x1D);
        assert_eq!(p.multiio_read(1) & 0x01, 0x00);
    }

    #[test]
    fn wrong_port_selftest_write_does_not_arm_response() {
        let mut p = Peripherals::new(0xEA);
        p.multiio_write(0, 0xAA); // KBD_DAT, not KBD_CMD -- must not self-test-arm
        assert_eq!(p.multiio_read(0), 0xEA, "no self-test response queued");
    }
}
