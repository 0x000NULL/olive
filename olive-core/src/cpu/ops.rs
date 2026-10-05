//! Opcode execution. Register operands use the usual 3-bit encoding:
//! 0 B, 1 C, 2 D, 3 E, 4 H, 5 L, 6 (HL), 7 A.

use super::{Cpu, CpuBus, FLAG_C, FLAG_H, FLAG_N, FLAG_Z, RunState};

impl Cpu {
    fn get_r(&mut self, bus: &mut impl CpuBus, r: u8) -> u8 {
        match r {
            0 => self.b,
            1 => self.c,
            2 => self.d,
            3 => self.e,
            4 => self.h,
            5 => self.l,
            6 => bus.read(self.hl()),
            _ => self.a,
        }
    }

    fn set_r(&mut self, bus: &mut impl CpuBus, r: u8, v: u8) {
        match r {
            0 => self.b = v,
            1 => self.c = v,
            2 => self.d = v,
            3 => self.e = v,
            4 => self.h = v,
            5 => self.l = v,
            6 => bus.write(self.hl(), v),
            _ => self.a = v,
        }
    }

    /// 16-bit register pairs for LD rr,nn / INC rr / ADD HL,rr: BC DE HL SP.
    fn get_rr(&self, i: u8) -> u16 {
        match i {
            0 => self.bc(),
            1 => self.de(),
            2 => self.hl(),
            _ => self.sp,
        }
    }

    fn set_rr(&mut self, i: u8, v: u16) {
        match i {
            0 => self.set_bc(v),
            1 => self.set_de(v),
            2 => self.set_hl(v),
            _ => self.sp = v,
        }
    }

    fn cond(&self, cc: u8) -> bool {
        match cc {
            0 => !self.flag(FLAG_Z),
            1 => self.flag(FLAG_Z),
            2 => !self.flag(FLAG_C),
            _ => self.flag(FLAG_C),
        }
    }

    fn alu(&mut self, op: u8, v: u8) {
        let a = self.a;
        let carry = self.flag(FLAG_C) as u8;
        match op {
            0 | 1 => {
                // ADD / ADC
                let c = if op == 1 { carry } else { 0 };
                let r = a as u16 + v as u16 + c as u16;
                let h = (a & 0xF) + (v & 0xF) + c > 0xF;
                self.a = r as u8;
                self.set_flags(self.a == 0, false, h, r > 0xFF);
            }
            2 | 3 | 7 => {
                // SUB / SBC / CP
                let c = if op == 3 { carry } else { 0 };
                let r = a as i16 - v as i16 - c as i16;
                let h = (a & 0xF) as i16 - (v & 0xF) as i16 - (c as i16) < 0;
                self.set_flags(r as u8 == 0, true, h, r < 0);
                if op != 7 {
                    self.a = r as u8;
                }
            }
            4 => {
                self.a &= v;
                self.set_flags(self.a == 0, false, true, false);
            }
            5 => {
                self.a ^= v;
                self.set_flags(self.a == 0, false, false, false);
            }
            _ => {
                self.a |= v;
                self.set_flags(self.a == 0, false, false, false);
            }
        }
    }

    fn inc8(&mut self, v: u8) -> u8 {
        let r = v.wrapping_add(1);
        self.f = (self.f & FLAG_C) | if r == 0 { FLAG_Z } else { 0 } | if v & 0xF == 0xF { FLAG_H } else { 0 };
        r
    }

    fn dec8(&mut self, v: u8) -> u8 {
        let r = v.wrapping_sub(1);
        self.f = (self.f & FLAG_C) | FLAG_N | if r == 0 { FLAG_Z } else { 0 } | if v & 0xF == 0 { FLAG_H } else { 0 };
        r
    }

    /// SP + signed e8, flags from the low byte (ADD SP,e and LD HL,SP+e).
    fn sp_plus(&mut self, e: u8) -> u16 {
        let sp = self.sp;
        let off = e as i8 as i16 as u16;
        let h = (sp & 0xF) + (e as u16 & 0xF) > 0xF;
        let c = (sp & 0xFF) + e as u16 > 0xFF;
        self.set_flags(false, false, h, c);
        sp.wrapping_add(off)
    }

    fn daa(&mut self) {
        let mut a = self.a;
        let mut c = self.flag(FLAG_C);
        if !self.flag(FLAG_N) {
            if c || a > 0x99 {
                a = a.wrapping_add(0x60);
                c = true;
            }
            if self.flag(FLAG_H) || a & 0x0F > 0x09 {
                a = a.wrapping_add(0x06);
            }
        } else {
            if c {
                a = a.wrapping_sub(0x60);
            }
            if self.flag(FLAG_H) {
                a = a.wrapping_sub(0x06);
            }
        }
        self.a = a;
        self.f = (self.f & FLAG_N) | if a == 0 { FLAG_Z } else { 0 } | if c { FLAG_C } else { 0 };
    }

    pub(super) fn execute(&mut self, op: u8, bus: &mut impl CpuBus) {
        match op {
            0x00 => {}
            0x10 => self.stop(bus),
            0x76 => self.halt(bus),
            0xF3 => {
                self.ime = false;
                self.ei_delay = 0;
            }
            0xFB => {
                if !self.ime && self.ei_delay == 0 {
                    self.ei_delay = 2;
                }
            }
            0xCB => {
                let cb = self.imm8(bus);
                self.execute_cb(cb, bus);
            }

            // LD r,r' / LD r,(HL) / LD (HL),r
            0x40..=0x7F => {
                let v = self.get_r(bus, op & 7);
                self.set_r(bus, (op >> 3) & 7, v);
            }
            // LD r,n
            0x06 | 0x0E | 0x16 | 0x1E | 0x26 | 0x2E | 0x36 | 0x3E => {
                let v = self.imm8(bus);
                self.set_r(bus, (op >> 3) & 7, v);
            }
            // ALU A,r
            0x80..=0xBF => {
                let v = self.get_r(bus, op & 7);
                self.alu((op >> 3) & 7, v);
            }
            // ALU A,n
            0xC6 | 0xCE | 0xD6 | 0xDE | 0xE6 | 0xEE | 0xF6 | 0xFE => {
                let v = self.imm8(bus);
                self.alu((op >> 3) & 7, v);
            }
            // INC r / DEC r
            0x04 | 0x0C | 0x14 | 0x1C | 0x24 | 0x2C | 0x34 | 0x3C => {
                let r = (op >> 3) & 7;
                let v = self.get_r(bus, r);
                let v = self.inc8(v);
                self.set_r(bus, r, v);
            }
            0x05 | 0x0D | 0x15 | 0x1D | 0x25 | 0x2D | 0x35 | 0x3D => {
                let r = (op >> 3) & 7;
                let v = self.get_r(bus, r);
                let v = self.dec8(v);
                self.set_r(bus, r, v);
            }

            // 16-bit loads
            0x01 | 0x11 | 0x21 | 0x31 => {
                let v = self.imm16(bus);
                self.set_rr(op >> 4, v);
            }
            0x08 => {
                let a = self.imm16(bus);
                bus.write(a, self.sp as u8);
                bus.write(a.wrapping_add(1), (self.sp >> 8) as u8);
            }
            0xF9 => {
                self.sp = self.hl();
                bus.idle();
            }
            0xC5 | 0xD5 | 0xE5 | 0xF5 => {
                let v = match op {
                    0xC5 => self.bc(),
                    0xD5 => self.de(),
                    0xE5 => self.hl(),
                    _ => self.af(),
                };
                self.push16(bus, v);
            }
            0xC1 | 0xD1 | 0xE1 | 0xF1 => {
                let v = self.pop16(bus);
                match op {
                    0xC1 => self.set_bc(v),
                    0xD1 => self.set_de(v),
                    0xE1 => self.set_hl(v),
                    _ => self.set_af(v),
                }
            }

            // Indirect A loads
            0x02 => bus.write(self.bc(), self.a),
            0x12 => bus.write(self.de(), self.a),
            0x22 => {
                let hl = self.hl();
                bus.write(hl, self.a);
                self.set_hl(hl.wrapping_add(1));
            }
            0x32 => {
                let hl = self.hl();
                bus.write(hl, self.a);
                self.set_hl(hl.wrapping_sub(1));
            }
            0x0A => self.a = bus.read(self.bc()),
            0x1A => self.a = bus.read(self.de()),
            0x2A => {
                let hl = self.hl();
                self.a = bus.read(hl);
                self.set_hl(hl.wrapping_add(1));
            }
            0x3A => {
                let hl = self.hl();
                self.a = bus.read(hl);
                self.set_hl(hl.wrapping_sub(1));
            }
            0xE0 => {
                let n = self.imm8(bus);
                bus.write(0xFF00 | n as u16, self.a);
            }
            0xF0 => {
                let n = self.imm8(bus);
                self.a = bus.read(0xFF00 | n as u16);
            }
            0xE2 => bus.write(0xFF00 | self.c as u16, self.a),
            0xF2 => self.a = bus.read(0xFF00 | self.c as u16),
            0xEA => {
                let a = self.imm16(bus);
                bus.write(a, self.a);
            }
            0xFA => {
                let a = self.imm16(bus);
                self.a = bus.read(a);
            }

            // 16-bit arithmetic
            0x03 | 0x13 | 0x23 | 0x33 => {
                let i = op >> 4;
                self.set_rr(i, self.get_rr(i).wrapping_add(1));
                bus.idle();
            }
            0x0B | 0x1B | 0x2B | 0x3B => {
                let i = op >> 4;
                self.set_rr(i, self.get_rr(i).wrapping_sub(1));
                bus.idle();
            }
            0x09 | 0x19 | 0x29 | 0x39 => {
                let hl = self.hl();
                let v = self.get_rr(op >> 4);
                let r = hl as u32 + v as u32;
                let h = (hl & 0xFFF) + (v & 0xFFF) > 0xFFF;
                self.f = (self.f & FLAG_Z) | if h { FLAG_H } else { 0 } | if r > 0xFFFF { FLAG_C } else { 0 };
                self.set_hl(r as u16);
                bus.idle();
            }
            0xE8 => {
                let e = self.imm8(bus);
                self.sp = self.sp_plus(e);
                bus.idle();
                bus.idle();
            }
            0xF8 => {
                let e = self.imm8(bus);
                let v = self.sp_plus(e);
                self.set_hl(v);
                bus.idle();
            }

            // Rotates on A and flag ops
            0x07 => {
                let c = self.a >> 7;
                self.a = self.a << 1 | c;
                self.set_flags(false, false, false, c != 0);
            }
            0x0F => {
                let c = self.a & 1;
                self.a = self.a >> 1 | c << 7;
                self.set_flags(false, false, false, c != 0);
            }
            0x17 => {
                let c = self.a >> 7;
                self.a = self.a << 1 | self.flag(FLAG_C) as u8;
                self.set_flags(false, false, false, c != 0);
            }
            0x1F => {
                let c = self.a & 1;
                self.a = self.a >> 1 | (self.flag(FLAG_C) as u8) << 7;
                self.set_flags(false, false, false, c != 0);
            }
            0x27 => self.daa(),
            0x2F => {
                self.a = !self.a;
                self.f |= FLAG_N | FLAG_H;
            }
            0x37 => self.f = (self.f & FLAG_Z) | FLAG_C,
            0x3F => self.f = (self.f & FLAG_Z) | if self.flag(FLAG_C) { 0 } else { FLAG_C },

            // Jumps
            0x18 => {
                let e = self.imm8(bus);
                self.pc = self.pc.wrapping_add(e as i8 as u16);
                bus.idle();
            }
            0x20 | 0x28 | 0x30 | 0x38 => {
                let e = self.imm8(bus);
                if self.cond((op >> 3) & 3) {
                    self.pc = self.pc.wrapping_add(e as i8 as u16);
                    bus.idle();
                }
            }
            0xC3 => {
                self.pc = self.imm16(bus);
                bus.idle();
            }
            0xC2 | 0xCA | 0xD2 | 0xDA => {
                let a = self.imm16(bus);
                if self.cond((op >> 3) & 3) {
                    self.pc = a;
                    bus.idle();
                }
            }
            0xE9 => self.pc = self.hl(),
            0xCD => {
                let a = self.imm16(bus);
                self.push16(bus, self.pc);
                self.pc = a;
            }
            0xC4 | 0xCC | 0xD4 | 0xDC => {
                let a = self.imm16(bus);
                if self.cond((op >> 3) & 3) {
                    self.push16(bus, self.pc);
                    self.pc = a;
                }
            }
            0xC9 => {
                self.pc = self.pop16(bus);
                bus.idle();
            }
            0xD9 => {
                self.pc = self.pop16(bus);
                bus.idle();
                self.ime = true;
                self.ei_delay = 0;
            }
            0xC0 | 0xC8 | 0xD0 | 0xD8 => {
                bus.idle();
                if self.cond((op >> 3) & 3) {
                    self.pc = self.pop16(bus);
                    bus.idle();
                }
            }
            0xC7 | 0xCF | 0xD7 | 0xDF | 0xE7 | 0xEF | 0xF7 | 0xFF => {
                self.push16(bus, self.pc);
                self.pc = (op & 0x38) as u16;
            }

            // D3 DB DD E3 E4 EB EC ED F4 FC FD
            _ => self.state = RunState::Locked,
        }
    }

    fn execute_cb(&mut self, op: u8, bus: &mut impl CpuBus) {
        let r = op & 7;
        let v = self.get_r(bus, r);
        let bit = (op >> 3) & 7;
        match op >> 6 {
            0 => {
                let (res, c) = match bit {
                    0 => (v.rotate_left(1), v >> 7),
                    1 => (v.rotate_right(1), v & 1),
                    2 => (v << 1 | self.flag(FLAG_C) as u8, v >> 7),
                    3 => (v >> 1 | (self.flag(FLAG_C) as u8) << 7, v & 1),
                    4 => (v << 1, v >> 7),
                    5 => (v >> 1 | (v & 0x80), v & 1),
                    6 => (v.rotate_left(4), 0),
                    _ => (v >> 1, v & 1),
                };
                self.set_flags(res == 0, false, false, c != 0);
                self.set_r(bus, r, res);
            }
            1 => {
                self.f = (self.f & FLAG_C) | FLAG_H | if v & (1 << bit) == 0 { FLAG_Z } else { 0 };
            }
            2 => self.set_r(bus, r, v & !(1 << bit)),
            _ => self.set_r(bus, r, v | (1 << bit)),
        }
    }
}
