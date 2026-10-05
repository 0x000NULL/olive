//! The APU (Pan Docs "Audio", "Audio Registers", "Audio Details", "Obscure behavior").
//!
//! - Four channels ([`channels`]) stepped in dots, a frame sequencer clocked by the DIV-APU
//!   event (system-counter bit 12 falling, bit 13 in double speed; the bus calls
//!   [`Apu::frame_seq`]).
//! - Power: NR52 bit 7. Powering off clears every register except wave RAM; on a DMG the
//!   length counters survive and stay writable while off, on a CGB they are cleared.
//! - Output: each channel's DAC maps 0-15 to an analog level (0 when the DAC is off), NR51
//!   pans, NR50 scales, a high-pass filter removes the DC offset as the hardware capacitor does,
//!   and the result is box-filtered to 48 kHz stereo.

pub mod channels;

use channels::{Noise, Square, Wave};

#[cfg(feature = "savestate")]
use serde::{Deserialize, Serialize};

/// Output sample rate.
pub const SAMPLE_RATE: u32 = 48_000;
const CLOCK: u64 = 4_194_304;

#[derive(Debug, Clone)]
#[cfg_attr(feature = "savestate", derive(Serialize, Deserialize))]
pub struct Apu {
    pub on: bool,
    /// The machine is a CGB (power-off and wave-RAM rules differ).
    cgb: bool,
    pub ch1: Square,
    pub ch2: Square,
    pub ch3: Wave,
    pub ch4: Noise,
    pub nr50: u8,
    pub nr51: u8,
    /// The frame-sequencer step processed next (0-7).
    fs_step: u8,
    /// Dots since the last 1 MHz edge (0-3).
    phase: u32,
    /// Powered on while the DIV-APU bit was high: the first frame-sequencer event is skipped
    /// (SameSuite apu/div_write_trigger_10).
    skip_fs: bool,
    // Output: box filter and high-pass filter state.
    acc: u64,
    sum: [f32; 2],
    weight: u32,
    cap: [f32; 2],
    hpf_charge: f32,
    #[cfg_attr(feature = "savestate", serde(skip))]
    pub samples: Vec<[i16; 2]>,
}

impl Default for Apu {
    fn default() -> Self {
        Apu::new(false)
    }
}

impl Apu {
    pub fn new(cgb: bool) -> Apu {
        // The capacitor's charge factor per 4.194304 MHz clock (Pan Docs), per output sample.
        let per_clock: f64 = if cgb { 0.998943 } else { 0.999958 };
        Apu {
            on: false,
            cgb,
            ch1: Square::new(true),
            ch2: Square::new(false),
            ch3: Wave::new(),
            ch4: Noise::new(),
            nr50: 0,
            nr51: 0,
            fs_step: 0,
            phase: 0,
            skip_fs: false,
            acc: 0,
            sum: [0.0; 2],
            weight: 0,
            cap: [0.0; 2],
            hpf_charge: per_clock.powf(CLOCK as f64 / SAMPLE_RATE as f64) as f32,
            samples: Vec::new(),
        }
    }

    /// The frame sequencer's next step clocks the length counters.
    fn length_next(&self) -> bool {
        self.fs_step & 1 == 0
    }

    pub fn read(&self, addr: u16) -> u8 {
        if (0xFF30..=0xFF3F).contains(&addr) {
            return self.read_wave(addr);
        }
        match addr {
            0xFF10 => self.ch1.sweep.as_ref().map_or(0xFF, |s| s.read()),
            0xFF11 => self.ch1.duty << 6 | 0x3F,
            0xFF12 => self.ch1.env.read(),
            0xFF14 => 0xBF | (self.ch1.length.enabled as u8) << 6,
            0xFF16 => self.ch2.duty << 6 | 0x3F,
            0xFF17 => self.ch2.env.read(),
            0xFF19 => 0xBF | (self.ch2.length.enabled as u8) << 6,
            0xFF1A => 0x7F | (self.ch3.dac as u8) << 7,
            0xFF1C => 0x9F | self.ch3.level << 5,
            0xFF1E => 0xBF | (self.ch3.length.enabled as u8) << 6,
            0xFF21 => self.ch4.env.read(),
            0xFF22 => self.ch4.read_nr43(),
            0xFF23 => 0xBF | (self.ch4.length.enabled as u8) << 6,
            0xFF24 => self.nr50,
            0xFF25 => self.nr51,
            0xFF26 => {
                0x70 | (self.on as u8) << 7
                    | self.ch1.on as u8
                    | (self.ch2.on as u8) << 1
                    | (self.ch3.on as u8) << 2
                    | (self.ch4.on as u8) << 3
            }
            _ => 0xFF,
        }
    }

    /// Wave RAM. While channel 3 plays, the CPU sees the byte the channel is reading: on a DMG
    /// only in the same M-cycle as the channel's read (otherwise 0xFF), on a CGB always.
    fn read_wave(&self, addr: u16) -> u8 {
        let w = &self.ch3;
        if w.on {
            if self.cgb || w.since_read < 2 { w.ram[w.current_byte()] } else { 0xFF }
        } else {
            w.ram[(addr - 0xFF30) as usize]
        }
    }

    fn write_wave(&mut self, addr: u16, v: u8) {
        let cgb = self.cgb;
        let w = &mut self.ch3;
        if w.on {
            if cgb || w.since_read < 2 {
                let i = w.current_byte();
                w.ram[i] = v;
            }
        } else {
            w.ram[(addr - 0xFF30) as usize] = v;
        }
    }

    /// NR52 written while the DIV-APU bit of the system counter is `div_bit_high`.
    pub fn write_nr52(&mut self, v: u8, div_bit_high: bool) {
        let was = self.on;
        self.write(0xFF26, v);
        if !was && self.on {
            self.skip_fs = div_bit_high;
        }
    }

    pub fn write(&mut self, addr: u16, v: u8) {
        if (0xFF30..=0xFF3F).contains(&addr) {
            self.write_wave(addr, v);
            return;
        }
        if addr == 0xFF26 {
            self.write_power(v & 0x80 != 0);
            return;
        }
        if !self.on {
            // DMG: the length counters stay writable while powered off.
            if !self.cgb {
                match addr {
                    0xFF11 => self.ch1.length.load(v & 0x3F),
                    0xFF16 => self.ch2.length.load(v & 0x3F),
                    0xFF1B => self.ch3.length.load(v),
                    0xFF20 => self.ch4.length.load(v & 0x3F),
                    _ => {}
                }
            }
            return;
        }
        let length_next = self.length_next();
        match addr {
            0xFF10 => {
                if let Some(s) = self.ch1.sweep.as_mut()
                    && !s.write(v)
                {
                    self.ch1.on = false;
                }
            }
            0xFF11 => {
                self.ch1.duty = v >> 6;
                self.ch1.length.load(v & 0x3F);
            }
            0xFF12 => {
                self.ch1.env.write(v);
                if !self.ch1.env.dac_on() {
                    self.ch1.on = false;
                }
            }
            0xFF13 => self.ch1.freq = (self.ch1.freq & 0x700) | v as u16,
            0xFF14 => {
                self.ch1.freq = (self.ch1.freq & 0xFF) | ((v as u16 & 7) << 8);
                let trigger = v & 0x80 != 0;
                if self.ch1.length.write_nrx4(v & 0x40 != 0, trigger, length_next) {
                    self.ch1.on = false;
                }
                if trigger {
                    self.ch1.trigger();
                }
            }
            0xFF16 => {
                self.ch2.duty = v >> 6;
                self.ch2.length.load(v & 0x3F);
            }
            0xFF17 => {
                self.ch2.env.write(v);
                if !self.ch2.env.dac_on() {
                    self.ch2.on = false;
                }
            }
            0xFF18 => self.ch2.freq = (self.ch2.freq & 0x700) | v as u16,
            0xFF19 => {
                self.ch2.freq = (self.ch2.freq & 0xFF) | ((v as u16 & 7) << 8);
                let trigger = v & 0x80 != 0;
                if self.ch2.length.write_nrx4(v & 0x40 != 0, trigger, length_next) {
                    self.ch2.on = false;
                }
                if trigger {
                    self.ch2.trigger();
                }
            }
            0xFF1A => {
                self.ch3.dac = v & 0x80 != 0;
                if !self.ch3.dac {
                    self.ch3.on = false;
                }
            }
            0xFF1B => self.ch3.length.load(v),
            0xFF1C => self.ch3.level = (v >> 5) & 3,
            0xFF1D => self.ch3.freq = (self.ch3.freq & 0x700) | v as u16,
            0xFF1E => {
                self.ch3.freq = (self.ch3.freq & 0xFF) | ((v as u16 & 7) << 8);
                let trigger = v & 0x80 != 0;
                if self.ch3.length.write_nrx4(v & 0x40 != 0, trigger, length_next) {
                    self.ch3.on = false;
                }
                if trigger {
                    self.ch3.trigger(!self.cgb);
                }
            }
            0xFF20 => self.ch4.length.load(v & 0x3F),
            0xFF21 => {
                self.ch4.env.write(v);
                if !self.ch4.env.dac_on() {
                    self.ch4.on = false;
                }
            }
            0xFF22 => self.ch4.write_nr43(v),
            0xFF23 => {
                let trigger = v & 0x80 != 0;
                if self.ch4.length.write_nrx4(v & 0x40 != 0, trigger, length_next) {
                    self.ch4.on = false;
                }
                if trigger {
                    self.ch4.trigger();
                }
            }
            0xFF24 => self.nr50 = v,
            0xFF25 => self.nr51 = v,
            _ => {}
        }
    }

    fn write_power(&mut self, on: bool) {
        if self.on && !on {
            // Everything but wave RAM clears; DMG keeps the length counters.
            let lens = [self.ch1.length.counter, self.ch2.length.counter, self.ch3.length.counter, self.ch4.length.counter];
            self.ch1.power_off();
            self.ch2.power_off();
            self.ch3.power_off();
            self.ch4.power_off();
            self.nr50 = 0;
            self.nr51 = 0;
            if self.cgb {
                self.ch1.length.counter = 0;
                self.ch2.length.counter = 0;
                self.ch3.length.counter = 0;
                self.ch4.length.counter = 0;
            } else {
                self.ch1.length.counter = lens[0];
                self.ch2.length.counter = lens[1];
                self.ch3.length.counter = lens[2];
                self.ch4.length.counter = lens[3];
            }
        } else if !self.on && on {
            // The frame sequencer restarts (the next step is 0) and the square channels start
            // at duty step 0, however the APU came to be off.
            self.fs_step = 0;
            self.ch1.reset_duty();
            self.ch2.reset_duty();
        }
        self.on = on;
    }

    /// The boot chime leaves channel 1 enabled (NR52 reads 0xF1) with its envelope decayed to 0.
    pub fn boot_channel1_on(&mut self) {
        self.ch1.on = true;
        self.ch1.env.volume = 0;
    }

    /// DIV-APU: one frame-sequencer step (512 Hz).
    pub fn frame_seq(&mut self) {
        if !self.on {
            return;
        }
        if self.skip_fs {
            self.skip_fs = false;
            return;
        }
        let step = self.fs_step;
        if step & 1 == 0 {
            if self.ch1.length.clock() {
                self.ch1.on = false;
            }
            if self.ch2.length.clock() {
                self.ch2.on = false;
            }
            if self.ch3.length.clock() {
                self.ch3.on = false;
            }
            if self.ch4.length.clock() {
                self.ch4.on = false;
            }
        }
        if step == 2 || step == 6 {
            self.ch1.clock_sweep();
        }
        if step == 7 {
            self.ch1.env.clock();
            self.ch2.env.clock();
            self.ch4.env.clock();
        }
        self.fs_step = (step + 1) & 7;
    }

    /// PCM12 / PCM34 (CGB): the channels' digital outputs.
    pub fn pcm12(&self) -> u8 {
        self.ch2.output() << 4 | self.ch1.output()
    }

    pub fn pcm34(&self) -> u8 {
        self.ch4.output() << 4 | self.ch3.output()
    }

    /// Advance `dots` at 4.194304 MHz.
    pub fn advance(&mut self, dots: u32) {
        // 1 MHz edges of the master clock crossed by these dots.
        let phase = self.phase + dots;
        let ticks = phase / 4;
        self.phase = phase % 4;
        if self.on {
            self.ch1.step(ticks);
            self.ch2.step(ticks);
            self.ch3.step(dots);
            self.ch4.step(dots);
        } else {
            self.ch3.step(0);
        }
        let mix = self.mix();
        self.sum[0] += mix[0] * dots as f32;
        self.sum[1] += mix[1] * dots as f32;
        self.weight += dots;
        self.acc += dots as u64 * SAMPLE_RATE as u64;
        while self.acc >= CLOCK {
            self.acc -= CLOCK;
            self.emit();
        }
    }

    /// The analog mix, -1.0..1.0 per side before the high-pass filter.
    fn mix(&self) -> [f32; 2] {
        if !self.on {
            return [0.0; 2];
        }
        let dac = |on: bool, d: u8| if on { 1.0 - d as f32 / 7.5 } else { 0.0 };
        let out = [
            dac(self.ch1.env.dac_on(), self.ch1.output()),
            dac(self.ch2.env.dac_on(), self.ch2.output()),
            dac(self.ch3.dac, self.ch3.output()),
            dac(self.ch4.env.dac_on(), self.ch4.output()),
        ];
        let mut lr = [0.0f32; 2];
        for (i, v) in out.iter().enumerate() {
            if self.nr51 & (1 << (i + 4)) != 0 {
                lr[0] += v;
            }
            if self.nr51 & (1 << i) != 0 {
                lr[1] += v;
            }
        }
        let vol_l = ((self.nr50 >> 4) & 7) as f32 + 1.0;
        let vol_r = (self.nr50 & 7) as f32 + 1.0;
        [lr[0] / 4.0 * vol_l / 8.0, lr[1] / 4.0 * vol_r / 8.0]
    }

    fn emit(&mut self) {
        let w = self.weight.max(1) as f32;
        let mut s = [0i16; 2];
        for (i, out) in s.iter_mut().enumerate() {
            let input = self.sum[i] / w;
            let filtered = input - self.cap[i];
            self.cap[i] = input - filtered * self.hpf_charge;
            *out = (filtered * 0.5 * 32767.0).clamp(-32768.0, 32767.0) as i16;
        }
        self.sum = [0.0; 2];
        self.weight = 0;
        self.samples.push(s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn makes_48k_samples() {
        let mut a = Apu::new(false);
        for _ in 0..(CLOCK / 4) {
            a.advance(4);
        }
        assert_eq!(a.samples.len(), 48_000);
    }

    #[test]
    fn square_wave_is_audible_and_centred() {
        let mut a = Apu::new(false);
        a.write(0xFF26, 0x80);
        a.write(0xFF24, 0x77);
        a.write(0xFF25, 0xFF);
        a.write(0xFF16, 0x80); // 50%
        a.write(0xFF17, 0xF0); // volume 15
        a.write(0xFF18, 0x00);
        a.write(0xFF19, 0x87); // 1 kHz-ish, trigger
        for _ in 0..(CLOCK / 4 / 10) {
            a.advance(4);
        }
        let s = &a.samples[2400..];
        let max = s.iter().map(|x| x[0]).max().unwrap();
        let min = s.iter().map(|x| x[0]).min().unwrap();
        assert!(max > 4000 && min < -4000, "{min}..{max}");
        let mean: f64 = s.iter().map(|x| x[0] as f64).sum::<f64>() / s.len() as f64;
        assert!(mean.abs() < 500.0, "high-pass filter centres it: {mean}");
    }

    /// Zero crossings per second of the left channel / 2.
    fn pitch(samples: &[[i16; 2]]) -> f64 {
        let crossings = samples.windows(2).filter(|w| (w[0][0] < 0) != (w[1][0] < 0)).count();
        crossings as f64 / 2.0 / (samples.len() as f64 / SAMPLE_RATE as f64)
    }

    #[test]
    fn channels_play_at_the_right_pitch() {
        // Square f = 1750: 131072 / (2048 - 1750) = 439.8 Hz. Wave f = 1750 with a one-cycle
        // square wave in RAM: 65536 / (2048 - 1750) = 219.9 Hz.
        let mut a = Apu::new(false);
        a.write(0xFF26, 0x80);
        a.write(0xFF24, 0x77);
        a.write(0xFF25, 0x22);
        a.write(0xFF16, 0x80);
        a.write(0xFF17, 0xF0);
        a.write(0xFF18, (1750 & 0xFF) as u8);
        a.write(0xFF19, 0x80 | (1750 >> 8) as u8);
        for _ in 0..(CLOCK / 4) {
            a.advance(4);
        }
        let p = pitch(&a.samples[4800..]);
        assert!((p - 439.8).abs() < 2.0, "square {p} Hz");

        let mut a = Apu::new(false);
        a.write(0xFF26, 0x80);
        a.write(0xFF24, 0x77);
        a.write(0xFF25, 0x44);
        for i in 0..16 {
            a.write(0xFF30 + i, if i < 8 { 0xFF } else { 0x00 });
        }
        a.write(0xFF1A, 0x80);
        a.write(0xFF1C, 0x20);
        a.write(0xFF1D, (1750 & 0xFF) as u8);
        a.write(0xFF1E, 0x80 | (1750 >> 8) as u8);
        for _ in 0..(CLOCK / 4) {
            a.advance(4);
        }
        let p = pitch(&a.samples[4800..]);
        assert!((p - 219.9).abs() < 2.0, "wave {p} Hz");
    }

    /// SameSuite apu/channel_2_delay: PCM12 read (n + 2) M-cycles after the trigger write.
    #[test]
    fn square_first_step_delay() {
        for (freq_lo, want) in [(0xFFu8, [0u8, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0]), (0xFE, [0, 0, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80])] {
            let mut got = [0u8; 8];
            for (n, g) in got.iter_mut().enumerate() {
                let mut a = Apu::new(true);
                a.write(0xFF26, 0x00);
                a.write(0xFF26, 0x80);
                a.write(0xFF18, freq_lo);
                a.write(0xFF16, 0xC0);
                a.write(0xFF17, 0x80);
                a.write(0xFF19, 0x87);
                for _ in 0..n + 2 {
                    a.advance(4);
                }
                *g = a.pcm12();
            }
            assert_eq!(got, want, "NR23 {freq_lo:02X}");
        }
    }

    #[test]
    fn power_off_keeps_dmg_length_counters_only() {
        for cgb in [false, true] {
            let mut a = Apu::new(cgb);
            a.write(0xFF26, 0x80);
            a.write(0xFF11, 0x3F); // length 1
            a.write(0xFF26, 0x00);
            assert_eq!(a.read(0xFF11), 0x3F, "registers read as cleared");
            assert_eq!(a.ch1.length.counter, if cgb { 0 } else { 1 });
        }
    }
}
