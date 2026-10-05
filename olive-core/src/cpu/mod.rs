//! SM83 CPU (Pan Docs "CPU Instruction Set", GCTR chapter 2).
//!
//! Timing: every memory access costs one M-cycle and goes through [`CpuBus::read`] /
//! [`CpuBus::write`], which advance the rest of the machine by one M-cycle *before* the access.
//! Internal cycles (16-bit ALU, taken branches, interrupt dispatch) call [`CpuBus::idle`].

#[cfg(feature = "savestate")]
use serde::{Deserialize, Serialize};

mod ops;

/// What the CPU needs from the machine.
pub trait CpuBus {
    /// Advance one M-cycle, then read.
    fn read(&mut self, addr: u16) -> u8;
    /// Advance one M-cycle, then write.
    fn write(&mut self, addr: u16, val: u8);
    /// Advance one M-cycle with no access.
    fn idle(&mut self);
    /// IE & IF & 0x1F.
    fn pending(&self) -> u8;
    /// Clear one IF bit (0..=4).
    fn ack(&mut self, bit: u8);
    /// STOP was executed. Returns true if it was a CGB speed switch (KEY1 armed), which the
    /// bus performs itself (including the stall); false means enter STOP mode.
    fn stop(&mut self) -> bool;
    /// A button is held (STOP mode wakes on joypad).
    fn joypad_wake(&self) -> bool {
        true
    }
}

pub const FLAG_Z: u8 = 0x80;
pub const FLAG_N: u8 = 0x40;
pub const FLAG_H: u8 = 0x20;
pub const FLAG_C: u8 = 0x10;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "savestate", derive(Serialize, Deserialize))]
pub enum RunState {
    #[default]
    Running,
    Halted,
    Stopped,
    /// An illegal opcode (D3, DB, DD, E3, E4, EB, EC, ED, F4, FC, FD) locks the CPU.
    Locked,
}

#[derive(Debug, Clone, Default)]
#[cfg_attr(feature = "savestate", derive(Serialize, Deserialize))]
pub struct Cpu {
    pub a: u8,
    pub f: u8,
    pub b: u8,
    pub c: u8,
    pub d: u8,
    pub e: u8,
    pub h: u8,
    pub l: u8,
    pub sp: u16,
    pub pc: u16,
    pub ime: bool,
    /// EI sets this to 2; it counts down at the end of each instruction and sets IME at 0, so
    /// interrupts are enabled after the instruction following EI.
    pub ei_delay: u8,
    pub state: RunState,
    /// HALT with IME=0 and an interrupt pending: the next opcode byte is read twice.
    pub halt_bug: bool,
    /// Executed instructions (for traces and the harness).
    pub instrs: u64,
    /// `LD B,B` (Mooneye's software breakpoint) has executed. Sticky.
    pub hit_ld_b_b: bool,
}

impl Cpu {
    pub fn af(&self) -> u16 {
        u16::from_be_bytes([self.a, self.f])
    }
    pub fn bc(&self) -> u16 {
        u16::from_be_bytes([self.b, self.c])
    }
    pub fn de(&self) -> u16 {
        u16::from_be_bytes([self.d, self.e])
    }
    pub fn hl(&self) -> u16 {
        u16::from_be_bytes([self.h, self.l])
    }
    pub fn set_af(&mut self, v: u16) {
        self.a = (v >> 8) as u8;
        self.f = v as u8 & 0xF0;
    }
    pub fn set_bc(&mut self, v: u16) {
        [self.b, self.c] = v.to_be_bytes();
    }
    pub fn set_de(&mut self, v: u16) {
        [self.d, self.e] = v.to_be_bytes();
    }
    pub fn set_hl(&mut self, v: u16) {
        [self.h, self.l] = v.to_be_bytes();
    }

    fn flag(&self, f: u8) -> bool {
        self.f & f != 0
    }
    fn set_flags(&mut self, z: bool, n: bool, h: bool, c: bool) {
        self.f = (z as u8) << 7 | (n as u8) << 6 | (h as u8) << 5 | (c as u8) << 4;
    }

    /// Run one instruction, or one interrupt dispatch, or one M-cycle of HALT/STOP.
    pub fn step(&mut self, bus: &mut impl CpuBus) {
        match self.state {
            RunState::Locked => {
                bus.idle();
                return;
            }
            RunState::Stopped => {
                if bus.joypad_wake() {
                    self.state = RunState::Running;
                } else {
                    bus.idle();
                    return;
                }
            }
            RunState::Halted => {
                // A halted CPU keeps fetching the opcode after HALT, one M-cycle at a time, and
                // samples interrupts at the end of each fetch like a running CPU does. With
                // IME=1 that fetch starts the dispatch; with IME=0 the fetched opcode runs.
                let op = bus.read(self.pc);
                if bus.pending() == 0 {
                    return;
                }
                self.state = RunState::Running;
                if self.ime {
                    self.dispatch(bus);
                } else {
                    self.pc = self.pc.wrapping_add(1);
                    self.run_opcode(op, bus);
                }
                return;
            }
            RunState::Running => {}
        }

        // Interrupts are sampled at the end of the opcode fetch: a pending one discards the
        // fetched byte, and that fetch is the first of the dispatch's five M-cycles.
        let op = bus.read(self.pc);
        if self.ime && bus.pending() != 0 {
            self.dispatch(bus);
            return;
        }
        if self.halt_bug {
            self.halt_bug = false;
        } else {
            self.pc = self.pc.wrapping_add(1);
        }
        self.run_opcode(op, bus);
    }

    /// Execute an opcode whose fetch has already happened.
    fn run_opcode(&mut self, op: u8, bus: &mut impl CpuBus) {
        if op == 0x40 {
            self.hit_ld_b_b = true;
        }
        self.execute(op, bus);
        self.instrs += 1;
        if self.ei_delay > 0 {
            self.ei_delay -= 1;
            if self.ei_delay == 0 {
                self.ime = true;
            }
        }
    }

    /// Interrupt dispatch after the discarded fetch: 4 more M-cycles (5 in all). The vector is
    /// chosen after the high byte of PC is pushed, so a push that overwrites IE can cancel the
    /// interrupt (then PC = 0x0000).
    fn dispatch(&mut self, bus: &mut impl CpuBus) {
        self.ime = false;
        self.ei_delay = 0;
        bus.idle();
        self.sp = self.sp.wrapping_sub(1);
        bus.write(self.sp, (self.pc >> 8) as u8);
        let pending = bus.pending();
        self.sp = self.sp.wrapping_sub(1);
        bus.write(self.sp, self.pc as u8);
        if pending == 0 {
            self.pc = 0;
        } else {
            let bit = pending.trailing_zeros() as u8;
            bus.ack(bit);
            self.pc = 0x40 + 8 * bit as u16;
        }
        bus.idle();
    }

    fn imm8(&mut self, bus: &mut impl CpuBus) -> u8 {
        let v = bus.read(self.pc);
        self.pc = self.pc.wrapping_add(1);
        v
    }

    fn imm16(&mut self, bus: &mut impl CpuBus) -> u16 {
        let lo = self.imm8(bus);
        let hi = self.imm8(bus);
        u16::from_le_bytes([lo, hi])
    }

    fn push16(&mut self, bus: &mut impl CpuBus, v: u16) {
        bus.idle();
        self.sp = self.sp.wrapping_sub(1);
        bus.write(self.sp, (v >> 8) as u8);
        self.sp = self.sp.wrapping_sub(1);
        bus.write(self.sp, v as u8);
    }

    fn pop16(&mut self, bus: &mut impl CpuBus) -> u16 {
        let lo = bus.read(self.sp);
        self.sp = self.sp.wrapping_add(1);
        let hi = bus.read(self.sp);
        self.sp = self.sp.wrapping_add(1);
        u16::from_le_bytes([lo, hi])
    }

    fn halt(&mut self, bus: &mut impl CpuBus) {
        if self.ei_delay == 1 && bus.pending() != 0 {
            // EI; HALT with an interrupt pending: IME comes on as HALT ends, the interrupt is
            // taken with HALT as the return address, and HALT runs again after it (SameSuite
            // interrupt/ei_delay_halt).
            self.pc = self.pc.wrapping_sub(1);
            return;
        }
        if !self.ime && bus.pending() != 0 {
            // HALT bug: no halt, and the next opcode byte is read twice.
            self.halt_bug = true;
        } else {
            self.state = RunState::Halted;
        }
    }

    fn stop(&mut self, bus: &mut impl CpuBus) {
        // STOP is two bytes; the second is skipped.
        self.pc = self.pc.wrapping_add(1);
        if !bus.stop() {
            self.state = RunState::Stopped;
        }
    }
}

#[cfg(test)]
mod tests;
