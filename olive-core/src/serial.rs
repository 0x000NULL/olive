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
    /// M-cycles left in the current transfer (0 = idle).
    left: u32,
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
            // 8192 Hz: 128 M-cycles per bit; the CGB fast clock (bit 1) is 32x faster.
            let per_bit = if cgb && v & 0x02 != 0 { 4 } else { 128 };
            self.left = per_bit * 8;
            self.out.push(self.sb);
        } else {
            self.left = 0;
        }
    }

    /// One M-cycle. Sets IF bit 3 when a transfer ends.
    pub fn tick(&mut self, iflag: &mut u8) {
        if self.left > 0 {
            self.left -= 1;
            if self.left == 0 {
                self.sb = 0xFF;
                self.sc &= 0x7F;
                *iflag |= 0x08;
            }
        }
    }
}
