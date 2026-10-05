//! The four sound channels (Pan Docs "Audio Registers", "Audio Details"; the channel structure
//! follows Strawberry's GBA PSG, retimed to the Game Boy's 4.194304 MHz clock).
//!
//! Every channel keeps a down-counting frequency timer in dots (4.194304 MHz, unaffected by CGB
//! double speed): square `(2048 - f) * 4`, wave `(2048 - f) * 2`, noise `divisor << shift`.
//! Length (256 Hz), sweep (128 Hz) and envelope (64 Hz) are clocked by the frame sequencer.

#[cfg(feature = "savestate")]
use serde::{Deserialize, Serialize};

// ------------------------------------------------------------------ length counter

#[derive(Debug, Clone, Default)]
#[cfg_attr(feature = "savestate", derive(Serialize, Deserialize))]
pub struct Length {
    pub counter: u16,
    pub enabled: bool,
    /// 64 for channels 1, 2 and 4; 256 for channel 3.
    max: u16,
}

impl Length {
    pub fn new(max: u16) -> Length {
        Length { counter: 0, enabled: false, max }
    }

    /// The length field: the channel plays for `max - n` ticks.
    pub fn load(&mut self, n: u8) {
        self.counter = self.max - n as u16;
    }

    /// 256 Hz tick. True when the counter just expired (the channel stops).
    pub fn clock(&mut self) -> bool {
        if self.enabled && self.counter > 0 {
            self.counter -= 1;
            return self.counter == 0;
        }
        false
    }

    /// NRx4 write. `fs_clocks_length_next` is false when the frame sequencer's next step does
    /// not clock length; then enabling length (and a trigger that reloads it) clocks it once
    /// more at once. Returns true when that extra clock expired the counter.
    pub fn write_nrx4(&mut self, enable: bool, trigger: bool, length_next: bool) -> bool {
        let was = self.enabled;
        self.enabled = enable;
        let mut expired = false;
        if !length_next && !was && enable && self.counter > 0 {
            self.counter -= 1;
            expired = self.counter == 0 && !trigger;
        }
        if trigger && self.counter == 0 {
            self.counter = self.max;
            if enable && !length_next {
                self.counter -= 1;
            }
        }
        expired
    }
}

// ------------------------------------------------------------------ envelope

#[derive(Debug, Clone, Default)]
#[cfg_attr(feature = "savestate", derive(Serialize, Deserialize))]
pub struct Envelope {
    pub initial: u8,
    pub increase: bool,
    pub period: u8,
    pub volume: u8,
    timer: u8,
}

impl Envelope {
    pub fn write(&mut self, v: u8) {
        self.initial = v >> 4;
        self.increase = v & 0x08 != 0;
        self.period = v & 7;
    }

    pub fn read(&self) -> u8 {
        self.initial << 4 | (self.increase as u8) << 3 | self.period
    }

    /// The DAC is powered when NRx2 & 0xF8 is non-zero.
    pub fn dac_on(&self) -> bool {
        self.initial != 0 || self.increase
    }

    pub fn trigger(&mut self) {
        self.volume = self.initial;
        self.timer = if self.period == 0 { 8 } else { self.period };
    }

    /// 64 Hz tick. A period of 0 runs the timer as 8 but never changes the volume.
    pub fn clock(&mut self) {
        if self.timer > 0 {
            self.timer -= 1;
        }
        if self.timer == 0 {
            self.timer = if self.period == 0 { 8 } else { self.period };
            if self.period != 0 {
                if self.increase && self.volume < 15 {
                    self.volume += 1;
                } else if !self.increase && self.volume > 0 {
                    self.volume -= 1;
                }
            }
        }
    }
}

// ------------------------------------------------------------------ sweep (channel 1)

/// What a sweep tick did.
pub enum SweepTick {
    Same,
    Freq(u16),
    /// The frequency overflowed: the channel stops.
    Overflow,
}

#[derive(Debug, Clone, Default)]
#[cfg_attr(feature = "savestate", derive(Serialize, Deserialize))]
pub struct Sweep {
    pub period: u8,
    pub decrease: bool,
    pub shift: u8,
    timer: u8,
    enabled: bool,
    shadow: u16,
    /// A subtraction was calculated since the last trigger: clearing the negate bit then
    /// disables the channel.
    negate_used: bool,
}

impl Sweep {
    /// NR10 write. Returns false when it disables the channel (negate cleared after use).
    pub fn write(&mut self, v: u8) -> bool {
        let was_decrease = self.decrease;
        self.period = (v >> 4) & 7;
        self.decrease = v & 0x08 != 0;
        self.shift = v & 7;
        !(was_decrease && !self.decrease && self.negate_used)
    }

    pub fn read(&self) -> u8 {
        0x80 | self.period << 4 | (self.decrease as u8) << 3 | self.shift
    }

    fn reload(&mut self) {
        self.timer = if self.period == 0 { 8 } else { self.period };
    }

    /// The next frequency; `None` on overflow (> 2047).
    fn calc(&mut self) -> Option<u16> {
        let delta = self.shadow >> self.shift;
        let next = if self.decrease {
            self.negate_used = true;
            self.shadow.wrapping_sub(delta)
        } else {
            self.shadow + delta
        };
        if next > 2047 { None } else { Some(next) }
    }

    /// Trigger. False when the immediate overflow check disables the channel.
    pub fn trigger(&mut self, freq: u16) -> bool {
        self.shadow = freq;
        self.negate_used = false;
        self.reload();
        self.enabled = self.period != 0 || self.shift != 0;
        if self.shift != 0 {
            return self.calc().is_some();
        }
        true
    }

    /// 128 Hz tick.
    pub fn clock(&mut self) -> SweepTick {
        if self.timer > 0 {
            self.timer -= 1;
        }
        if self.timer != 0 {
            return SweepTick::Same;
        }
        self.reload();
        if !self.enabled || self.period == 0 {
            return SweepTick::Same;
        }
        let Some(next) = self.calc() else { return SweepTick::Overflow };
        if self.shift == 0 {
            return SweepTick::Same;
        }
        self.shadow = next;
        // A second overflow check with the new frequency, not written back.
        if self.calc().is_none() {
            return SweepTick::Overflow;
        }
        SweepTick::Freq(next)
    }
}

// ------------------------------------------------------------------ square (channels 1 and 2)

/// Duty patterns (Pan Docs), duty step 0 is bit 7: 12.5%, 25%, 50%, 75%.
const DUTY: [u8; 4] = [0b0000_0001, 0b1000_0001, 0b1000_0111, 0b0111_1110];

#[derive(Debug, Clone)]
#[cfg_attr(feature = "savestate", derive(Serialize, Deserialize))]
pub struct Square {
    pub on: bool,
    pub duty: u8,
    pub freq: u16,
    pub length: Length,
    pub env: Envelope,
    pub sweep: Option<Sweep>,
    timer: u32,
    pos: u8,
    /// The first duty step since the trigger has happened (until then the output is 0).
    started: bool,
}

impl Square {
    pub fn new(sweep: bool) -> Square {
        Square { on: false, duty: 0, freq: 0, length: Length::new(64), env: Envelope::default(), sweep: sweep.then(Sweep::default), timer: 2048, pos: 0, started: false }
    }

    /// The period in 1 MHz ticks (the square channels' clock).
    fn period(&self) -> u32 {
        2048 - self.freq as u32
    }

    pub fn trigger(&mut self) {
        self.on = self.env.dac_on();
        // The first duty step comes one period plus 2 ticks after the trigger
        // (SameSuite apu/channel_2_delay).
        self.timer = self.period() + 2;
        self.started = false;
        self.env.trigger();
        if let Some(s) = self.sweep.as_mut()
            && !s.trigger(self.freq)
        {
            self.on = false;
        }
    }

    /// Advance `ticks` 1 MHz ticks. The square channels count on a fixed 1 MHz grid (every 4 dots
    /// of the master clock), so a trigger part-way through a tick waits for the next edge
    /// (SameSuite apu/channel_2_align, in double speed).
    pub fn step(&mut self, mut ticks: u32) {
        // A channel that is not running holds its duty position (SameSuite apu/channel_2_delay).
        if !self.on {
            return;
        }
        while ticks >= self.timer {
            ticks -= self.timer;
            self.timer = self.period();
            self.pos = (self.pos + 1) & 7;
            self.started = true;
        }
        self.timer -= ticks;
    }

    /// Digital output 0-15.
    pub fn output(&self) -> u8 {
        if self.on && self.started && DUTY[self.duty as usize] >> (7 - self.pos) & 1 != 0 { self.env.volume } else { 0 }
    }

    pub fn clock_sweep(&mut self) {
        if let Some(s) = self.sweep.as_mut() {
            match s.clock() {
                SweepTick::Overflow => self.on = false,
                SweepTick::Freq(f) => self.freq = f,
                SweepTick::Same => {}
            }
        }
    }

    pub fn reset_duty(&mut self) {
        self.pos = 0;
    }

    pub fn power_off(&mut self) {
        self.on = false;
        self.pos = 0;
        self.duty = 0;
        self.freq = 0;
        self.env = Envelope::default();
        if let Some(s) = self.sweep.as_mut() {
            *s = Sweep::default();
        }
        self.length.enabled = false;
    }
}

// ------------------------------------------------------------------ wave (channel 3)

#[derive(Debug, Clone)]
#[cfg_attr(feature = "savestate", derive(Serialize, Deserialize))]
pub struct Wave {
    pub on: bool,
    pub dac: bool,
    pub level: u8,
    pub freq: u16,
    pub length: Length,
    pub ram: [u8; 16],
    timer: u32,
    /// Sample position 0-31.
    pub pos: u8,
    /// The sample buffer (last 4-bit sample read).
    sample: u8,
    /// Dots since the channel last read wave RAM (for CPU access while playing).
    pub since_read: u32,
}

impl Wave {
    pub fn new() -> Wave {
        Wave { on: false, dac: false, level: 0, freq: 0, length: Length::new(256), ram: [0; 16], timer: 4096, pos: 0, sample: 0, since_read: u32::MAX }
    }

    fn period(&self) -> u32 {
        (2048 - self.freq as u32) * 2
    }

    /// Trigger. On a DMG, triggering while the channel is about to read wave RAM corrupts its
    /// first bytes.
    pub fn trigger(&mut self, dmg: bool) {
        if dmg && self.on && self.timer <= 2 {
            let next = (((self.pos + 1) & 31) / 2) as usize;
            if next < 4 {
                self.ram[0] = self.ram[next];
            } else {
                let base = next & !3;
                let block: [u8; 4] = self.ram[base..base + 4].try_into().unwrap();
                self.ram[..4].copy_from_slice(&block);
            }
        }
        self.on = self.dac;
        self.pos = 0;
        // The first sample is read 3 ticks (6 dots) late.
        self.timer = self.period() + 6;
    }

    pub fn step(&mut self, mut dots: u32) {
        self.since_read = self.since_read.saturating_add(dots);
        if !self.on {
            return;
        }
        while dots >= self.timer {
            dots -= self.timer;
            self.timer = self.period();
            self.pos = (self.pos + 1) & 31;
            let byte = self.ram[(self.pos / 2) as usize];
            self.sample = if self.pos & 1 == 0 { byte >> 4 } else { byte & 0x0F };
            self.since_read = dots;
        }
        self.timer -= dots;
    }

    pub fn output(&self) -> u8 {
        if !self.on {
            return 0;
        }
        match self.level {
            0 => 0,
            1 => self.sample,
            2 => self.sample >> 1,
            _ => self.sample >> 2,
        }
    }

    /// The byte the channel is reading now.
    pub fn current_byte(&self) -> usize {
        (self.pos / 2) as usize
    }

    pub fn power_off(&mut self) {
        self.on = false;
        self.dac = false;
        self.level = 0;
        self.freq = 0;
        self.length.enabled = false;
        self.sample = 0;
    }
}

impl Default for Wave {
    fn default() -> Self {
        Wave::new()
    }
}

// ------------------------------------------------------------------ noise (channel 4)

const NOISE_DIVISOR: [u32; 8] = [8, 16, 32, 48, 64, 80, 96, 112];

#[derive(Debug, Clone)]
#[cfg_attr(feature = "savestate", derive(Serialize, Deserialize))]
pub struct Noise {
    pub on: bool,
    pub length: Length,
    pub env: Envelope,
    pub shift: u8,
    pub narrow: bool,
    pub divisor: u8,
    timer: u32,
    lfsr: u16,
}

impl Noise {
    pub fn new() -> Noise {
        Noise { on: false, length: Length::new(64), env: Envelope::default(), shift: 0, narrow: false, divisor: 0, timer: 8, lfsr: 0 }
    }

    fn period(&self) -> u32 {
        NOISE_DIVISOR[self.divisor as usize] << self.shift
    }

    pub fn write_nr43(&mut self, v: u8) {
        self.shift = v >> 4;
        self.narrow = v & 0x08 != 0;
        self.divisor = v & 7;
    }

    pub fn read_nr43(&self) -> u8 {
        self.shift << 4 | (self.narrow as u8) << 3 | self.divisor
    }

    pub fn trigger(&mut self) {
        self.on = self.env.dac_on();
        self.lfsr = 0;
        self.timer = self.period();
        self.env.trigger();
    }

    pub fn step(&mut self, mut dots: u32) {
        while dots >= self.timer {
            dots -= self.timer;
            self.timer = self.period();
            // Shifts 14 and 15 stop the LFSR clock.
            if self.shift < 14 {
                // XNOR of bits 0 and 1 goes into bit 15 (and bit 7 in 7-bit mode).
                let bit = !(self.lfsr ^ (self.lfsr >> 1)) & 1;
                self.lfsr = (self.lfsr & 0x7FFF) | bit << 15;
                if self.narrow {
                    self.lfsr = (self.lfsr & !0x80) | bit << 7;
                }
                self.lfsr >>= 1;
            }
        }
        self.timer -= dots;
    }

    pub fn output(&self) -> u8 {
        if self.on && self.lfsr & 1 != 0 { self.env.volume } else { 0 }
    }

    pub fn power_off(&mut self) {
        self.on = false;
        self.env = Envelope::default();
        self.shift = 0;
        self.narrow = false;
        self.divisor = 0;
        self.length.enabled = false;
    }
}

impl Default for Noise {
    fn default() -> Self {
        Noise::new()
    }
}
