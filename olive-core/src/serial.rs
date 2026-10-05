//! Serial port (Pan Docs "Serial Data Transfer"). Nothing is plugged in: an internal-clock
//! transfer shifts in 1s, and the byte sent is appended to [`Serial::out`] so test ROMs that
//! print over serial can be read headless.

#[cfg(feature = "savestate")]
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default)]
#[cfg_attr(feature = "savestate", derive(Serialize, Deserialize))]
pub struct Serial {
    pub sb: u8,
    pub sc: u8,
    /// Bits left in the current transfer (0 = idle).
    left: u8,
    /// CGB fast clock (SC bit 1).
    fast: bool,
    /// Bytes sent so far.
    #[cfg_attr(feature = "savestate", serde(skip))]
    pub out: Vec<u8>,
}

impl Serial {
    pub fn read_sc(&self, cgb: bool) -> u8 {
        if cgb { self.sc | 0x7C } else { self.sc | 0x7E }
    }

    pub fn write_sc(&mut self, v: u8, cgb: bool) {
        self.sc = v & if cgb { 0x83 } else { 0x81 };
        if v & 0x81 == 0x81 {
            self.left = 8;
            self.fast = cgb && v & 0x02 != 0;
            self.out.push(self.sb);
        } else {
            self.left = 0;
        }
    }

    /// One M-cycle, given the system counter before and after it. The internal clock is a
    /// falling edge of counter bit 8 (8192 Hz), or bit 3 with the CGB fast clock (262144 Hz), so
    /// it stays aligned with DIV. Sets IF bit 3 when a transfer ends.
    pub fn tick(&mut self, old: u16, new: u16, iflag: &mut u8) {
        let bit = if self.fast { 1 << 3 } else { 1 << 8 };
        if self.left > 0 && old & bit != 0 && new & bit == 0 {
            self.left -= 1;
            if self.left == 0 {
                self.sb = 0xFF;
                self.sc &= 0x7F;
                *iflag |= 0x08;
            }
        }
    }
}
