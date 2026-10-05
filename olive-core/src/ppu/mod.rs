//! The PPU (Pan Docs "Rendering", "LCD Status Registers", "LCD Control").
//!
//! Timing runs per dot (4.194304 MHz, unaffected by CGB double speed): 456 dots per line,
//! 154 lines per frame. Mode 2 (OAM scan) is dots 0-79, mode 3 (drawing) follows for a variable
//! length, then mode 0 (H-Blank) to dot 455; lines 144-153 are mode 1 (V-Blank).
//!
//! The picture: DMG games write a shade (0-3, after BGP/OBP) per pixel; Color games and DMG games
//! on a CGB write a BGR555 colour. [`Ppu::color_output`] says which.

mod render;

#[cfg(feature = "savestate")]
use serde::{Deserialize, Serialize};

pub const SCREEN_W: usize = 160;
pub const SCREEN_H: usize = 144;
pub const DOTS_PER_LINE: u32 = 456;
pub const LINES: u8 = 154;
pub const DOTS_PER_FRAME: u32 = DOTS_PER_LINE * LINES as u32;

#[derive(Debug, Clone)]
#[cfg_attr(feature = "savestate", derive(Serialize, Deserialize))]
pub struct Ppu {
    pub vram: Vec<u8>,
    pub vram_bank: u8,
    pub oam: Vec<u8>,
    pub lcdc: u8,
    /// STAT bits 3-6 (interrupt selects).
    pub stat_sel: u8,
    pub scy: u8,
    pub scx: u8,
    /// The line being drawn (0-153).
    pub line: u8,
    /// LY as the CPU reads and compares it (line 153 reads 0 after its first M-cycle).
    pub ly: u8,
    pub lyc: u8,
    pub bgp: u8,
    pub obp0: u8,
    pub obp1: u8,
    pub wy: u8,
    pub wx: u8,
    pub bcps: u8,
    pub ocps: u8,
    pub bg_pal: Vec<u8>,
    pub obj_pal: Vec<u8>,
    /// OPRI bit 0: 1 = DMG-style object priority (by X).
    pub opri: u8,
    pub mode: u8,
    pub dot: u32,
    fifo: render::Fifo,
    /// The 4 dots between LY moving on and the next line starting: LY=LYC reads false.
    lyc_blank: bool,
    /// The latched LY=LYC comparison.
    pub lyc_flag: bool,

    /// Internal window line counter.
    window_line: u8,
    /// WY matched LY at some point this frame.
    wy_hit: bool,
    stat_line: bool,
    /// The first line after the LCD is switched on has no OAM scan (mode 0 for 80 dots).
    first_line: bool,
    /// CGB features enabled (a Color game on a CGB).
    pub cgb: bool,
    /// The machine is a CGB (colour output even for DMG games, through the compatibility palettes).
    pub cgb_hw: bool,
    /// Set when mode 0 starts; the bus runs one H-Blank DMA block on it.
    pub hblank_edge: bool,
    pub frame: u64,
    /// V-Blank started since the flag was last cleared.
    pub frame_done: bool,
    #[cfg_attr(feature = "savestate", serde(skip, default = "blank_fb"))]
    pub fb: Vec<u16>,
}

fn blank_fb() -> Vec<u16> {
    vec![0; SCREEN_W * SCREEN_H]
}

impl Ppu {
    pub fn new(cgb_hw: bool, cgb: bool) -> Ppu {
        Ppu {
            vram: vec![0; 0x4000],
            vram_bank: 0,
            oam: vec![0; 160],
            lcdc: 0,
            stat_sel: 0,
            scy: 0,
            scx: 0,
            line: 0,
            ly: 0,
            lyc: 0,
            bgp: 0,
            obp0: 0,
            obp1: 0,
            wy: 0,
            wx: 0,
            bcps: 0,
            ocps: 0,
            bg_pal: vec![0xFF; 64],
            obj_pal: vec![0; 64],
            opri: if cgb { 0 } else { 1 },
            mode: 0,
            dot: 0,
            fifo: render::Fifo::default(),
            lyc_blank: false,
            lyc_flag: false,

            window_line: 0,
            wy_hit: false,
            stat_line: false,
            first_line: false,
            cgb,
            cgb_hw,
            hblank_edge: false,
            frame: 0,
            frame_done: false,
            fb: blank_fb(),
        }
    }

    /// The picture holds BGR555 colours (true) or DMG shades 0-3 (false).
    pub fn color_output(&self) -> bool {
        self.cgb_hw
    }

    pub fn lcd_on(&self) -> bool {
        self.lcdc & 0x80 != 0
    }

    /// The latched LY=LYC flag. The comparison only runs while the PPU does: with the LCD off
    /// the flag keeps its last value and LYC writes do not move it (Mooneye stat_lyc_onoff).
    fn coincidence(&self) -> bool {
        self.lyc_flag
    }

    pub fn read_stat(&self) -> u8 {
        let coincidence = self.coincidence() as u8;
        let mode = if self.lcd_on() { self.mode } else { 0 };
        0x80 | self.stat_sel | coincidence << 2 | mode
    }

    pub fn write_stat(&mut self, v: u8, iflag: &mut u8) {
        // DMG: writing STAT briefly sets every select bit, which can fire a STAT interrupt in
        // mode 0/1 or on LY=LYC ("STAT write bug"). CGB does not.
        if !self.cgb_hw && self.lcd_on() {
            self.stat_sel = 0x78;
            self.update_stat(iflag);
        }
        self.stat_sel = v & 0x78;
        self.update_stat(iflag);
    }

    pub fn write_lcdc(&mut self, v: u8, iflag: &mut u8) {
        let was_on = self.lcd_on();
        self.lcdc = v;
        if was_on && !self.lcd_on() {
            self.line = 0;
            self.ly = 0;
            self.dot = 0;
            self.mode = 0;
            // The STAT interrupt line keeps its level: a flag that stays set across off and on
            // makes no new edge (Mooneye stat_lyc_onoff round 2).
            self.window_line = 0;
            self.wy_hit = false;
        } else if !was_on && self.lcd_on() {
            self.line = 0;
            self.ly = 0;
            self.dot = 0;
            self.mode = 0;
            self.lyc_blank = false;
            self.first_line = true;
            self.update_stat(iflag);
        }
    }

    pub fn write_lyc(&mut self, v: u8, iflag: &mut u8) {
        self.lyc = v;
        if self.lcd_on() {
            self.update_stat(iflag);
        }
    }

    /// VRAM is unreadable in mode 3, and from dot 76 of mode 2 on every line but the first after
    /// LCD on (Mooneye lcdon_timing-GS).
    pub fn vram_accessible(&self) -> bool {
        !self.lcd_on() || !(self.mode == 3 || (self.mode == 2 && self.dot >= 76 && !self.first_line))
    }

    /// OAM is unreadable in modes 2 and 3, and already in the last 4 dots of the line before a
    /// visible line, when the OAM scan starts (Mooneye lcdon_timing-GS).
    pub fn oam_accessible(&self) -> bool {
        !self.lcd_on() || !(self.mode >= 2 || (self.lyc_blank && self.line < 143))
    }

    /// VRAM writes are refused in mode 3 only (Mooneye lcdon_write_timing-GS).
    pub fn vram_writable(&self) -> bool {
        !self.lcd_on() || self.mode != 3
    }

    /// OAM writes are refused in mode 3 and in mode 2 before dot 76; the last 4 dots of mode 2
    /// and the end-of-line window take them (Mooneye lcdon_write_timing-GS).
    pub fn oam_writable(&self) -> bool {
        !self.lcd_on() || !(self.mode == 3 || (self.mode == 2 && self.dot < 76))
    }

    pub fn read_vram(&self, addr: u16) -> u8 {
        if !self.vram_accessible() {
            return 0xFF;
        }
        self.vram[self.vram_bank as usize * 0x2000 + (addr as usize & 0x1FFF)]
    }

    pub fn write_vram(&mut self, addr: u16, v: u8) {
        if self.vram_writable() {
            self.vram[self.vram_bank as usize * 0x2000 + (addr as usize & 0x1FFF)] = v;
        }
    }

    pub fn read_oam(&self, addr: u16) -> u8 {
        if !self.oam_accessible() {
            return 0xFF;
        }
        self.oam[addr as usize & 0xFF]
    }

    pub fn write_oam(&mut self, addr: u16, v: u8) {
        if self.oam_writable() {
            self.oam[addr as usize & 0xFF] = v;
        }
    }

    /// BCPD/OCPD: palette data through the auto-incrementing index (inaccessible in mode 3).
    pub fn read_pal(&self, obj: bool) -> u8 {
        if self.lcd_on() && self.mode == 3 {
            return 0xFF;
        }
        let (idx, pal) = if obj { (self.ocps, &self.obj_pal) } else { (self.bcps, &self.bg_pal) };
        pal[(idx & 0x3F) as usize]
    }

    pub fn write_pal(&mut self, obj: bool, v: u8) {
        let blocked = self.lcd_on() && self.mode == 3;
        let (idx, pal) = if obj { (&mut self.ocps, &mut self.obj_pal) } else { (&mut self.bcps, &mut self.bg_pal) };
        if !blocked {
            pal[(*idx & 0x3F) as usize] = v;
        }
        if *idx & 0x80 != 0 {
            *idx = 0x80 | ((*idx + 1) & 0x3F);
        }
    }

    fn update_stat(&mut self, iflag: &mut u8) {
        if self.lcd_on() {
            self.lyc_flag = self.ly == self.lyc && !self.lyc_blank;
        }
        let s = self.stat_sel;
        let line = self.lcd_on()
            && ((s & 0x40 != 0 && self.coincidence())
                || (s & 0x08 != 0 && self.mode == 0)
                || (s & 0x10 != 0 && self.mode == 1)
                || (s & 0x20 != 0 && self.mode == 2));
        if line && !self.stat_line {
            *iflag |= 0x02;
        }
        self.stat_line = line;
    }

    /// Advance `dots` dots.
    pub fn advance(&mut self, dots: u32, iflag: &mut u8) {
        if !self.lcd_on() {
            return;
        }
        for _ in 0..dots {
            self.step_dot(iflag);
        }
    }

    fn step_dot(&mut self, iflag: &mut u8) {
        self.dot += 1;

        if self.dot == DOTS_PER_LINE {
            self.dot = 0;
            self.first_line = false;
            self.line += 1;
            if self.line == LINES {
                self.line = 0;
                self.window_line = 0;
                self.wy_hit = false;
            }
            self.ly = self.line;
            self.lyc_blank = false;
            if self.line == 144 {
                self.mode = 1;
                *iflag |= 0x01;
                self.frame += 1;
                self.frame_done = true;
                // The mode-2 STAT source also fires at the start of V-Blank on a DMG; a CGB fires
                // it 4 dots earlier, with LY (Mooneye vblank_stat_intr-GS / -C).
                if !self.cgb_hw && self.stat_sel & 0x20 != 0 && !self.stat_line {
                    *iflag |= 0x02;
                }
            } else if self.line < 144 {
                self.mode = 2;
            }
            self.update_stat(iflag);
            return;
        }
        // LY moves on 4 dots before the line ends; until the next line starts the LY=LYC
        // comparison reads false (Mooneye lcdon_timing-GS's tables).
        if self.dot == DOTS_PER_LINE - 4 && self.line < 153 {
            self.ly = self.line + 1;
            self.lyc_blank = true;
            if self.cgb_hw && self.line == 143 && self.stat_sel & 0x20 != 0 && !self.stat_line {
                *iflag |= 0x02;
            }
            self.update_stat(iflag);
        }
        if self.line == 153 && self.dot == 4 {
            self.ly = 0;
            self.update_stat(iflag);
            return;
        }
        if self.line >= 144 {
            return;
        }
        if self.mode == 3 {
            self.fifo.elapsed += 1;
            if self.fifo.elapsed >= self.fifo.target && !self.fifo.done {
                // The picture pipeline is behind the documented length: finish the line now.
                while !self.fifo.done {
                    self.fifo_dot();
                }
            }
            if self.fifo.done && self.fifo.elapsed >= self.fifo.target {
                self.mode = 0;
                self.hblank_edge = true;
                self.update_stat(iflag);
            } else if !self.fifo.done {
                self.fifo_dot();
            }
        } else if self.dot == 80 {
            if self.ly == self.wy {
                self.wy_hit = true;
            }
            self.mode = 3;
            self.oam_scan();
            self.fifo_start();
            self.update_stat(iflag);
        } else if self.dot == 1 && self.first_line {
            self.mode = 0;
            self.update_stat(iflag);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Mode-3 length (dots from mode 3 to mode 0) for a plain line with SCX = `scx`.
    fn mode3_len(scx: u8) -> u32 {
        let mut p = Ppu::new(false, false);
        let mut i = 0;
        p.write_lcdc(0x91, &mut i);
        p.scx = scx;
        // Run to line 2 mode 3, then count.
        while !(p.line == 2 && p.mode == 3) {
            p.step_dot(&mut i);
        }
        let start = p.dot;
        while p.mode == 3 {
            p.step_dot(&mut i);
        }
        p.dot - start
    }

    #[test]
    fn mode3_is_172_plus_fine_scroll() {
        let got: Vec<u32> = (0..8).map(mode3_len).collect();
        assert_eq!(got, (0..8).map(|s| 172 + s).collect::<Vec<u32>>());
    }
}
