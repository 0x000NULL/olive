//! The 93LC56 serial EEPROM on MBC7 carts (Pan Docs "MBC7"): 128 16-bit words, driven bit by bit
//! through the Ax8x register (bit 7 CS, bit 6 CLK, bit 1 DI, bit 0 DO). Commands are a start bit
//! then 10 bits, MSB first, on rising CLK edges:
//! READ 10AAAAAAAx (then 16 bits out), WRITE 01AAAAAAAx (then 16 in), ERASE 11AAAAAAAx,
//! EWEN 0011xxxxxx, EWDS 0000xxxxxx, ERAL 0010xxxxxx, WRAL 0001xxxxxx (then 16 in).
//! The words are stored big-endian in the cart's 256-byte save.

#[cfg(feature = "savestate")]
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "savestate", derive(Serialize, Deserialize))]
enum State {
    /// Waiting for a start bit.
    #[default]
    Idle,
    /// Collecting the 10 command bits.
    Command { bits: u16, n: u8 },
    /// Shifting a word out.
    Read { word: u16, n: u8 },
    /// Shifting a word in for one address, or every address (`all`).
    Write { addr: u8, all: bool, word: u16, n: u8 },
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "savestate", derive(Serialize, Deserialize))]
pub struct Eeprom {
    cs: bool,
    clk: bool,
    di: bool,
    pub dout: bool,
    write_enabled: bool,
    state: State,
}

impl Eeprom {
    pub fn read(&self) -> u8 {
        (self.cs as u8) << 7 | (self.clk as u8) << 6 | (self.di as u8) << 1 | self.dout as u8
    }

    /// A write to Ax8x. Returns true when `mem` (the 256 bytes) changed.
    pub fn write(&mut self, v: u8, mem: &mut [u8]) -> bool {
        let cs = v & 0x80 != 0;
        let clk = v & 0x40 != 0;
        let di = v & 0x02 != 0;
        let rising = cs && clk && !self.clk;
        self.cs = cs;
        self.clk = clk;
        self.di = di;
        if !cs {
            self.state = State::Idle;
            return false;
        }
        if !rising {
            return false;
        }
        let mut changed = false;
        self.state = match self.state {
            State::Idle => {
                if di {
                    State::Command { bits: 0, n: 0 }
                } else {
                    State::Idle
                }
            }
            State::Command { bits, n } => {
                let bits = bits << 1 | di as u16;
                if n + 1 < 10 {
                    State::Command { bits, n: n + 1 }
                } else {
                    let addr = ((bits >> 1) & 0x7F) as u8;
                    match bits >> 8 {
                        0b10 => {
                            // A dummy 0 bit comes out before the word.
                            self.dout = false;
                            State::Read { word: word(mem, addr), n: 16 }
                        }
                        0b01 => State::Write { addr, all: false, word: 0, n: 16 },
                        0b11 => {
                            if self.write_enabled {
                                put(mem, addr, 0xFFFF);
                                changed = true;
                            }
                            self.dout = true;
                            State::Idle
                        }
                        _ => match (bits >> 6) & 3 {
                            0b11 => {
                                self.write_enabled = true;
                                State::Idle
                            }
                            0b00 => {
                                self.write_enabled = false;
                                State::Idle
                            }
                            0b10 => {
                                if self.write_enabled {
                                    mem.fill(0xFF);
                                    changed = true;
                                }
                                self.dout = true;
                                State::Idle
                            }
                            _ => State::Write { addr: 0, all: true, word: 0, n: 16 },
                        },
                    }
                }
            }
            State::Read { word, n } => {
                self.dout = word & 0x8000 != 0;
                if n > 1 { State::Read { word: word << 1, n: n - 1 } } else { State::Idle }
            }
            State::Write { addr, all, word, n } => {
                let word = word << 1 | di as u16;
                if n > 1 {
                    State::Write { addr, all, word, n: n - 1 }
                } else {
                    if self.write_enabled {
                        if all {
                            for a in 0..128 {
                                put(mem, a, word);
                            }
                        } else {
                            put(mem, addr, word);
                        }
                        changed = true;
                    }
                    // Ready.
                    self.dout = true;
                    State::Idle
                }
            }
        };
        changed
    }
}

fn word(mem: &[u8], addr: u8) -> u16 {
    let i = addr as usize * 2;
    u16::from_be_bytes([mem[i], mem[i + 1]])
}

fn put(mem: &mut [u8], addr: u8, w: u16) {
    let i = addr as usize * 2;
    mem[i..i + 2].copy_from_slice(&w.to_be_bytes());
}

#[cfg(test)]
// Command literals are grouped as opcode_address_padding, as the datasheet writes them.
#[allow(clippy::unusual_byte_groupings)]
mod tests {
    use super::*;

    /// Clock one bit in (and return DO after the edge).
    fn bit(e: &mut Eeprom, mem: &mut [u8], b: bool) -> bool {
        let di = (b as u8) << 1;
        e.write(0x80 | di, mem);
        e.write(0xC0 | di, mem);
        e.dout
    }

    fn command(e: &mut Eeprom, mem: &mut [u8], bits: u16) {
        e.write(0x00, mem);
        e.write(0x80, mem);
        bit(e, mem, true);
        for i in (0..10).rev() {
            bit(e, mem, bits >> i & 1 != 0);
        }
    }

    #[test]
    fn write_needs_ewen_and_reads_back() {
        let mut mem = vec![0xFFu8; 256];
        let mut e = Eeprom::default();
        // WRITE without EWEN does nothing.
        command(&mut e, &mut mem, 0b01_0000101_0);
        for i in (0..16).rev() {
            bit(&mut e, &mut mem, 0x1234u16 >> i & 1 != 0);
        }
        assert_eq!(&mem[10..12], &[0xFF, 0xFF]);
        command(&mut e, &mut mem, 0b0011_000000);
        command(&mut e, &mut mem, 0b01_0000101_0);
        for i in (0..16).rev() {
            bit(&mut e, &mut mem, 0xBEEFu16 >> i & 1 != 0);
        }
        assert_eq!(&mem[10..12], &[0xBE, 0xEF]);
        // READ it back.
        command(&mut e, &mut mem, 0b10_0000101_0);
        let mut w = 0u16;
        for _ in 0..16 {
            w = w << 1 | bit(&mut e, &mut mem, false) as u16;
        }
        assert_eq!(w, 0xBEEF);
    }

    #[test]
    fn eral_and_wral() {
        let mut mem = vec![0u8; 256];
        let mut e = Eeprom::default();
        command(&mut e, &mut mem, 0b0011_000000);
        command(&mut e, &mut mem, 0b0010_000000);
        assert!(mem.iter().all(|&b| b == 0xFF));
        command(&mut e, &mut mem, 0b0001_000000);
        for i in (0..16).rev() {
            bit(&mut e, &mut mem, 0x0102u16 >> i & 1 != 0);
        }
        assert_eq!(&mem[..4], &[1, 2, 1, 2]);
    }
}
