//! CPU unit tests on a flat 64 KiB bus.

use super::*;

struct Flat {
    mem: Vec<u8>,
    cycles: u32,
    ie: u8,
    iflag: u8,
}

impl Flat {
    fn with(program: &[u8]) -> Flat {
        let mut mem = vec![0u8; 0x10000];
        mem[0x100..0x100 + program.len()].copy_from_slice(program);
        Flat { mem, cycles: 0, ie: 0, iflag: 0 }
    }
}

impl CpuBus for Flat {
    fn read(&mut self, a: u16) -> u8 {
        self.cycles += 1;
        self.mem[a as usize]
    }
    fn write(&mut self, a: u16, v: u8) {
        self.cycles += 1;
        self.mem[a as usize] = v;
    }
    fn idle(&mut self) {
        self.cycles += 1;
    }
    fn pending(&self) -> u8 {
        self.ie & self.iflag & 0x1F
    }
    fn ack(&mut self, bit: u8) {
        self.iflag &= !(1 << bit);
    }
    fn stop(&mut self) -> bool {
        false
    }
}

fn cpu() -> Cpu {
    Cpu { pc: 0x100, sp: 0xFFFE, ..Default::default() }
}

/// M-cycles of one instruction.
fn timing(program: &[u8], setup: impl Fn(&mut Cpu)) -> u32 {
    let mut b = Flat::with(program);
    let mut c = cpu();
    setup(&mut c);
    c.step(&mut b);
    b.cycles
}

#[test]
fn instruction_timings() {
    assert_eq!(timing(&[0x00], |_| {}), 1);
    assert_eq!(timing(&[0x01, 0x34, 0x12], |_| {}), 3);
    assert_eq!(timing(&[0x08, 0x00, 0xC0], |_| {}), 5);
    assert_eq!(timing(&[0x34], |c| c.set_hl(0xC000)), 3);
    assert_eq!(timing(&[0xC5], |_| {}), 4);
    assert_eq!(timing(&[0xC1], |_| {}), 3);
    assert_eq!(timing(&[0xCD, 0x00, 0x20], |_| {}), 6);
    assert_eq!(timing(&[0xC9], |_| {}), 4);
    assert_eq!(timing(&[0xC0], |c| c.f = 0), 5, "RET NZ taken");
    assert_eq!(timing(&[0xC0], |c| c.f = FLAG_Z), 2, "RET NZ not taken");
    assert_eq!(timing(&[0x20, 0x05], |c| c.f = 0), 3);
    assert_eq!(timing(&[0x20, 0x05], |c| c.f = FLAG_Z), 2);
    assert_eq!(timing(&[0xE8, 0x01], |_| {}), 4);
    assert_eq!(timing(&[0xF8, 0x01], |_| {}), 3);
    assert_eq!(timing(&[0xCB, 0x46], |c| c.set_hl(0xC000)), 3, "BIT 0,(HL)");
    assert_eq!(timing(&[0xCB, 0x86], |c| c.set_hl(0xC000)), 4, "RES 0,(HL)");
    assert_eq!(timing(&[0xFF], |_| {}), 4);
}

#[test]
fn alu_flags() {
    let mut b = Flat::with(&[0x3E, 0x0F, 0xC6, 0x01, 0xD6, 0x10, 0x27]);
    let mut c = cpu();
    c.step(&mut b);
    c.step(&mut b);
    assert_eq!((c.a, c.f), (0x10, FLAG_H));
    c.step(&mut b);
    assert_eq!((c.a, c.f), (0x00, FLAG_Z | FLAG_N));
    c.step(&mut b);
    assert_eq!(c.a, 0x00, "DAA after a subtraction with no borrows leaves 0");
}

#[test]
fn ei_takes_effect_after_the_next_instruction() {
    let mut b = Flat::with(&[0xFB, 0x00, 0x00]);
    b.ie = 1;
    b.iflag = 1;
    let mut c = cpu();
    c.step(&mut b); // EI
    assert!(!c.ime);
    c.step(&mut b); // NOP: interrupts still off while it runs
    assert_eq!(c.pc, 0x102);
    assert!(c.ime);
    let before = b.cycles;
    c.step(&mut b); // dispatch
    assert_eq!((c.pc, b.cycles - before), (0x40, 5));
}

#[test]
fn halt_bug_reads_the_next_byte_twice() {
    // HALT with IME=0 and an interrupt pending; then INC A runs twice.
    let mut b = Flat::with(&[0x76, 0x3C, 0x00]);
    b.ie = 1;
    b.iflag = 1;
    let mut c = cpu();
    c.step(&mut b);
    assert_eq!(c.state, RunState::Running);
    c.step(&mut b);
    c.step(&mut b);
    assert_eq!((c.a, c.pc), (2, 0x102));
}

#[test]
fn illegal_opcode_locks() {
    let mut b = Flat::with(&[0xD3]);
    let mut c = cpu();
    c.step(&mut b);
    assert_eq!(c.state, RunState::Locked);
}
