//! MBC3 real-time clock (Pan Docs "MBC3", plus the counter-overflow behaviour rtc3test checks).
//!
//! The clock counts emulated time (one tick per 4194304 dots at single speed: it runs off its own
//! 32768 Hz crystal, so CGB double speed does not change it). The front end tells it the host's
//! time with [`Rtc::sync_host`]; the elapsed host time since the save was written is added, so
//! "the cartridge clock follows the device".
//!
//! Saved after the SRAM as the 48-byte footer used by VBA-M and BGB: current s m h dl dh,
//! latched s m h dl dh (each a little-endian u32), then the Unix time as a little-endian u64.

#[cfg(feature = "savestate")]
use serde::{Deserialize, Serialize};

pub const DOTS_PER_SECOND: u32 = 4_194_304;
pub const FOOTER_LEN: usize = 48;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "savestate", derive(Serialize, Deserialize))]
pub struct Rtc {
    pub secs: u8,
    pub mins: u8,
    pub hours: u8,
    /// 9-bit day counter.
    pub days: u16,
    pub halt: bool,
    pub carry: bool,
    /// Latched copy: s m h dl dh.
    pub latched: [u8; 5],
    latch_armed: bool,
    /// Dots towards the next second.
    sub: u32,
    /// Host Unix time the registers correspond to, if known.
    pub host_time: Option<i64>,
    /// Emulated seconds since `host_time` was set.
    emulated_secs: i64,
}

impl Rtc {
    fn regs(&self) -> [u8; 5] {
        [
            self.secs,
            self.mins,
            self.hours,
            self.days as u8,
            (self.days >> 8) as u8 & 1 | (self.halt as u8) << 6 | (self.carry as u8) << 7,
        ]
    }

    /// Read a latched register (selector 0x08-0x0C). Unused bits read as 0 (rtc3test "Valid
    /// bits").
    pub fn read(&self, sel: u8) -> u8 {
        let l = self.latched;
        match sel {
            0x08 => l[0] & 0x3F,
            0x09 => l[1] & 0x3F,
            0x0A => l[2] & 0x1F,
            0x0B => l[3],
            _ => l[4] & 0xC1,
        }
    }

    pub fn write(&mut self, sel: u8, v: u8) {
        match sel {
            0x08 => {
                self.secs = v & 0x3F;
                // Writing the seconds resets the sub-second prescaler.
                self.sub = 0;
            }
            0x09 => self.mins = v & 0x3F,
            0x0A => self.hours = v & 0x1F,
            0x0B => self.days = (self.days & 0x100) | v as u16,
            _ => {
                self.days = (self.days & 0xFF) | ((v as u16 & 1) << 8);
                self.halt = v & 0x40 != 0;
                self.carry = v & 0x80 != 0;
            }
        }
        // Writes go to the live registers and show in the latch at once on hardware too.
        self.latched = self.regs();
    }

    /// 0x6000-0x7FFF: writing 0 then 1 copies the clock into the latch.
    pub fn latch_write(&mut self, v: u8) {
        if self.latch_armed && v == 1 {
            self.latched = self.regs();
        }
        self.latch_armed = v == 0;
    }

    /// Advance by `dots` of emulated time.
    pub fn advance(&mut self, dots: u32) {
        if self.halt {
            return;
        }
        self.sub += dots;
        while self.sub >= DOTS_PER_SECOND {
            self.sub -= DOTS_PER_SECOND;
            self.tick_second();
            self.emulated_secs += 1;
        }
    }

    /// One second. The counters are 6/6/5/9 bits wide and wrap at those widths; only the
    /// in-range rollover (59, 59, 23, 511) carries to the next.
    fn tick_second(&mut self) {
        self.secs = (self.secs + 1) & 0x3F;
        if self.secs != 60 {
            return;
        }
        self.secs = 0;
        self.mins = (self.mins + 1) & 0x3F;
        if self.mins != 60 {
            return;
        }
        self.mins = 0;
        self.hours = (self.hours + 1) & 0x1F;
        if self.hours != 24 {
            return;
        }
        self.hours = 0;
        self.days += 1;
        if self.days > 0x1FF {
            self.days = 0;
            self.carry = true;
        }
    }

    /// Advance by whole seconds (host catch-up), fast for long gaps.
    pub fn advance_secs(&mut self, mut n: i64) {
        if self.halt || n <= 0 {
            return;
        }
        // Walk to the next in-range minute boundary one second at a time, then jump.
        while n > 0 && !(self.secs == 0 && self.mins < 60 && self.hours < 24) {
            self.tick_second();
            n -= 1;
        }
        // Whole days in one step when the registers are in range.
        if self.mins < 60 && self.hours < 24 {
            let days = n / 86_400;
            if days > 0 {
                let d = self.days as i64 + days;
                if d > 0x1FF {
                    self.carry = true;
                }
                self.days = (d % 0x200) as u16;
                n -= days * 86_400;
            }
        }
        for _ in 0..n {
            self.tick_second();
        }
    }

    /// The host's local Unix time. The first call after loading a save adds the time that
    /// passed since the save was written; later calls only record the reference point.
    pub fn sync_host(&mut self, now: i64) {
        if let Some(then) = self.host_time {
            let elapsed = now - (then + self.emulated_secs);
            if elapsed > 0 {
                self.advance_secs(elapsed);
            }
        }
        self.host_time = Some(now);
        self.emulated_secs = 0;
    }

    /// Host time the registers correspond to now (for the save footer).
    pub fn now_host(&self) -> i64 {
        self.host_time.map(|t| t + self.emulated_secs).unwrap_or(0)
    }

    pub fn footer(&self) -> [u8; FOOTER_LEN] {
        let mut out = [0u8; FOOTER_LEN];
        for (i, v) in self.regs().iter().chain(self.latched.iter()).enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&(*v as u32).to_le_bytes());
        }
        out[40..48].copy_from_slice(&(self.now_host() as u64).to_le_bytes());
        out
    }

    /// Accept the 48-byte footer, or the older 44-byte one with a 32-bit time.
    pub fn load_footer(&mut self, f: &[u8]) -> bool {
        if f.len() != 48 && f.len() != 44 {
            return false;
        }
        let r = |i: usize| u32::from_le_bytes(f[i * 4..i * 4 + 4].try_into().unwrap()) as u8;
        self.secs = r(0) & 0x3F;
        self.mins = r(1) & 0x3F;
        self.hours = r(2) & 0x1F;
        let dh = r(4);
        self.days = r(3) as u16 | ((dh as u16 & 1) << 8);
        self.halt = dh & 0x40 != 0;
        self.carry = dh & 0x80 != 0;
        for (i, l) in self.latched.iter_mut().enumerate() {
            *l = r(5 + i);
        }
        let t = if f.len() == 48 { u64::from_le_bytes(f[40..48].try_into().unwrap()) as i64 } else { u32::from_le_bytes(f[40..44].try_into().unwrap()) as i64 };
        self.host_time = if t > 0 { Some(t) } else { None };
        self.emulated_secs = 0;
        self.sub = 0;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seconds_roll_into_minutes_hours_days_and_carry() {
        let mut r = Rtc { secs: 59, mins: 59, hours: 23, days: 0x1FF, ..Default::default() };
        r.advance(DOTS_PER_SECOND);
        assert_eq!((r.secs, r.mins, r.hours, r.days, r.carry), (0, 0, 0, 0, true));
    }

    #[test]
    fn out_of_range_values_wrap_at_bit_width_without_carry() {
        let mut r = Rtc { secs: 63, ..Default::default() };
        r.advance(DOTS_PER_SECOND);
        assert_eq!((r.secs, r.mins), (0, 0));
    }

    #[test]
    fn halt_stops_the_clock_and_latch_needs_0_then_1() {
        let mut r = Rtc::default();
        r.write(0x0C, 0x40);
        r.advance(DOTS_PER_SECOND * 3);
        assert_eq!(r.secs, 0);
        r.write(0x0C, 0);
        r.advance(DOTS_PER_SECOND * 2);
        r.latch_write(1);
        assert_eq!(r.read(0x08) & 0x3F, 0, "latch without a preceding 0 does nothing");
        r.latch_write(0);
        r.latch_write(1);
        assert_eq!(r.read(0x08) & 0x3F, 2);
    }

    #[test]
    fn host_catch_up_and_footer_round_trip() {
        let mut r = Rtc::default();
        r.sync_host(1_000_000);
        r.advance(DOTS_PER_SECOND * 10);
        let f = r.footer();
        let mut s = Rtc::default();
        assert!(s.load_footer(&f));
        assert_eq!(s.secs, 10);
        // Reopened 2 days, 1 hour and 5 seconds of host time after the save.
        s.sync_host(1_000_010 + 2 * 86_400 + 3600 + 5);
        assert_eq!((s.days, s.hours, s.mins, s.secs), (2, 1, 0, 15));
    }
}
