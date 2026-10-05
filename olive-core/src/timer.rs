//! DIV/TIMA/TMA/TAC (Pan Docs "Timer and Divider Registers", "Timer obscure behaviour").
//!
//! DIV is the top byte of a 16-bit system counter that advances 4 per M-cycle (it runs at the
//! CPU clock, so it doubles in CGB double speed). TIMA increments on a falling edge of
//! `counter bit (TAC select) AND TAC enable`, so writing DIV or TAC can increment it too.
//! On overflow TIMA reads 0 for one M-cycle; then TMA is loaded and the interrupt is requested.
//! A TIMA write during that cycle cancels the reload; during the reload cycle TIMA writes are
//! ignored and TMA writes go straight through to TIMA.

#[cfg(feature = "savestate")]
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "savestate", derive(Serialize, Deserialize))]
enum Reload {
    #[default]
    Idle,
    /// Overflowed this M-cycle; TIMA reads 0; reload at the next M-cycle.
    Pending,
    /// TMA was loaded this M-cycle.
    Done,
}

#[derive(Debug, Clone, Default)]
#[cfg_attr(feature = "savestate", derive(Serialize, Deserialize))]
pub struct Timer {
    pub counter: u16,
    pub tima: u8,
    pub tma: u8,
    pub tac: u8,
    reload: Reload,
}

/// Counter bit selected by TAC bits 0-1: 4096, 262144, 65536, 16384 Hz.
fn tac_bit(tac: u8) -> u16 {
    match tac & 3 {
        0 => 1 << 9,
        1 => 1 << 3,
        2 => 1 << 5,
        _ => 1 << 7,
    }
}

impl Timer {
    fn signal(&self, counter: u16, tac: u8) -> bool {
        tac & 4 != 0 && counter & tac_bit(tac) != 0
    }

    fn inc_tima(&mut self) {
        let (v, over) = self.tima.overflowing_add(1);
        self.tima = v;
        if over {
            self.reload = Reload::Pending;
        }
    }

    /// One M-cycle. Returns the old counter so the caller can detect the APU frame-sequencer
    /// edge. Sets bit 2 of `iflag` on the reload.
    pub fn tick(&mut self, iflag: &mut u8) -> u16 {
        match self.reload {
            Reload::Pending => {
                self.tima = self.tma;
                *iflag |= 0x04;
                self.reload = Reload::Done;
            }
            Reload::Done => self.reload = Reload::Idle,
            Reload::Idle => {}
        }
        let old = self.counter;
        self.counter = self.counter.wrapping_add(4);
        if self.signal(old, self.tac) && !self.signal(self.counter, self.tac) {
            self.inc_tima();
        }
        old
    }

    pub fn div(&self) -> u8 {
        (self.counter >> 8) as u8
    }

    /// Writing DIV clears the whole counter. Returns the old counter (a falling edge on the
    /// frame-sequencer bit clocks the APU).
    pub fn write_div(&mut self) -> u16 {
        let old = self.counter;
        if self.signal(old, self.tac) {
            self.inc_tima();
        }
        self.counter = 0;
        old
    }

    pub fn write_tima(&mut self, v: u8) {
        match self.reload {
            Reload::Pending => {
                self.tima = v;
                self.reload = Reload::Idle;
            }
            Reload::Done => {}
            Reload::Idle => self.tima = v,
        }
    }

    pub fn write_tma(&mut self, v: u8) {
        self.tma = v;
        if self.reload == Reload::Done {
            self.tima = v;
        }
    }

    pub fn write_tac(&mut self, v: u8) {
        let c = if std::env::var_os("OLIVE_TACX").is_some() { self.counter.wrapping_sub(4) } else { self.counter };
        let old = self.signal(c, self.tac);
        self.tac = v & 7;
        if old && !self.signal(c, self.tac) {
            self.inc_tima();
        }
    }

    pub fn read_tac(&self) -> u8 {
        0xF8 | self.tac
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tima_counts_at_262144_hz() {
        let mut t = Timer { tac: 0x05, ..Default::default() };
        let mut i = 0;
        for _ in 0..4 * 10 {
            t.tick(&mut i);
        }
        assert_eq!(t.tima, 10, "one increment per 4 M-cycles at TAC=01");
    }

    #[test]
    fn overflow_reads_zero_then_reloads_with_interrupt() {
        let mut t = Timer { tac: 0x05, tima: 0xFF, tma: 0x42, counter: 12, ..Default::default() };
        let mut i = 0;
        t.tick(&mut i); // bit 3 falls: overflow
        assert_eq!((t.tima, i), (0, 0));
        t.tick(&mut i);
        assert_eq!((t.tima, i), (0x42, 4));
    }

    #[test]
    fn tima_write_during_overflow_cycle_cancels_reload() {
        let mut t = Timer { tac: 0x05, tima: 0xFF, tma: 0x42, counter: 12, ..Default::default() };
        let mut i = 0;
        t.tick(&mut i);
        t.write_tima(0x10);
        t.tick(&mut i);
        assert_eq!((t.tima, i), (0x10, 0));
    }

    #[test]
    fn div_write_can_increment_tima() {
        let mut t = Timer { tac: 0x05, counter: 8, ..Default::default() };
        t.write_div();
        assert_eq!((t.tima, t.counter), (1, 0));
    }
}
