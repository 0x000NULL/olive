//! Joypad (Pan Docs "Joypad Input"). Buttons use the CORE-ABI bit order:
//! A, B, Select, Start, Right, Left, Up, Down (bits 0-7; 1 = pressed).

#[cfg(feature = "savestate")]
use serde::{Deserialize, Serialize};

pub mod button {
    pub const A: u8 = 1 << 0;
    pub const B: u8 = 1 << 1;
    pub const SELECT: u8 = 1 << 2;
    pub const START: u8 = 1 << 3;
    pub const RIGHT: u8 = 1 << 4;
    pub const LEFT: u8 = 1 << 5;
    pub const UP: u8 = 1 << 6;
    pub const DOWN: u8 = 1 << 7;

    pub const NAMES: [&str; 8] = ["A", "B", "SELECT", "START", "RIGHT", "LEFT", "UP", "DOWN"];

    pub fn from_name(s: &str) -> Option<u8> {
        NAMES.iter().position(|n| n.eq_ignore_ascii_case(s)).map(|i| 1 << i)
    }
}

#[derive(Debug, Clone, Default)]
#[cfg_attr(feature = "savestate", derive(Serialize, Deserialize))]
pub struct Joypad {
    /// P1 bits 4-5 (0 = selected).
    pub select: u8,
    pub held: u8,
}

impl Joypad {
    fn lines(&self, select: u8, held: u8) -> u8 {
        let mut low = 0x0F;
        if select & 0x10 == 0 {
            low &= !(held >> 4); // d-pad: Right Left Up Down
        }
        if select & 0x20 == 0 {
            low &= !(held & 0x0F); // A B Select Start
        }
        low
    }

    pub fn read(&self) -> u8 {
        0xC0 | self.select | self.lines(self.select, self.held)
    }

    pub fn write(&mut self, v: u8, iflag: &mut u8) {
        let before = self.lines(self.select, self.held);
        self.select = v & 0x30;
        self.raise(before, iflag);
    }

    pub fn set(&mut self, held: u8, iflag: &mut u8) {
        let before = self.lines(self.select, self.held);
        self.held = held;
        self.raise(before, iflag);
    }

    /// A selected line going high-to-low requests the joypad interrupt.
    fn raise(&self, before: u8, iflag: &mut u8) {
        let after = self.lines(self.select, self.held);
        if before & !after != 0 {
            *iflag |= 0x10;
        }
    }
}
