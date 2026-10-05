//! APU. M0 placeholder: the register file with Pan Docs read masks and NR52 power, and silence
//! at the output rate. The channels arrive in M5.

#[cfg(feature = "savestate")]
use serde::{Deserialize, Serialize};

/// Output sample rate.
pub const SAMPLE_RATE: u32 = 48_000;

/// OR masks for reads of FF10-FF3F (write-only bits read as 1).
const READ_MASK: [u8; 0x30] = [
    0x80, 0x3F, 0x00, 0xFF, 0xBF, // NR10-NR14
    0xFF, 0x3F, 0x00, 0xFF, 0xBF, // --, NR21-NR24
    0x7F, 0xFF, 0x9F, 0xFF, 0xBF, // NR30-NR34
    0xFF, 0xFF, 0x00, 0x00, 0xBF, // --, NR41-NR44
    0x00, 0x00, 0x70, // NR50-NR52
    0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, // FF27-FF2F
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, // wave RAM
];

#[derive(Debug, Clone)]
#[cfg_attr(feature = "savestate", derive(Serialize, Deserialize))]
pub struct Apu {
    pub regs: Vec<u8>,
    pub on: bool,
    /// NR52 bits 0-3: channels running.
    pub ch_on: u8,
    /// Dots toward the next output sample, in units of SAMPLE_RATE.
    acc: u64,
    #[cfg_attr(feature = "savestate", serde(skip))]
    pub samples: Vec<[i16; 2]>,
}

impl Default for Apu {
    fn default() -> Self {
        Apu { regs: vec![0; 0x30], on: false, ch_on: 0, acc: 0, samples: Vec::new() }
    }
}

impl Apu {
    pub fn read(&self, addr: u16) -> u8 {
        let i = (addr - 0xFF10) as usize;
        if addr == 0xFF26 {
            return 0x70 | (self.on as u8) << 7 | self.ch_on;
        }
        self.regs[i] | READ_MASK[i]
    }

    pub fn write(&mut self, addr: u16, v: u8) {
        let i = (addr - 0xFF10) as usize;
        if addr == 0xFF26 {
            self.on = v & 0x80 != 0;
            if !self.on {
                self.regs[..0x16].fill(0);
                self.ch_on = 0;
            }
            return;
        }
        if !self.on && addr < 0xFF30 {
            return;
        }
        self.regs[i] = v;
    }

    /// The boot chime leaves channel 1 enabled (NR52 reads 0xF1).
    pub fn boot_channel1_on(&mut self) {
        self.ch_on |= 1;
    }

    /// Frame-sequencer clock (DIV-APU falling edge).
    pub fn frame_seq(&mut self) {}

    /// Advance `dots` at 4.194304 MHz.
    pub fn advance(&mut self, dots: u32) {
        self.acc += dots as u64 * SAMPLE_RATE as u64;
        while self.acc >= 4_194_304 {
            self.acc -= 4_194_304;
            self.samples.push([0, 0]);
        }
    }
}
