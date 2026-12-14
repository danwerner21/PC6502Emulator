//! ISA sound card (Sound_PROGRAMMERS_REFERENCE.md, board V0.96): an
//! AY-3-8910 PSG reached through an 8255 PPI, plus two joystick ports on
//! the PSG's I/O ports.
//!
//! The PSG runs from the same 2 MHz clock as the CPU, so the card is timed
//! in CPU cycles: `catch_up(now)` advances the PSG to CPU cycle `now` and
//! renders stereo samples at `SAMPLE_RATE`. Every register write first
//! catches up to the cycle it happens on, so the sound changes exactly
//! when the program changes it.
//!
//! Output: channel A right, channel C left, channel B both sides (no P2
//! jumpers fitted), interleaved `i16` left/right.

/// Rate of the rendered audio stream.
pub const SAMPLE_RATE: u32 = 22_050;

/// PSG ticks run at clock/8: tone counters step once per tick, noise and
/// envelope counters once every two ticks.
const CYCLES_PER_TICK: u64 = 8;

/// Most audio kept when nobody drains it (2 s, stereo).
const MAX_PENDING: usize = SAMPLE_RATE as usize * 2 * 2;

/// AY-3-8910 output level for amplitude 0-15 (about 3 dB a step), 1.0 = full.
const VOLUME: [f32; 16] = [
    0.0, 0.0137, 0.0205, 0.0291, 0.0423, 0.0618, 0.0847, 0.1369, 0.1691, 0.2647, 0.3527, 0.4499,
    0.5704, 0.6873, 0.8482, 1.0,
];

/// Bits each register keeps; unused bits read back as 0 on the AY-3-8910.
const REG_MASK: [u8; 16] = [
    0xFF, 0x0F, 0xFF, 0x0F, 0xFF, 0x0F, 0x1F, 0xFF, 0x1F, 0x1F, 0x1F, 0xFF, 0xFF, 0x0F, 0xFF, 0xFF,
];

/// The 8255 mode word after reset: every port an input.
const PPI_RESET_MODE: u8 = 0x9B;

/// The AY-3-8910 itself.
#[derive(Clone)]
pub struct Psg {
    regs: [u8; 16],
    tone_count: [u16; 3],
    tone_out: [bool; 3],
    /// Divides the tick rate by two for the noise and envelope counters.
    half: bool,
    noise_count: u8,
    rng: u32,
    env_count: u16,
    env_step: i8,
    env_attack: u8,
    env_hold: bool,
    env_alt: bool,
    env_holding: bool,
    /// Joystick buttons held, 1 = pressed: bit 0 up, 1 down, 2 left,
    /// 3 right, 4 fire A, 5 fire B. Index 0 = joystick 1 (register 14).
    pub joystick: [u8; 2],
}

impl Default for Psg {
    fn default() -> Self {
        Self::new()
    }
}

impl Psg {
    pub fn new() -> Self {
        let mut psg = Psg {
            regs: [0; 16],
            tone_count: [0; 3],
            tone_out: [false; 3],
            half: false,
            noise_count: 0,
            rng: 1,
            env_count: 0,
            env_step: 15,
            env_attack: 0,
            env_hold: false,
            env_alt: false,
            env_holding: false,
            joystick: [0; 2],
        };
        psg.env_restart();
        psg
    }

    /// Read register `reg` (0-15). Registers 14 and 15 return the joystick
    /// lines while their I/O port is an input (mixer bits 6/7 clear): a
    /// pressed switch reads 0, bits 6-7 are not connected and read 1.
    pub fn read(&self, reg: u8) -> u8 {
        let reg = (reg & 0x0F) as usize;
        if reg >= 14 {
            let port = reg - 14;
            if self.regs[7] & (0x40 << port) == 0 {
                return 0xC0 | (!self.joystick[port] & 0x3F);
            }
        }
        self.regs[reg]
    }

    /// Write register `reg` (0-15). Writing register 13 restarts the envelope.
    pub fn write(&mut self, reg: u8, val: u8) {
        let reg = (reg & 0x0F) as usize;
        self.regs[reg] = val & REG_MASK[reg];
        if reg == 13 {
            self.env_restart();
        }
    }

    fn env_restart(&mut self) {
        let shape = self.regs[13];
        self.env_attack = if shape & 0x04 != 0 { 0x0F } else { 0 };
        if shape & 0x08 == 0 {
            // One ramp, then silence.
            self.env_hold = true;
            self.env_alt = self.env_attack != 0;
        } else {
            self.env_hold = shape & 0x01 != 0;
            self.env_alt = shape & 0x02 != 0;
        }
        self.env_step = 15;
        self.env_count = 0;
        self.env_holding = false;
    }

    fn env_advance(&mut self) {
        if self.env_holding {
            return;
        }
        self.env_step -= 1;
        if self.env_step < 0 {
            if self.env_alt {
                self.env_attack ^= 0x0F;
            }
            if self.env_hold {
                self.env_holding = true;
                self.env_step = 0;
            } else {
                self.env_step = 15;
            }
        }
    }

    /// Current envelope level, 0-15.
    pub fn envelope_level(&self) -> u8 {
        (self.env_step as u8) ^ self.env_attack
    }

    /// Advance one tick (8 clocks) and return channel A, B, C levels.
    fn tick(&mut self) -> [f32; 3] {
        for ch in 0..3 {
            let period = (self.regs[ch * 2] as u16 | (self.regs[ch * 2 + 1] as u16) << 8).max(1);
            self.tone_count[ch] += 1;
            if self.tone_count[ch] >= period {
                self.tone_count[ch] = 0;
                self.tone_out[ch] = !self.tone_out[ch];
            }
        }
        self.half = !self.half;
        if self.half {
            self.noise_count += 1;
            if self.noise_count >= self.regs[6].max(1) {
                self.noise_count = 0;
                self.rng = (self.rng >> 1) | (((self.rng ^ (self.rng >> 3)) & 1) << 16);
            }
            let env_period = (self.regs[11] as u16 | (self.regs[12] as u16) << 8).max(1);
            self.env_count += 1;
            if self.env_count >= env_period {
                self.env_count = 0;
                self.env_advance();
            }
        }

        let mixer = self.regs[7];
        let noise = self.rng & 1 != 0;
        let env = self.envelope_level();
        let mut out = [0.0f32; 3];
        for (ch, level) in out.iter_mut().enumerate() {
            let tone_ok = self.tone_out[ch] || mixer & (0x01 << ch) != 0;
            let noise_ok = noise || mixer & (0x08 << ch) != 0;
            if tone_ok && noise_ok {
                let amp = self.regs[8 + ch];
                let step = if amp & 0x10 != 0 { env } else { amp & 0x0F };
                *level = VOLUME[step as usize];
            }
        }
        out
    }
}

/// The whole card: 8255 + PSG + audio rendering.
#[derive(Clone)]
pub struct SoundCard {
    mode: u8,
    port_a: u8,
    port_b: u8,
    port_c: u8,
    /// PSG register latched by the last "latch address"; None when the
    /// number had any of bits 4-7 set, which deselects the PSG.
    addr: Option<u8>,
    pub psg: Psg,
    /// CPU (= PSG) clock / 8.
    tick_rate: u32,
    cycle_pos: u64,
    sample_acc: u32,
    sum: [f32; 3],
    sum_n: u32,
    /// DC blocker state: last input and output, left and right.
    dc_in: [f32; 2],
    dc_out: [f32; 2],
    pending: Vec<i16>,
}

impl SoundCard {
    /// `clock_hz`: the CPU/PSG clock (0 = take the real board's 2 MHz).
    pub fn new(clock_hz: u64) -> Self {
        let clock = if clock_hz == 0 { 2_000_000 } else { clock_hz };
        SoundCard {
            mode: PPI_RESET_MODE,
            port_a: 0,
            port_b: 0,
            port_c: 0,
            addr: None,
            psg: Psg::new(),
            tick_rate: ((clock / CYCLES_PER_TICK) as u32).max(SAMPLE_RATE),
            cycle_pos: 0,
            sample_acc: 0,
            sum: [0.0; 3],
            sum_n: 0,
            dc_in: [0.0; 2],
            dc_out: [0.0; 2],
            pending: Vec::new(),
        }
    }

    fn port_a_input(&self) -> bool {
        self.mode & 0x10 != 0
    }
    fn port_b_input(&self) -> bool {
        self.mode & 0x02 != 0
    }
    fn port_c_lo_input(&self) -> bool {
        self.mode & 0x01 != 0
    }
    fn port_c_hi_input(&self) -> bool {
        self.mode & 0x08 != 0
    }

    /// PSG bus control lines (BDIR, BC2, BC1) as port C drives them. Lines
    /// on a port C half that is an input float; they count as low.
    fn bus_control(&self) -> (bool, bool, bool) {
        let lo = if self.port_c_lo_input() { 0 } else { self.port_c };
        let hi = if self.port_c_hi_input() { 0 } else { self.port_c };
        (lo & 0x04 != 0, hi & 0x10 != 0, lo & 0x08 != 0)
    }

    /// True while the PSG drives its data bus (read command).
    fn psg_reading(&self) -> bool {
        self.bus_control() == (false, true, true)
    }

    /// Value on the PSG data bus from the 8255 side.
    fn bus_data(&self) -> u8 {
        if self.port_b_input() {
            0xFF
        } else {
            self.port_b
        }
    }

    /// Act on the current control lines (AY-3-8910 bus truth table).
    fn psg_bus_cycle(&mut self) {
        match self.bus_control() {
            // Latch address: BDIR/BC2/BC1 = 001, 100 or 111.
            (false, false, true) | (true, false, false) | (true, true, true) => {
                let d = self.bus_data();
                self.addr = if d & 0xF0 == 0 { Some(d) } else { None };
            }
            // Write register: 110.
            (true, true, false) => {
                if let Some(reg) = self.addr {
                    let d = self.bus_data();
                    self.psg.write(reg, d);
                }
            }
            _ => {}
        }
    }

    /// CPU read of 8255 register `offset` (0-3; the block mirrors every 4).
    pub fn read(&mut self, offset: u8) -> u8 {
        match offset & 3 {
            0 => {
                if self.port_a_input() {
                    0xFF
                } else {
                    self.port_a
                }
            }
            1 => {
                if !self.port_b_input() {
                    self.port_b
                } else if self.psg_reading() {
                    match self.addr {
                        Some(reg) => self.psg.read(reg),
                        None => 0xFF,
                    }
                } else {
                    0xFF
                }
            }
            2 => {
                let lo = if self.port_c_lo_input() { 0x0F } else { self.port_c & 0x0F };
                let hi = if self.port_c_hi_input() { 0xF0 } else { self.port_c & 0xF0 };
                lo | hi
            }
            // The 8255 control register cannot be read back.
            _ => 0xFF,
        }
    }

    /// CPU write of 8255 register `offset` at CPU cycle `now`.
    pub fn write(&mut self, offset: u8, val: u8, now: u64) {
        self.catch_up(now);
        match offset & 3 {
            0 => self.port_a = val,
            1 => self.port_b = val,
            2 => self.port_c = val,
            _ => {
                if val & 0x80 != 0 {
                    // Mode word: clears every output latch.
                    self.mode = val;
                    self.port_a = 0;
                    self.port_b = 0;
                    self.port_c = 0;
                } else {
                    // Port C bit set/reset.
                    let bit = 1u8 << ((val >> 1) & 7);
                    if val & 1 != 0 {
                        self.port_c |= bit;
                    } else {
                        self.port_c &= !bit;
                    }
                }
            }
        }
        self.psg_bus_cycle();
    }

    /// Advance the PSG to CPU cycle `now`, rendering audio as it goes.
    pub fn catch_up(&mut self, now: u64) {
        if now <= self.cycle_pos {
            return;
        }
        let ticks = (now - self.cycle_pos) / CYCLES_PER_TICK;
        self.cycle_pos += ticks * CYCLES_PER_TICK;
        for _ in 0..ticks {
            let lv = self.psg.tick();
            self.sum[0] += lv[0];
            self.sum[1] += lv[1];
            self.sum[2] += lv[2];
            self.sum_n += 1;
            self.sample_acc += SAMPLE_RATE;
            if self.sample_acc >= self.tick_rate {
                self.sample_acc -= self.tick_rate;
                self.emit_sample();
            }
        }
    }

    fn emit_sample(&mut self) {
        let n = self.sum_n.max(1) as f32;
        let (a, b, c) = (self.sum[0] / n, self.sum[1] / n, self.sum[2] / n);
        self.sum = [0.0; 3];
        self.sum_n = 0;
        let mix = [(c + b) * 0.5, (a + b) * 0.5];
        if self.pending.len() >= MAX_PENDING {
            self.pending.drain(..MAX_PENDING / 2);
        }
        for side in 0..2 {
            // The PSG's output never goes negative; remove the DC so
            // silence sits at 0 whatever the fixed levels are.
            let y = mix[side] - self.dc_in[side] + 0.995 * self.dc_out[side];
            self.dc_in[side] = mix[side];
            self.dc_out[side] = y;
            self.pending.push((y.clamp(-1.0, 1.0) * 30_000.0) as i16);
        }
    }

    /// Take the audio rendered so far: interleaved left/right `i16` at
    /// `SAMPLE_RATE`.
    pub fn take_samples(&mut self) -> Vec<i16> {
        std::mem::take(&mut self.pending)
    }

    /// Set the buttons held on joystick `port` (0 or 1), 1 = pressed.
    pub fn set_joystick(&mut self, port: u8, pressed: u8) {
        self.psg.joystick[(port & 1) as usize] = pressed & 0x3F;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLOCK: u64 = 2_000_000;

    /// Wyrmhold's psgwr / the reference's psg_write sequence.
    fn psg_write(card: &mut SoundCard, now: u64, reg: u8, val: u8) {
        card.write(1, reg, now);
        card.write(2, 0x1C, now);
        card.write(2, 0x10, now);
        card.write(1, val, now);
        card.write(2, 0x14, now);
        card.write(2, 0x10, now);
    }

    fn psg_read(card: &mut SoundCard, now: u64, reg: u8) -> u8 {
        card.write(1, reg, now);
        card.write(2, 0x1C, now);
        card.write(2, 0x10, now);
        card.write(3, 0x82, now);
        card.write(2, 0x18, now);
        let v = card.read(1);
        card.write(2, 0x10, now);
        card.write(3, 0x80, now);
        card.write(2, 0x10, now);
        v
    }

    fn init(card: &mut SoundCard) {
        card.write(3, 0x80, 0);
        card.write(2, 0x10, 0);
    }

    #[test]
    fn registers_write_and_read_back_with_unused_bits_zero() {
        let mut card = SoundCard::new(CLOCK);
        init(&mut card);
        psg_write(&mut card, 0, 0, 0xAB);
        psg_write(&mut card, 0, 1, 0xFF);
        psg_write(&mut card, 0, 8, 0xFF);
        assert_eq!(psg_read(&mut card, 0, 0), 0xAB);
        assert_eq!(psg_read(&mut card, 0, 1), 0x0F);
        assert_eq!(psg_read(&mut card, 0, 8), 0x1F);
    }

    #[test]
    fn mode_word_clears_port_latches_and_reset_ports_are_inputs() {
        let mut card = SoundCard::new(CLOCK);
        assert_eq!(card.read(1), 0xFF, "after reset port B is an input");
        init(&mut card);
        card.write(1, 0x55, 0);
        assert_eq!(card.read(1), 0x55, "output port reads its latch");
        card.write(3, 0x80, 0);
        assert_eq!(card.read(1), 0x00);
        assert_eq!(card.read(2), 0x00);
        // Port C bit set/reset.
        card.write(3, 0x05, 0);
        assert_eq!(card.read(2), 0x04);
        card.write(3, 0x04, 0);
        assert_eq!(card.read(2), 0x00);
    }

    #[test]
    fn register_numbers_above_15_deselect_the_psg() {
        let mut card = SoundCard::new(CLOCK);
        init(&mut card);
        psg_write(&mut card, 0, 0, 0x12);
        psg_write(&mut card, 0, 0x10, 0x34); // deselects; data ignored
        psg_write(&mut card, 0, 0, 0x12);
        assert_eq!(psg_read(&mut card, 0, 0), 0x12);
        assert_eq!(psg_read(&mut card, 0, 0x20), 0xFF, "deselected PSG leaves the bus floating");
    }

    #[test]
    fn port_c_08_also_latches_an_address() {
        let mut card = SoundCard::new(CLOCK);
        init(&mut card);
        card.write(1, 3, 0);
        card.write(2, 0x08, 0); // BC1 with BC2 low: latch address
        card.write(2, 0x10, 0);
        card.write(1, 0x07, 0);
        card.write(2, 0x14, 0);
        card.write(2, 0x10, 0);
        assert_eq!(psg_read(&mut card, 0, 3), 0x07);
    }

    #[test]
    fn joysticks_read_through_registers_14_and_15() {
        let mut card = SoundCard::new(CLOCK);
        init(&mut card);
        psg_write(&mut card, 0, 7, 0x3F); // ports are inputs
        assert_eq!(psg_read(&mut card, 0, 14), 0xFF, "nothing pressed");
        card.set_joystick(0, 0x01 | 0x10); // up + fire A
        card.set_joystick(1, 0x08); // right
        assert_eq!(psg_read(&mut card, 0, 14), 0xEE);
        assert_eq!(psg_read(&mut card, 0, 15), 0xF7);
    }

    /// Count rising edges of the left channel over `cycles`.
    fn rising_edges(card: &mut SoundCard, from: u64, cycles: u64) -> usize {
        card.take_samples();
        card.catch_up(from + cycles);
        let s = card.take_samples();
        let left: Vec<i16> = s.iter().step_by(2).copied().collect();
        left.windows(2).filter(|w| w[0] <= 0 && w[1] > 0).count()
    }

    #[test]
    fn tone_pitch_follows_clock_over_16_times_period() {
        let mut card = SoundCard::new(CLOCK);
        init(&mut card);
        // Wyrmhold's A4: period 300 -> 2 MHz / (16 * 300) = 416.7 Hz.
        psg_write(&mut card, 0, 4, (300u16 & 0xFF) as u8); // channel C (left)
        psg_write(&mut card, 0, 5, (300 >> 8) as u8);
        psg_write(&mut card, 0, 10, 15);
        psg_write(&mut card, 0, 7, 0x3B); // tone C only
        let edges = rising_edges(&mut card, 0, CLOCK); // one second
        assert!((410..=423).contains(&edges), "expected ~417 Hz, got {edges}");
    }

    #[test]
    fn stereo_placement_a_right_c_left_b_both() {
        let loud = |card: &mut SoundCard, side: usize| -> bool {
            card.take_samples();
            card.catch_up(card.cycle_pos + CLOCK / 10);
            card.take_samples().iter().skip(side).step_by(2).any(|&v| v.abs() > 3000)
        };
        let mut card = SoundCard::new(CLOCK);
        init(&mut card);
        for r in [0u8, 2, 4] {
            psg_write(&mut card, 0, r, 100);
        }
        psg_write(&mut card, 0, 7, 0x38);
        psg_write(&mut card, 0, 8, 15); // A only
        assert!(!loud(&mut card, 0) && loud(&mut card, 1), "A is right only");
        let now = card.cycle_pos;
        psg_write(&mut card, now, 8, 0);
        psg_write(&mut card, now, 9, 15); // B only
        assert!(loud(&mut card, 0) && loud(&mut card, 1), "B is both sides");
    }

    #[test]
    fn silent_after_reset_and_sample_rate_is_right() {
        let mut card = SoundCard::new(CLOCK);
        card.catch_up(CLOCK / 2);
        let s = card.take_samples();
        assert_eq!(s.len() as u32, SAMPLE_RATE, "half a second of stereo samples");
        assert!(s.iter().all(|&v| v == 0), "all amplitudes 0 after reset");
    }

    #[test]
    fn envelope_shapes() {
        let run = |shape: u8, steps: usize| -> Vec<u8> {
            let mut psg = Psg::new();
            psg.write(13, shape);
            let mut out = vec![psg.envelope_level()];
            for _ in 0..steps {
                psg.env_advance();
                out.push(psg.envelope_level());
            }
            out
        };
        // $00: decay then silent.
        let v = run(0x00, 20);
        assert_eq!(&v[..16], &(0..16).rev().collect::<Vec<u8>>()[..]);
        assert!(v[16..].iter().all(|&x| x == 0));
        // $0D: attack then hold at full.
        let v = run(0x0D, 20);
        assert_eq!(&v[..16], &(0..16).collect::<Vec<u8>>()[..]);
        assert!(v[16..].iter().all(|&x| x == 15));
        // $0B: decay then hold at full.
        let v = run(0x0B, 20);
        assert_eq!(v[15], 0);
        assert!(v[16..].iter().all(|&x| x == 15));
        // $0E: triangle, attack first.
        let v = run(0x0E, 32);
        assert_eq!((v[0], v[15], v[16], v[31]), (0, 15, 15, 0));
        // $08: repeating decay.
        let v = run(0x08, 32);
        assert_eq!((v[0], v[15], v[16], v[31]), (15, 0, 15, 0));
        // $04: attack then silent.
        let v = run(0x04, 20);
        assert_eq!(v[15], 15);
        assert!(v[16..].iter().all(|&x| x == 0));
    }

    #[test]
    fn writes_take_effect_at_their_cycle() {
        let mut card = SoundCard::new(CLOCK);
        init(&mut card);
        psg_write(&mut card, 0, 2, 100);
        psg_write(&mut card, 0, 7, 0x38);
        // Turn channel B on half a second in: the first half must be silent.
        psg_write(&mut card, CLOCK / 2, 9, 15);
        card.catch_up(CLOCK);
        let s = card.take_samples();
        let half = s.len() / 2;
        assert!(s[..half - 4].iter().all(|&v| v == 0));
        assert!(s[half..].iter().any(|&v| v.abs() > 3000));
    }
}
