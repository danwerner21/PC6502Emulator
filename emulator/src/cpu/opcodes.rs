use super::flags;
use super::Cpu;

// ── Fetch helpers ──────────────────────────────────────────────────────────────

#[inline]
fn fetch<R: FnMut(u16) -> u8>(cpu: &mut Cpu, read: &mut R) -> u8 {
    let b = read(cpu.pc);
    cpu.pc = cpu.pc.wrapping_add(1);
    b
}

#[inline]
fn fetch_word<R: FnMut(u16) -> u8>(cpu: &mut Cpu, read: &mut R) -> u16 {
    let lo = fetch(cpu, read) as u16;
    let hi = fetch(cpu, read) as u16;
    (hi << 8) | lo
}

// ── Addressing modes → (effective_address, page_cross_penalty) ────────────────

#[inline]
fn mode_zp<R: FnMut(u16) -> u8>(cpu: &mut Cpu, read: &mut R) -> (u16, u32) {
    (fetch(cpu, read) as u16, 0)
}

#[inline]
fn mode_zpx<R: FnMut(u16) -> u8>(cpu: &mut Cpu, read: &mut R) -> (u16, u32) {
    let b = fetch(cpu, read);
    (b.wrapping_add(cpu.x) as u16, 0)
}

#[inline]
fn mode_zpy<R: FnMut(u16) -> u8>(cpu: &mut Cpu, read: &mut R) -> (u16, u32) {
    let b = fetch(cpu, read);
    (b.wrapping_add(cpu.y) as u16, 0)
}

#[inline]
fn mode_abs<R: FnMut(u16) -> u8>(cpu: &mut Cpu, read: &mut R) -> (u16, u32) {
    (fetch_word(cpu, read), 0)
}

#[inline]
fn mode_absx<R: FnMut(u16) -> u8>(cpu: &mut Cpu, read: &mut R) -> (u16, u32) {
    let base = fetch_word(cpu, read);
    let addr = base.wrapping_add(cpu.x as u16);
    let p = if (base & 0xFF00) != (addr & 0xFF00) { 1 } else { 0 };
    (addr, p)
}

#[inline]
fn mode_absy<R: FnMut(u16) -> u8>(cpu: &mut Cpu, read: &mut R) -> (u16, u32) {
    let base = fetch_word(cpu, read);
    let addr = base.wrapping_add(cpu.y as u16);
    let p = if (base & 0xFF00) != (addr & 0xFF00) { 1 } else { 0 };
    (addr, p)
}

#[inline]
fn mode_indx<R: FnMut(u16) -> u8>(cpu: &mut Cpu, read: &mut R) -> (u16, u32) {
    let zp = fetch(cpu, read).wrapping_add(cpu.x);
    let lo = read(zp as u16) as u16;
    let hi = read(zp.wrapping_add(1) as u16) as u16;
    ((hi << 8) | lo, 0)
}

#[inline]
fn mode_indy<R: FnMut(u16) -> u8>(cpu: &mut Cpu, read: &mut R) -> (u16, u32) {
    let zp = fetch(cpu, read);
    let lo = read(zp as u16) as u16;
    let hi = read(zp.wrapping_add(1) as u16) as u16;
    let base = (hi << 8) | lo;
    let addr = base.wrapping_add(cpu.y as u16);
    let p = if (base & 0xFF00) != (addr & 0xFF00) { 1 } else { 0 };
    (addr, p)
}

// 65C02: zero-page indirect, no index -- "(zp)".
#[inline]
fn mode_zpind<R: FnMut(u16) -> u8>(cpu: &mut Cpu, read: &mut R) -> (u16, u32) {
    let zp = fetch(cpu, read);
    let lo = read(zp as u16) as u16;
    let hi = read(zp.wrapping_add(1) as u16) as u16;
    ((hi << 8) | lo, 0)
}

// ── Stack helpers ──────────────────────────────────────────────────────────────

#[inline]
fn push<W: FnMut(u16, u8)>(cpu: &mut Cpu, write: &mut W, val: u8) {
    write(0x0100 | cpu.sp as u16, val);
    cpu.sp = cpu.sp.wrapping_sub(1);
}

#[inline]
fn pull<R: FnMut(u16) -> u8>(cpu: &mut Cpu, read: &mut R) -> u8 {
    cpu.sp = cpu.sp.wrapping_add(1);
    read(0x0100 | cpu.sp as u16)
}

// ── ALU helpers ────────────────────────────────────────────────────────────────

#[inline]
fn op_lda(cpu: &mut Cpu, val: u8) {
    cpu.a = val;
    cpu.p.set_nz(val);
}
#[inline]
fn op_ldx(cpu: &mut Cpu, val: u8) {
    cpu.x = val;
    cpu.p.set_nz(val);
}
#[inline]
fn op_ldy(cpu: &mut Cpu, val: u8) {
    cpu.y = val;
    cpu.p.set_nz(val);
}

#[inline]
fn adc_binary(cpu: &mut Cpu, val: u8) {
    let carry = cpu.p.get(flags::C) as u16;
    let a = cpu.a as u16;
    let v = val as u16;
    let result = a + v + carry;
    cpu.p.set(flags::C, result > 0xFF);
    cpu.p.set(flags::V, (!(a ^ v) & (a ^ result) & 0x80) != 0);
    let r = result as u8;
    cpu.p.set_nz(r);
    cpu.a = r;
}

/// 65C02 decimal-mode ADC (6502.org "Decimal Mode" tutorial, sequences 1
/// and 2): C is the decimal carry; N and Z reflect the BCD result (valid
/// on the CMOS part); V follows the same intermediate value the chip uses.
fn adc_decimal(cpu: &mut Cpu, val: u8) {
    let a = cpu.a as u16;
    let b = val as u16;
    let c = cpu.p.get(flags::C) as u16;
    let mut lo = (a & 0x0F) + (b & 0x0F) + c;
    if lo >= 0x0A {
        lo = ((lo + 0x06) & 0x0F) + 0x10;
    }
    let mut sum = (a & 0xF0) + (b & 0xF0) + lo;
    let signed = ((a & 0xF0) as u8 as i8 as i16) + ((b & 0xF0) as u8 as i8 as i16) + lo as i16;
    cpu.p.set(flags::V, !(-128..=127).contains(&signed));
    if sum >= 0xA0 {
        sum += 0x60;
    }
    cpu.p.set(flags::C, sum >= 0x100);
    let r = sum as u8;
    cpu.p.set_nz(r);
    cpu.a = r;
}

/// 65C02 decimal-mode SBC (6502.org tutorial, sequence 4). C and V are
/// the same as for the binary subtraction; N and Z reflect the BCD result.
fn sbc_decimal(cpu: &mut Cpu, val: u8) {
    let c = cpu.p.get(flags::C) as i16;
    let ar = cpu.a as u16;
    let nv = (!val) as u16;
    let bin = ar + nv + c as u16;
    cpu.p.set(flags::C, bin > 0xFF);
    cpu.p.set(flags::V, (!(ar ^ nv) & (ar ^ bin) & 0x80) != 0);

    let a = cpu.a as i16;
    let b = val as i16;
    let lo = (a & 0x0F) - (b & 0x0F) + c - 1;
    let mut r = a - b + c - 1;
    if r < 0 {
        r -= 0x60;
    }
    if lo < 0 {
        r -= 0x06;
    }
    let r = (r & 0xFF) as u8;
    cpu.p.set_nz(r);
    cpu.a = r;
}

/// ADC; returns the extra cycle the 65C02 spends in decimal mode.
#[inline]
fn op_adc(cpu: &mut Cpu, val: u8) -> u32 {
    if cpu.p.get(flags::D) {
        adc_decimal(cpu, val);
        1
    } else {
        adc_binary(cpu, val);
        0
    }
}

/// SBC; returns the extra cycle the 65C02 spends in decimal mode.
#[inline]
fn op_sbc(cpu: &mut Cpu, val: u8) -> u32 {
    if cpu.p.get(flags::D) {
        sbc_decimal(cpu, val);
        1
    } else {
        adc_binary(cpu, !val);
        0
    }
}

/// Push PC and P (B clear) and vector through `vector`: the IRQ/NMI entry
/// sequence. Like BRK on the 65C02, it also clears D.
pub(crate) fn interrupt<R, W>(cpu: &mut Cpu, read: &mut R, write: &mut W, vector: u16)
where
    R: FnMut(u16) -> u8,
    W: FnMut(u16, u8),
{
    let pc = cpu.pc;
    push(cpu, write, (pc >> 8) as u8);
    push(cpu, write, (pc & 0xFF) as u8);
    let p = (cpu.p.0 | flags::U) & !flags::B;
    push(cpu, write, p);
    cpu.p.set(flags::I, true);
    cpu.p.set(flags::D, false);
    let lo = read(vector) as u16;
    let hi = read(vector.wrapping_add(1)) as u16;
    cpu.pc = (hi << 8) | lo;
}

#[inline]
fn op_and(cpu: &mut Cpu, val: u8) {
    cpu.a &= val;
    let a = cpu.a;
    cpu.p.set_nz(a);
}
#[inline]
fn op_ora(cpu: &mut Cpu, val: u8) {
    cpu.a |= val;
    let a = cpu.a;
    cpu.p.set_nz(a);
}
#[inline]
fn op_eor(cpu: &mut Cpu, val: u8) {
    cpu.a ^= val;
    let a = cpu.a;
    cpu.p.set_nz(a);
}

#[inline]
fn op_bit(cpu: &mut Cpu, val: u8) {
    cpu.p.set(flags::N, val & 0x80 != 0);
    cpu.p.set(flags::V, val & 0x40 != 0);
    cpu.p.set(flags::Z, cpu.a & val == 0);
}

#[inline]
fn op_cmp(cpu: &mut Cpu, reg: u8, val: u8) {
    let r = reg.wrapping_sub(val);
    cpu.p.set(flags::C, reg >= val);
    cpu.p.set_nz(r);
}

#[inline]
fn op_asl(cpu: &mut Cpu, val: u8) -> u8 {
    cpu.p.set(flags::C, val & 0x80 != 0);
    let r = val << 1;
    cpu.p.set_nz(r);
    r
}
#[inline]
fn op_lsr(cpu: &mut Cpu, val: u8) -> u8 {
    cpu.p.set(flags::C, val & 0x01 != 0);
    let r = val >> 1;
    cpu.p.set_nz(r);
    r
}
#[inline]
fn op_rol(cpu: &mut Cpu, val: u8) -> u8 {
    let c = cpu.p.get(flags::C) as u8;
    cpu.p.set(flags::C, val & 0x80 != 0);
    let r = (val << 1) | c;
    cpu.p.set_nz(r);
    r
}
#[inline]
fn op_ror(cpu: &mut Cpu, val: u8) -> u8 {
    let c = cpu.p.get(flags::C) as u8;
    cpu.p.set(flags::C, val & 0x01 != 0);
    let r = (val >> 1) | (c << 7);
    cpu.p.set_nz(r);
    r
}

#[inline]
fn branch<R: FnMut(u16) -> u8>(cpu: &mut Cpu, read: &mut R, cond: bool) -> u32 {
    let offset = fetch(cpu, read) as i8 as i16;
    if cond {
        let old = cpu.pc;
        cpu.pc = ((cpu.pc as i16).wrapping_add(offset)) as u16;
        if (old & 0xFF00) != (cpu.pc & 0xFF00) { 2 } else { 1 }
    } else {
        0
    }
}

// ── Main dispatch ──────────────────────────────────────────────────────────────

/// Execute one instruction.  Returns cycles consumed.
pub fn execute<R, W>(cpu: &mut Cpu, read: &mut R, write: &mut W) -> u32
where
    R: FnMut(u16) -> u8,
    W: FnMut(u16, u8),
{
    let opc = fetch(cpu, read);
    match opc {
        // ── LDA ──
        0xA9 => { let v = fetch(cpu, read);                  op_lda(cpu, v); 2 }
        0xA5 => { let (a,_) = mode_zp(cpu, read);  let v = read(a); op_lda(cpu, v); 3 }
        0xB5 => { let (a,_) = mode_zpx(cpu, read); let v = read(a); op_lda(cpu, v); 4 }
        0xAD => { let (a,_) = mode_abs(cpu, read); let v = read(a); op_lda(cpu, v); 4 }
        0xBD => { let (a,p) = mode_absx(cpu, read);let v = read(a); op_lda(cpu, v); 4+p }
        0xB9 => { let (a,p) = mode_absy(cpu, read);let v = read(a); op_lda(cpu, v); 4+p }
        0xA1 => { let (a,_) = mode_indx(cpu, read);let v = read(a); op_lda(cpu, v); 6 }
        0xB1 => { let (a,p) = mode_indy(cpu, read);let v = read(a); op_lda(cpu, v); 5+p }
        0xB2 => { let (a,_) = mode_zpind(cpu, read);let v = read(a); op_lda(cpu, v); 5 } // 65C02 LDA (zp)
        // ── LDX ──
        0xA2 => { let v = fetch(cpu, read);                  op_ldx(cpu, v); 2 }
        0xA6 => { let (a,_) = mode_zp(cpu, read);  let v = read(a); op_ldx(cpu, v); 3 }
        0xB6 => { let (a,_) = mode_zpy(cpu, read); let v = read(a); op_ldx(cpu, v); 4 }
        0xAE => { let (a,_) = mode_abs(cpu, read); let v = read(a); op_ldx(cpu, v); 4 }
        0xBE => { let (a,p) = mode_absy(cpu, read);let v = read(a); op_ldx(cpu, v); 4+p }
        // ── LDY ──
        0xA0 => { let v = fetch(cpu, read);                  op_ldy(cpu, v); 2 }
        0xA4 => { let (a,_) = mode_zp(cpu, read);  let v = read(a); op_ldy(cpu, v); 3 }
        0xB4 => { let (a,_) = mode_zpx(cpu, read); let v = read(a); op_ldy(cpu, v); 4 }
        0xAC => { let (a,_) = mode_abs(cpu, read); let v = read(a); op_ldy(cpu, v); 4 }
        0xBC => { let (a,p) = mode_absx(cpu, read);let v = read(a); op_ldy(cpu, v); 4+p }
        // ── STA ──
        0x85 => { let (a,_) = mode_zp(cpu, read);  write(a, cpu.a); 3 }
        0x95 => { let (a,_) = mode_zpx(cpu, read); write(a, cpu.a); 4 }
        0x8D => { let (a,_) = mode_abs(cpu, read); write(a, cpu.a); 4 }
        0x9D => { let (a,_) = mode_absx(cpu, read);write(a, cpu.a); 5 }  // no page penalty on write
        0x99 => { let (a,_) = mode_absy(cpu, read);write(a, cpu.a); 5 }
        0x81 => { let (a,_) = mode_indx(cpu, read);write(a, cpu.a); 6 }
        0x91 => { let (a,_) = mode_indy(cpu, read);write(a, cpu.a); 6 }
        0x92 => { let (a,_) = mode_zpind(cpu, read);write(a, cpu.a); 5 } // 65C02 STA (zp)
        // ── STX ──
        0x86 => { let (a,_) = mode_zp(cpu, read);  write(a, cpu.x); 3 }
        0x96 => { let (a,_) = mode_zpy(cpu, read); write(a, cpu.x); 4 }
        0x8E => { let (a,_) = mode_abs(cpu, read); write(a, cpu.x); 4 }
        // ── STY ──
        0x84 => { let (a,_) = mode_zp(cpu, read);  write(a, cpu.y); 3 }
        0x94 => { let (a,_) = mode_zpx(cpu, read); write(a, cpu.y); 4 }
        0x8C => { let (a,_) = mode_abs(cpu, read); write(a, cpu.y); 4 }
        // ── ADC ──
        0x69 => { let v = fetch(cpu, read);                  2 + op_adc(cpu, v) }
        0x65 => { let (a,_) = mode_zp(cpu, read);  let v = read(a); 3 + op_adc(cpu, v) }
        0x75 => { let (a,_) = mode_zpx(cpu, read); let v = read(a); 4 + op_adc(cpu, v) }
        0x6D => { let (a,_) = mode_abs(cpu, read); let v = read(a); 4 + op_adc(cpu, v) }
        0x7D => { let (a,p) = mode_absx(cpu, read);let v = read(a); 4+p + op_adc(cpu, v) }
        0x79 => { let (a,p) = mode_absy(cpu, read);let v = read(a); 4+p + op_adc(cpu, v) }
        0x61 => { let (a,_) = mode_indx(cpu, read);let v = read(a); 6 + op_adc(cpu, v) }
        0x71 => { let (a,p) = mode_indy(cpu, read);let v = read(a); 5+p + op_adc(cpu, v) }
        0x72 => { let (a,_) = mode_zpind(cpu, read);let v = read(a); 5 + op_adc(cpu, v) } // 65C02 ADC (zp)
        // ── SBC ──
        0xE9 => { let v = fetch(cpu, read);                  2 + op_sbc(cpu, v) }
        0xE5 => { let (a,_) = mode_zp(cpu, read);  let v = read(a); 3 + op_sbc(cpu, v) }
        0xF5 => { let (a,_) = mode_zpx(cpu, read); let v = read(a); 4 + op_sbc(cpu, v) }
        0xED => { let (a,_) = mode_abs(cpu, read); let v = read(a); 4 + op_sbc(cpu, v) }
        0xFD => { let (a,p) = mode_absx(cpu, read);let v = read(a); 4+p + op_sbc(cpu, v) }
        0xF9 => { let (a,p) = mode_absy(cpu, read);let v = read(a); 4+p + op_sbc(cpu, v) }
        0xE1 => { let (a,_) = mode_indx(cpu, read);let v = read(a); 6 + op_sbc(cpu, v) }
        0xF1 => { let (a,p) = mode_indy(cpu, read);let v = read(a); 5+p + op_sbc(cpu, v) }
        0xF2 => { let (a,_) = mode_zpind(cpu, read);let v = read(a); 5 + op_sbc(cpu, v) } // 65C02 SBC (zp)
        // ── AND ──
        0x29 => { let v = fetch(cpu, read);                  op_and(cpu, v); 2 }
        0x25 => { let (a,_) = mode_zp(cpu, read);  let v = read(a); op_and(cpu, v); 3 }
        0x35 => { let (a,_) = mode_zpx(cpu, read); let v = read(a); op_and(cpu, v); 4 }
        0x2D => { let (a,_) = mode_abs(cpu, read); let v = read(a); op_and(cpu, v); 4 }
        0x3D => { let (a,p) = mode_absx(cpu, read);let v = read(a); op_and(cpu, v); 4+p }
        0x39 => { let (a,p) = mode_absy(cpu, read);let v = read(a); op_and(cpu, v); 4+p }
        0x21 => { let (a,_) = mode_indx(cpu, read);let v = read(a); op_and(cpu, v); 6 }
        0x31 => { let (a,p) = mode_indy(cpu, read);let v = read(a); op_and(cpu, v); 5+p }
        0x32 => { let (a,_) = mode_zpind(cpu, read);let v = read(a); op_and(cpu, v); 5 } // 65C02 AND (zp)
        // ── ORA ──
        0x09 => { let v = fetch(cpu, read);                  op_ora(cpu, v); 2 }
        0x05 => { let (a,_) = mode_zp(cpu, read);  let v = read(a); op_ora(cpu, v); 3 }
        0x15 => { let (a,_) = mode_zpx(cpu, read); let v = read(a); op_ora(cpu, v); 4 }
        0x0D => { let (a,_) = mode_abs(cpu, read); let v = read(a); op_ora(cpu, v); 4 }
        0x1D => { let (a,p) = mode_absx(cpu, read);let v = read(a); op_ora(cpu, v); 4+p }
        0x19 => { let (a,p) = mode_absy(cpu, read);let v = read(a); op_ora(cpu, v); 4+p }
        0x01 => { let (a,_) = mode_indx(cpu, read);let v = read(a); op_ora(cpu, v); 6 }
        0x11 => { let (a,p) = mode_indy(cpu, read);let v = read(a); op_ora(cpu, v); 5+p }
        0x12 => { let (a,_) = mode_zpind(cpu, read);let v = read(a); op_ora(cpu, v); 5 } // 65C02 ORA (zp)
        // ── EOR ──
        0x49 => { let v = fetch(cpu, read);                  op_eor(cpu, v); 2 }
        0x45 => { let (a,_) = mode_zp(cpu, read);  let v = read(a); op_eor(cpu, v); 3 }
        0x55 => { let (a,_) = mode_zpx(cpu, read); let v = read(a); op_eor(cpu, v); 4 }
        0x4D => { let (a,_) = mode_abs(cpu, read); let v = read(a); op_eor(cpu, v); 4 }
        0x5D => { let (a,p) = mode_absx(cpu, read);let v = read(a); op_eor(cpu, v); 4+p }
        0x59 => { let (a,p) = mode_absy(cpu, read);let v = read(a); op_eor(cpu, v); 4+p }
        0x41 => { let (a,_) = mode_indx(cpu, read);let v = read(a); op_eor(cpu, v); 6 }
        0x51 => { let (a,p) = mode_indy(cpu, read);let v = read(a); op_eor(cpu, v); 5+p }
        0x52 => { let (a,_) = mode_zpind(cpu, read);let v = read(a); op_eor(cpu, v); 5 } // 65C02 EOR (zp)
        // ── BIT ──
        0x24 => { let (a,_) = mode_zp(cpu, read);  let v = read(a); op_bit(cpu, v); 3 }
        0x2C => { let (a,_) = mode_abs(cpu, read); let v = read(a); op_bit(cpu, v); 4 }
        // ── CMP ──
        0xC9 => { let v = fetch(cpu, read);                  op_cmp(cpu, cpu.a, v); 2 }
        0xC5 => { let (a,_) = mode_zp(cpu, read);  let v = read(a); op_cmp(cpu, cpu.a, v); 3 }
        0xD5 => { let (a,_) = mode_zpx(cpu, read); let v = read(a); op_cmp(cpu, cpu.a, v); 4 }
        0xCD => { let (a,_) = mode_abs(cpu, read); let v = read(a); op_cmp(cpu, cpu.a, v); 4 }
        0xDD => { let (a,p) = mode_absx(cpu, read);let v = read(a); op_cmp(cpu, cpu.a, v); 4+p }
        0xD9 => { let (a,p) = mode_absy(cpu, read);let v = read(a); op_cmp(cpu, cpu.a, v); 4+p }
        0xC1 => { let (a,_) = mode_indx(cpu, read);let v = read(a); op_cmp(cpu, cpu.a, v); 6 }
        0xD1 => { let (a,p) = mode_indy(cpu, read);let v = read(a); op_cmp(cpu, cpu.a, v); 5+p }
        0xD2 => { let (a,_) = mode_zpind(cpu, read);let v = read(a); op_cmp(cpu, cpu.a, v); 5 } // 65C02 CMP (zp)
        // ── CPX ──
        0xE0 => { let v = fetch(cpu, read);                  op_cmp(cpu, cpu.x, v); 2 }
        0xE4 => { let (a,_) = mode_zp(cpu, read);  let v = read(a); op_cmp(cpu, cpu.x, v); 3 }
        0xEC => { let (a,_) = mode_abs(cpu, read); let v = read(a); op_cmp(cpu, cpu.x, v); 4 }
        // ── CPY ──
        0xC0 => { let v = fetch(cpu, read);                  op_cmp(cpu, cpu.y, v); 2 }
        0xC4 => { let (a,_) = mode_zp(cpu, read);  let v = read(a); op_cmp(cpu, cpu.y, v); 3 }
        0xCC => { let (a,_) = mode_abs(cpu, read); let v = read(a); op_cmp(cpu, cpu.y, v); 4 }
        // ── ASL ──
        0x0A => { let v = cpu.a; cpu.a = op_asl(cpu, v); 2 }
        0x06 => { let (a,_) = mode_zp(cpu, read);  let v = read(a); let r = op_asl(cpu, v); write(a, r); 5 }
        0x16 => { let (a,_) = mode_zpx(cpu, read); let v = read(a); let r = op_asl(cpu, v); write(a, r); 6 }
        0x0E => { let (a,_) = mode_abs(cpu, read); let v = read(a); let r = op_asl(cpu, v); write(a, r); 6 }
        0x1E => { let (a,_) = mode_absx(cpu, read);let v = read(a); let r = op_asl(cpu, v); write(a, r); 7 }
        // ── LSR ──
        0x4A => { let v = cpu.a; cpu.a = op_lsr(cpu, v); 2 }
        0x46 => { let (a,_) = mode_zp(cpu, read);  let v = read(a); let r = op_lsr(cpu, v); write(a, r); 5 }
        0x56 => { let (a,_) = mode_zpx(cpu, read); let v = read(a); let r = op_lsr(cpu, v); write(a, r); 6 }
        0x4E => { let (a,_) = mode_abs(cpu, read); let v = read(a); let r = op_lsr(cpu, v); write(a, r); 6 }
        0x5E => { let (a,_) = mode_absx(cpu, read);let v = read(a); let r = op_lsr(cpu, v); write(a, r); 7 }
        // ── ROL ──
        0x2A => { let v = cpu.a; cpu.a = op_rol(cpu, v); 2 }
        0x26 => { let (a,_) = mode_zp(cpu, read);  let v = read(a); let r = op_rol(cpu, v); write(a, r); 5 }
        0x36 => { let (a,_) = mode_zpx(cpu, read); let v = read(a); let r = op_rol(cpu, v); write(a, r); 6 }
        0x2E => { let (a,_) = mode_abs(cpu, read); let v = read(a); let r = op_rol(cpu, v); write(a, r); 6 }
        0x3E => { let (a,_) = mode_absx(cpu, read);let v = read(a); let r = op_rol(cpu, v); write(a, r); 7 }
        // ── ROR ──
        0x6A => { let v = cpu.a; cpu.a = op_ror(cpu, v); 2 }
        0x66 => { let (a,_) = mode_zp(cpu, read);  let v = read(a); let r = op_ror(cpu, v); write(a, r); 5 }
        0x76 => { let (a,_) = mode_zpx(cpu, read); let v = read(a); let r = op_ror(cpu, v); write(a, r); 6 }
        0x6E => { let (a,_) = mode_abs(cpu, read); let v = read(a); let r = op_ror(cpu, v); write(a, r); 6 }
        0x7E => { let (a,_) = mode_absx(cpu, read);let v = read(a); let r = op_ror(cpu, v); write(a, r); 7 }
        // ── INC ──
        0xE6 => { let (a,_) = mode_zp(cpu, read);  let v = read(a).wrapping_add(1); cpu.p.set_nz(v); write(a, v); 5 }
        0xF6 => { let (a,_) = mode_zpx(cpu, read); let v = read(a).wrapping_add(1); cpu.p.set_nz(v); write(a, v); 6 }
        0xEE => { let (a,_) = mode_abs(cpu, read); let v = read(a).wrapping_add(1); cpu.p.set_nz(v); write(a, v); 6 }
        0xFE => { let (a,_) = mode_absx(cpu, read);let v = read(a).wrapping_add(1); cpu.p.set_nz(v); write(a, v); 7 }
        // ── DEC ──
        0xC6 => { let (a,_) = mode_zp(cpu, read);  let v = read(a).wrapping_sub(1); cpu.p.set_nz(v); write(a, v); 5 }
        0xD6 => { let (a,_) = mode_zpx(cpu, read); let v = read(a).wrapping_sub(1); cpu.p.set_nz(v); write(a, v); 6 }
        0xCE => { let (a,_) = mode_abs(cpu, read); let v = read(a).wrapping_sub(1); cpu.p.set_nz(v); write(a, v); 6 }
        0xDE => { let (a,_) = mode_absx(cpu, read);let v = read(a).wrapping_sub(1); cpu.p.set_nz(v); write(a, v); 7 }
        // ── INX DEX INY DEY ──
        0xE8 => { cpu.x = cpu.x.wrapping_add(1); let v = cpu.x; cpu.p.set_nz(v); 2 }
        0xCA => { cpu.x = cpu.x.wrapping_sub(1); let v = cpu.x; cpu.p.set_nz(v); 2 }
        0xC8 => { cpu.y = cpu.y.wrapping_add(1); let v = cpu.y; cpu.p.set_nz(v); 2 }
        0x88 => { cpu.y = cpu.y.wrapping_sub(1); let v = cpu.y; cpu.p.set_nz(v); 2 }
        // ── Transfer ──
        0xAA => { cpu.x = cpu.a; let v = cpu.x; cpu.p.set_nz(v); 2 }  // TAX
        0x8A => { cpu.a = cpu.x; let v = cpu.a; cpu.p.set_nz(v); 2 }  // TXA
        0xA8 => { cpu.y = cpu.a; let v = cpu.y; cpu.p.set_nz(v); 2 }  // TAY
        0x98 => { cpu.a = cpu.y; let v = cpu.a; cpu.p.set_nz(v); 2 }  // TYA
        0xBA => { cpu.x = cpu.sp; let v = cpu.x; cpu.p.set_nz(v); 2 } // TSX
        0x9A => { cpu.sp = cpu.x; 2 }                                   // TXS (no flags)
        // ── Flag ops ──
        0x38 => { cpu.p.set(flags::C, true);  2 }  // SEC
        0x18 => { cpu.p.set(flags::C, false); 2 }  // CLC
        0x78 => { cpu.p.set(flags::I, true);  2 }  // SEI
        0x58 => { cpu.p.set(flags::I, false); 2 }  // CLI
        0xF8 => { cpu.p.set(flags::D, true);  2 }  // SED
        0xD8 => { cpu.p.set(flags::D, false); 2 }  // CLD
        0xB8 => { cpu.p.set(flags::V, false); 2 }  // CLV
        // ── Branch ──
        0x90 => { let c = !cpu.p.get(flags::C); 2 + branch(cpu, read, c) }  // BCC
        0xB0 => { let c =  cpu.p.get(flags::C); 2 + branch(cpu, read, c) }  // BCS
        0xF0 => { let c =  cpu.p.get(flags::Z); 2 + branch(cpu, read, c) }  // BEQ
        0xD0 => { let c = !cpu.p.get(flags::Z); 2 + branch(cpu, read, c) }  // BNE
        0x30 => { let c =  cpu.p.get(flags::N); 2 + branch(cpu, read, c) }  // BMI
        0x10 => { let c = !cpu.p.get(flags::N); 2 + branch(cpu, read, c) }  // BPL
        0x70 => { let c =  cpu.p.get(flags::V); 2 + branch(cpu, read, c) }  // BVS
        0x50 => { let c = !cpu.p.get(flags::V); 2 + branch(cpu, read, c) }  // BVC
        // ── JMP ──
        0x4C => { cpu.pc = fetch_word(cpu, read); 3 }
        0x6C => {
            // JMP (abs). The 65C02 fixed the NMOS page-wrap bug: a pointer
            // at $xxFF takes its high byte from $(xx+1)00, not $xx00.
            let ptr = fetch_word(cpu, read);
            let lo = read(ptr) as u16;
            let hi = read(ptr.wrapping_add(1)) as u16;
            cpu.pc = (hi << 8) | lo;
            6
        }
        0x7C => {
            // 65C02 JMP (abs,X)
            let base = fetch_word(cpu, read);
            let ptr = base.wrapping_add(cpu.x as u16);
            let lo = read(ptr) as u16;
            let hi = read(ptr.wrapping_add(1)) as u16;
            cpu.pc = (hi << 8) | lo;
            6
        }
        // ── JSR ──
        0x20 => {
            let addr = fetch_word(cpu, read);
            let ret = cpu.pc.wrapping_sub(1);
            push(cpu, write, (ret >> 8) as u8);
            push(cpu, write, (ret & 0xFF) as u8);
            cpu.pc = addr;
            6
        }
        // ── RTS ──
        0x60 => {
            let lo = pull(cpu, read) as u16;
            let hi = pull(cpu, read) as u16;
            cpu.pc = ((hi << 8) | lo).wrapping_add(1);
            6
        }
        // ── BRK ──
        0x00 => {
            let _ = fetch(cpu, read); // skip signature/padding byte (PC now at BRK+2)
            let pc = cpu.pc;
            push(cpu, write, (pc >> 8) as u8);
            push(cpu, write, (pc & 0xFF) as u8);
            let p_pushed = cpu.p.0 | flags::B | flags::U;
            push(cpu, write, p_pushed);
            cpu.p.set(flags::I, true);
            cpu.p.set(flags::D, false); // 65C02: BRK clears decimal mode
            let lo = read(0xFFFE) as u16;
            let hi = read(0xFFFF) as u16;
            cpu.pc = (hi << 8) | lo;
            7
        }
        // ── RTI ──
        0x40 => {
            let p = pull(cpu, read);
            cpu.p.0 = p | flags::U;
            let lo = pull(cpu, read) as u16;
            let hi = pull(cpu, read) as u16;
            cpu.pc = (hi << 8) | lo;
            6
        }
        // ── Stack ──
        0x48 => { let a = cpu.a; push(cpu, write, a); 3 }                            // PHA
        0x68 => { let v = pull(cpu, read); cpu.a = v; cpu.p.set_nz(v); 4 }           // PLA
        0x08 => { let p = cpu.p.0 | flags::B | flags::U; push(cpu, write, p); 3 }   // PHP
        0x28 => { let p = pull(cpu, read); cpu.p.0 = p | flags::U; 4 }               // PLP
        // ── 65C02 additions ──
        0xDA => { let x = cpu.x; push(cpu, write, x); 3 }                            // PHX
        0xFA => { let v = pull(cpu, read); cpu.x = v; cpu.p.set_nz(v); 4 }           // PLX
        0x5A => { let y = cpu.y; push(cpu, write, y); 3 }                            // PHY
        0x7A => { let v = pull(cpu, read); cpu.y = v; cpu.p.set_nz(v); 4 }           // PLY
        0x1A => { let v = cpu.a.wrapping_add(1); cpu.p.set_nz(v); cpu.a = v; 2 }     // INC A
        0x3A => { let v = cpu.a.wrapping_sub(1); cpu.p.set_nz(v); cpu.a = v; 2 }     // DEC A
        0x80 => { 2 + branch(cpu, read, true) }                                      // BRA
        0x64 => { let (a,_) = mode_zp(cpu, read);  write(a, 0); 3 }                  // STZ zp
        0x74 => { let (a,_) = mode_zpx(cpu, read); write(a, 0); 4 }                  // STZ zp,X
        0x9C => { let (a,_) = mode_abs(cpu, read); write(a, 0); 4 }                  // STZ abs
        0x9E => { let (a,_) = mode_absx(cpu, read);write(a, 0); 5 }                  // STZ abs,X
        // BIT #imm affects only Z; the indexed forms behave like BIT zp/abs.
        0x89 => { let v = fetch(cpu, read); cpu.p.set(flags::Z, (cpu.a & v) == 0); 2 } // BIT #imm
        0x34 => { let (a,_) = mode_zpx(cpu, read); let v = read(a); op_bit(cpu, v); 4 }   // BIT zp,X
        0x3C => { let (a,p) = mode_absx(cpu, read);let v = read(a); op_bit(cpu, v); 4+p } // BIT abs,X
        // TSB / TRB: Z = (A & M) == 0, then set / clear A's bits in M.
        0x04 => { let (a,_) = mode_zp(cpu, read);  let v = read(a); cpu.p.set(flags::Z, (cpu.a & v) == 0); write(a, v | cpu.a); 5 }  // TSB zp
        0x0C => { let (a,_) = mode_abs(cpu, read); let v = read(a); cpu.p.set(flags::Z, (cpu.a & v) == 0); write(a, v | cpu.a); 6 }  // TSB abs
        0x14 => { let (a,_) = mode_zp(cpu, read);  let v = read(a); cpu.p.set(flags::Z, (cpu.a & v) == 0); write(a, v & !cpu.a); 5 } // TRB zp
        0x1C => { let (a,_) = mode_abs(cpu, read); let v = read(a); cpu.p.set(flags::Z, (cpu.a & v) == 0); write(a, v & !cpu.a); 6 } // TRB abs
        // WDC W65C02S: WAI / STP
        0xCB => { cpu.waiting = true; 3 }
        0xDB => { cpu.stopped = true; 3 }
        // Rockwell/WDC bit ops: RMBn ($n7, n<8), SMBn ($n7, n>=8)
        op if op & 0x0F == 0x07 => {
            let (a,_) = mode_zp(cpu, read);
            let v = read(a);
            let mask = 1u8 << ((op >> 4) & 0x07);
            let r = if op >= 0x80 { v | mask } else { v & !mask };
            write(a, r);
            5
        }
        // BBRn ($nF, n<8) / BBSn ($nF, n>=8): zp, rel
        op if op & 0x0F == 0x0F => {
            let (a,_) = mode_zp(cpu, read);
            let v = read(a);
            let set = v & (1u8 << ((op >> 4) & 0x07)) != 0;
            let cond = if op >= 0x80 { set } else { !set };
            5 + branch(cpu, read, cond)
        }
        // ── NOP ──
        0xEA => 2,
        // 65C02 undefined opcodes are NOPs with fixed lengths and timings.
        0x02 | 0x22 | 0x42 | 0x62 | 0x82 | 0xC2 | 0xE2 => { let _ = fetch(cpu, read); 2 }
        0x44 => { let _ = fetch(cpu, read); 3 }
        0x54 | 0xD4 | 0xF4 => { let _ = fetch(cpu, read); 4 }
        0x5C => { let _ = fetch_word(cpu, read); 8 }
        0xDC | 0xFC => { let _ = fetch_word(cpu, read); 4 }
        // Remaining $x3 / $xB opcodes: one byte, one cycle.
        _ => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Mem(Vec<u8>);
    impl Mem {
        fn new() -> Self {
            Mem(vec![0u8; 0x10000])
        }
        fn load(&mut self, addr: u16, bytes: &[u8]) {
            for (i, &b) in bytes.iter().enumerate() {
                self.0[addr as usize + i] = b;
            }
        }
    }

    fn new_cpu_at(pc: u16) -> Cpu {
        let mut cpu = Cpu::new();
        cpu.pc = pc;
        cpu
    }

    fn run(cpu: &mut Cpu, mem: &mut Mem, steps: usize) {
        // Safety: mirrors emulator.rs's Machine::step_one -- read and write
        // callbacks are invoked sequentially by execute(), never
        // concurrently, so aliasing this pointer is sound.
        let mem_ptr: *mut Mem = mem;
        for _ in 0..steps {
            execute(
                cpu,
                &mut |a: u16| unsafe { (&(*mem_ptr).0)[a as usize] },
                &mut |a: u16, v: u8| unsafe { (&mut (*mem_ptr).0)[a as usize] = v },
            );
        }
    }

    // Mirrors wyrmhold's title_screen @settle bracket (wyrmhold.asm:55-63):
    // PHX / (X clobbered by callees) / PLX must restore X exactly. Before
    // this bead, $DA/$FA fell through to the illegal-opcode 2-cycle-NOP
    // wildcard, so PHX never pushed and PLX never restored -- this is
    // pe-fa4g's bug 2, confirmed here directly against the CPU core with no
    // firmware/disk.img involved at all.
    #[test]
    fn phx_plx_round_trip_preserves_x_across_clobber() {
        let mut mem = Mem::new();
        mem.load(0x0800, &[
            0xDA,       // PHX
            0xA2, 0x99, // LDX #$99  (clobber X, simulating a callee)
            0xFA,       // PLX
        ]);
        let mut cpu = new_cpu_at(0x0800);
        cpu.x = 0x27;
        let sp_before = cpu.sp;
        run(&mut cpu, &mut mem, 3);
        assert_eq!(cpu.x, 0x27, "PLX must restore the X pushed by PHX, not leave X clobbered");
        assert_eq!(cpu.sp, sp_before, "stack pointer must be balanced after PHX ... PLX");
    }

    #[test]
    fn phy_ply_round_trip_preserves_y_across_clobber() {
        let mut mem = Mem::new();
        mem.load(0x0800, &[
            0x5A,       // PHY
            0xA0, 0x42, // LDY #$42 (clobber Y)
            0x7A,       // PLY
        ]);
        let mut cpu = new_cpu_at(0x0800);
        cpu.y = 0x11;
        run(&mut cpu, &mut mem, 3);
        assert_eq!(cpu.y, 0x11, "PLY must restore the Y pushed by PHY");
    }

    #[test]
    fn plx_ply_set_zero_and_negative_flags() {
        let mut mem = Mem::new();
        mem.load(0x0800, &[0xDA, 0xFA]); // PHX / PLX
        let mut cpu = new_cpu_at(0x0800);
        cpu.x = 0x00;
        run(&mut cpu, &mut mem, 2);
        assert!(cpu.p.get(flags::Z), "PLX of 0 must set Z");
        assert!(!cpu.p.get(flags::N));

        let mut mem2 = Mem::new();
        mem2.load(0x0800, &[0xDA, 0xFA]);
        let mut cpu2 = new_cpu_at(0x0800);
        cpu2.x = 0x80;
        run(&mut cpu2, &mut mem2, 2);
        assert!(cpu2.p.get(flags::N), "PLX of $80 must set N");
    }

    #[test]
    fn stz_writes_zero_regardless_of_prior_memory_all_modes() {
        let mut mem = Mem::new();
        mem.0[0x0010] = 0xFF;
        mem.0[0x0020] = 0xFF;
        mem.0[0x3000] = 0xFF;
        mem.0[0x3010] = 0xFF;
        mem.load(0x0800, &[
            0x64, 0x10,       // STZ $10
            0xA2, 0x05,       // LDX #5
            0x74, 0x1B,       // STZ $1B,X -> $20
            0x9C, 0x00, 0x30, // STZ $3000
            0x9E, 0x0B, 0x30, // STZ $3000,X -> $3010
        ]);
        let mut cpu = new_cpu_at(0x0800);
        run(&mut cpu, &mut mem, 5);
        assert_eq!(mem.0[0x0010], 0, "STZ zp");
        assert_eq!(mem.0[0x0020], 0, "STZ zp,X");
        assert_eq!(mem.0[0x3000], 0, "STZ abs");
        assert_eq!(mem.0[0x3010], 0, "STZ abs,X");
    }

    #[test]
    fn bra_always_branches_forward() {
        let mut mem = Mem::new();
        mem.load(0x0800, &[
            0x80, 0x02, // BRA $0804
            0xA2, 0xDE, // LDX #$DE (must be skipped -- not a real instruction path)
            0xA2, 0x55, // LDX #$55
        ]);
        let mut cpu = new_cpu_at(0x0800);
        run(&mut cpu, &mut mem, 2);
        assert_eq!(cpu.x, 0x55, "BRA must unconditionally skip the poison LDX");
    }

    #[test]
    fn bra_branches_backward() {
        let mut mem = Mem::new();
        mem.load(0x0800, &[
            0xA2, 0x00, // LDX #0
            0xE8,       // @loop: INX
            0x80, 0xFD, // BRA @loop (back 3: to the INX at $0802)
        ]);
        let mut cpu = new_cpu_at(0x0800);
        run(&mut cpu, &mut mem, 1); // LDX #0
        for _ in 0..5 {
            run(&mut cpu, &mut mem, 2); // INX; BRA
        }
        assert_eq!(cpu.x, 5);
    }

    #[test]
    fn inc_a_dec_a_wrap_and_set_flags() {
        let mut mem = Mem::new();
        mem.load(0x0800, &[0x1A]); // INC A
        let mut cpu = new_cpu_at(0x0800);
        cpu.a = 0xFF;
        run(&mut cpu, &mut mem, 1);
        assert_eq!(cpu.a, 0x00, "INC A must wrap $FF -> $00");
        assert!(cpu.p.get(flags::Z));

        let mut mem2 = Mem::new();
        mem2.load(0x0800, &[0x3A]); // DEC A
        let mut cpu2 = new_cpu_at(0x0800);
        cpu2.a = 0x00;
        run(&mut cpu2, &mut mem2, 1);
        assert_eq!(cpu2.a, 0xFF, "DEC A must wrap $00 -> $FF");
        assert!(cpu2.p.get(flags::N));
    }

    #[test]
    fn zp_indirect_no_index_addressing_reads_and_writes_the_pointed_at_byte() {
        // (zp) -- reads the 16-bit pointer at zp/zp+1 with no X or Y offset,
        // distinct from the pre-existing (zp,X) and (zp),Y modes. Used
        // genuinely by DOS65_OS/software/speedscript (io.asm, spsc.asm).
        let mut mem = Mem::new();
        mem.0[0x0050] = 0x00; // pointer low
        mem.0[0x0051] = 0x40; // pointer high -> $4000
        mem.0[0x4000] = 0x77;
        mem.load(0x0800, &[0xB2, 0x50]); // LDA ($50)
        let mut cpu = new_cpu_at(0x0800);
        run(&mut cpu, &mut mem, 1);
        assert_eq!(cpu.a, 0x77, "LDA (zp) must read through the zp pointer with no index");

        mem.load(0x0802, &[0x92, 0x50]); // STA ($50)
        cpu.a = 0x99;
        run(&mut cpu, &mut mem, 1);
        assert_eq!(mem.0[0x4000], 0x99, "STA (zp) must write through the zp pointer with no index");
    }

    /// Run one ADC or SBC immediate in decimal mode and return (A, C).
    fn bcd(op: u8, a: u8, v: u8, carry: bool) -> (u8, bool) {
        let mut mem = Mem::new();
        mem.load(0x0800, &[0xF8, op, v]); // SED; ADC/SBC #v
        let mut cpu = new_cpu_at(0x0800);
        cpu.a = a;
        cpu.p.set(flags::C, carry);
        run(&mut cpu, &mut mem, 2);
        (cpu.a, cpu.p.get(flags::C))
    }

    #[test]
    fn decimal_mode_adc() {
        assert_eq!(bcd(0x69, 0x09, 0x01, false), (0x10, false));
        assert_eq!(bcd(0x69, 0x58, 0x46, false), (0x04, true));
        assert_eq!(bcd(0x69, 0x99, 0x01, false), (0x00, true));
        assert_eq!(bcd(0x69, 0x12, 0x34, true), (0x47, false));
    }

    #[test]
    fn decimal_mode_sbc() {
        assert_eq!(bcd(0xE9, 0x10, 0x01, true), (0x09, true));
        assert_eq!(bcd(0xE9, 0x50, 0x25, true), (0x25, true));
        assert_eq!(bcd(0xE9, 0x00, 0x01, true), (0x99, false));
        assert_eq!(bcd(0xE9, 0x46, 0x12, false), (0x33, true));
    }

    #[test]
    fn decimal_result_sets_z_on_65c02() {
        let mut mem = Mem::new();
        mem.load(0x0800, &[0xF8, 0x69, 0x01]); // SED; ADC #$01
        let mut cpu = new_cpu_at(0x0800);
        cpu.a = 0x99;
        run(&mut cpu, &mut mem, 2);
        assert!(cpu.p.get(flags::Z), "65C02 sets Z from the BCD result ($00)");
    }

    #[test]
    fn jmp_indirect_does_not_wrap_within_page() {
        let mut mem = Mem::new();
        mem.0[0x12FF] = 0x34;
        mem.0[0x1300] = 0x56; // 65C02 reads the high byte here
        mem.0[0x1200] = 0x99; // the NMOS bug would read here
        mem.load(0x0800, &[0x6C, 0xFF, 0x12]);
        let mut cpu = new_cpu_at(0x0800);
        run(&mut cpu, &mut mem, 1);
        assert_eq!(cpu.pc, 0x5634);
    }

    #[test]
    fn jmp_absolute_indexed_indirect() {
        let mut mem = Mem::new();
        mem.0[0x2004] = 0x00;
        mem.0[0x2005] = 0x30;
        mem.load(0x0800, &[0x7C, 0x00, 0x20]); // JMP ($2000,X)
        let mut cpu = new_cpu_at(0x0800);
        cpu.x = 4;
        run(&mut cpu, &mut mem, 1);
        assert_eq!(cpu.pc, 0x3000);
    }

    #[test]
    fn tsb_trb_and_bit_immediate() {
        let mut mem = Mem::new();
        mem.0[0x0010] = 0b1010_0000;
        mem.load(0x0800, &[
            0x04, 0x10, // TSB $10
            0x14, 0x10, // TRB $10
            0x89, 0x01, // BIT #$01
        ]);
        let mut cpu = new_cpu_at(0x0800);
        cpu.a = 0b0000_0011;
        run(&mut cpu, &mut mem, 1);
        assert_eq!(mem.0[0x0010], 0b1010_0011);
        assert!(cpu.p.get(flags::Z), "TSB: A & M was zero before the set");
        run(&mut cpu, &mut mem, 1);
        assert_eq!(mem.0[0x0010], 0b1010_0000);
        assert!(!cpu.p.get(flags::Z), "TRB: A & M was non-zero before the clear");
        cpu.p.set(flags::N, true);
        run(&mut cpu, &mut mem, 1);
        assert!(!cpu.p.get(flags::Z));
        assert!(cpu.p.get(flags::N), "BIT #imm must leave N alone");
    }

    #[test]
    fn rmb_smb_bbr_bbs() {
        let mut mem = Mem::new();
        mem.0[0x0020] = 0x00;
        mem.load(0x0800, &[
            0xB7, 0x20,       // SMB3 $20
            0x3F, 0x20, 0x10, // BBR3 $20,+16 (not taken: bit set)
            0xBF, 0x20, 0x02, // BBS3 $20,+2  (taken -> $080A)
            0xEA, 0xEA,
            0x37, 0x20,       // $080A: RMB3 $20
        ]);
        let mut cpu = new_cpu_at(0x0800);
        run(&mut cpu, &mut mem, 1);
        assert_eq!(mem.0[0x0020], 0x08);
        run(&mut cpu, &mut mem, 1);
        assert_eq!(cpu.pc, 0x0805, "BBR3 must fall through when bit 3 is set");
        run(&mut cpu, &mut mem, 1);
        assert_eq!(cpu.pc, 0x080A, "BBS3 must branch when bit 3 is set");
        run(&mut cpu, &mut mem, 1);
        assert_eq!(mem.0[0x0020], 0x00);
    }

    #[test]
    fn undefined_opcodes_skip_their_operands() {
        let mut mem = Mem::new();
        mem.load(0x0800, &[0x02, 0xA9, 0x5C, 0x00, 0x00, 0x03, 0xA2, 0x42]);
        let mut cpu = new_cpu_at(0x0800);
        run(&mut cpu, &mut mem, 4); // NOP #imm; NOP abs (5C); 1-byte NOP; LDX #$42
        assert_eq!(cpu.x, 0x42);
    }

    #[test]
    fn irq_is_masked_by_i_and_taken_when_clear() {
        let mut mem = Mem::new();
        mem.0[0xFFFE] = 0x00;
        mem.0[0xFFFF] = 0x90;
        let mut cpu = new_cpu_at(0x1234);
        cpu.p.set(flags::I, true);
        let mem_ptr: *mut Mem = &mut mem;
        let taken = cpu.irq(
            |a| unsafe { (&(*mem_ptr).0)[a as usize] },
            |a, v| unsafe { (&mut (*mem_ptr).0)[a as usize] = v },
        );
        assert_eq!(taken, 0);
        assert_eq!(cpu.pc, 0x1234);

        cpu.p.set(flags::I, false);
        cpu.p.set(flags::D, true);
        let taken = cpu.irq(
            |a| unsafe { (&(*mem_ptr).0)[a as usize] },
            |a, v| unsafe { (&mut (*mem_ptr).0)[a as usize] = v },
        );
        assert_eq!(taken, 7);
        assert_eq!(cpu.pc, 0x9000);
        assert!(cpu.p.get(flags::I));
        assert!(!cpu.p.get(flags::D), "65C02 clears D on interrupt entry");
        assert_eq!(mem.0[0x01FF], 0x12);
        assert_eq!(mem.0[0x01FE], 0x34);
        assert_eq!(mem.0[0x01FD] & flags::B, 0, "IRQ pushes P with B clear");
    }
}
