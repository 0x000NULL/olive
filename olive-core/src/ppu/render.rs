//! Scanline renderer (Pan Docs "Tile Data", "Tile Maps", "Object Attribute Memory",
//! "BG Map Attributes", "Palettes"). Draws the whole line when mode 3 starts and returns the
//! mode-3 length for that line.

use super::{Ppu, SCREEN_W};

#[derive(Clone, Copy)]
struct Obj {
    y: i16,
    x: i16,
    tile: u8,
    attr: u8,
    index: u8,
}

impl Ppu {
    fn tile_row(&self, bank: usize, tile_addr: usize, row: usize) -> (u8, u8) {
        let base = bank * 0x2000 + tile_addr + row * 2;
        (self.vram[base], self.vram[base + 1])
    }

    /// VRAM offset of a BG/window tile through LCDC bit 4's addressing mode.
    fn bg_tile_addr(&self, tile: u8) -> usize {
        if self.lcdc & 0x10 != 0 { tile as usize * 16 } else { (0x1000i32 + (tile as i8 as i32) * 16) as usize }
    }

    fn cgb_color(pal: &[u8], palette: u8, color: u8) -> u16 {
        let i = (palette as usize * 4 + color as usize) * 2;
        u16::from_le_bytes([pal[i], pal[i + 1]]) & 0x7FFF
    }

    /// Draw line `self.line` into the frame buffer. Returns the mode-3 length in dots.
    pub(super) fn render_line(&mut self) -> u32 {
        let ly = self.line;
        let mut bg_idx = [0u8; SCREEN_W];
        let mut bg_attr = [0u8; SCREEN_W];
        let mut penalty = (self.scx & 7) as u32;

        // In CGB mode LCDC bit 0 is the master priority, not a BG switch.
        let bg_on = self.cgb || self.lcdc & 0x01 != 0;
        let win_on = bg_on && self.lcdc & 0x20 != 0 && self.wy_hit && self.wx <= 166;
        let win_start = self.wx as i16 - 7;

        if bg_on {
            let map = if self.lcdc & 0x08 != 0 { 0x1C00 } else { 0x1800 };
            let y = ly.wrapping_add(self.scy) as usize;
            for x in 0..SCREEN_W {
                if win_on && x as i16 >= win_start {
                    break;
                }
                let px = (x as u8).wrapping_add(self.scx) as usize;
                let (c, a) = self.bg_pixel(map, px, y);
                bg_idx[x] = c;
                bg_attr[x] = a;
            }
        }
        if win_on {
            let map = if self.lcdc & 0x40 != 0 { 0x1C00 } else { 0x1800 };
            let wy = self.window_line as usize;
            let mut drawn = false;
            for x in win_start.max(0) as usize..SCREEN_W {
                let wx = (x as i16 - win_start) as usize;
                let (c, a) = self.bg_pixel(map, wx, wy);
                bg_idx[x] = c;
                bg_attr[x] = a;
                drawn = true;
            }
            if drawn {
                self.window_line += 1;
                penalty += 6;
            }
        }

        let mut line = [0u16; SCREEN_W];
        for x in 0..SCREEN_W {
            line[x] = if self.cgb {
                Self::cgb_color(&self.bg_pal, bg_attr[x] & 7, bg_idx[x])
            } else {
                let shade = if bg_on { (self.bgp >> (bg_idx[x] * 2)) & 3 } else { 0 };
                self.dmg_out(false, shade)
            };
        }

        if self.lcdc & 0x02 != 0 {
            penalty += self.draw_objects(ly, &bg_idx, &bg_attr, &mut line);
        }

        let row = ly as usize * SCREEN_W;
        self.fb[row..row + SCREEN_W].copy_from_slice(&line);
        (172 + penalty).min(289)
    }

    /// A DMG shade as output: the shade itself on a DMG, or a compatibility-palette colour on
    /// a CGB running a DMG game (BG uses palette 0, objects palettes 0 and 1).
    fn dmg_out(&self, obj_pal: bool, shade: u8) -> u16 {
        self.dmg_out_pal(obj_pal, 0, shade)
    }

    fn dmg_out_pal(&self, obj: bool, palette: u8, shade: u8) -> u16 {
        if self.cgb_hw {
            let pal = if obj { &self.obj_pal } else { &self.bg_pal };
            Self::cgb_color(pal, palette, shade)
        } else {
            shade as u16
        }
    }

    /// Colour index and CGB attributes of the BG/window pixel at map position (x, y).
    fn bg_pixel(&self, map: usize, x: usize, y: usize) -> (u8, u8) {
        let x = x & 0xFF;
        let y = y & 0xFF;
        let m = map + (y / 8) * 32 + x / 8;
        let tile = self.vram[m];
        let attr = if self.cgb { self.vram[0x2000 + m] } else { 0 };
        let bank = ((attr >> 3) & 1) as usize;
        let mut row = y % 8;
        if attr & 0x40 != 0 {
            row = 7 - row;
        }
        let mut col = x % 8;
        if attr & 0x20 != 0 {
            col = 7 - col;
        }
        let (lo, hi) = self.tile_row(bank, self.bg_tile_addr(tile), row);
        let bit = 7 - col;
        (((hi >> bit) & 1) << 1 | ((lo >> bit) & 1), attr)
    }

    fn draw_objects(&mut self, ly: u8, bg_idx: &[u8; SCREEN_W], bg_attr: &[u8; SCREEN_W], line: &mut [u16; SCREEN_W]) -> u32 {
        let tall = self.lcdc & 0x04 != 0;
        let h: i16 = if tall { 16 } else { 8 };
        let mut objs: Vec<Obj> = Vec::with_capacity(10);
        for i in 0..40 {
            let o = &self.oam[i * 4..i * 4 + 4];
            let y = o[0] as i16 - 16;
            if (ly as i16) >= y && (ly as i16) < y + h {
                objs.push(Obj { y, x: o[1] as i16 - 8, tile: o[2], attr: o[3], index: i as u8 });
                if objs.len() == 10 {
                    break;
                }
            }
        }
        // Mode-3 penalty: 6 dots per object, plus up to 5 while the fetcher waits on the BG tile
        // under it.
        let mut penalty = 0;
        for o in &objs {
            if o.x + 8 < 168 {
                let fine = ((o.x + 8) as i32 + self.scx as i32).rem_euclid(8) as u32;
                penalty += 6 + 5u32.saturating_sub(fine).min(5);
            }
        }
        // Priority: DMG-style (lower X first, then OAM order) unless a CGB game in OAM order.
        if !self.cgb || self.opri & 1 != 0 {
            objs.sort_by_key(|o| (o.x, o.index));
        }
        let mut done = [false; SCREEN_W];
        for o in &objs {
            let mut row = (ly as i16 - o.y) as usize;
            if o.attr & 0x40 != 0 {
                row = h as usize - 1 - row;
            }
            let tile = if tall { o.tile & 0xFE } else { o.tile } as usize;
            let bank = if self.cgb { ((o.attr >> 3) & 1) as usize } else { 0 };
            let (lo, hi) = self.tile_row(bank, tile * 16, row);
            for col in 0..8i16 {
                let x = o.x + col;
                if !(0..SCREEN_W as i16).contains(&x) || done[x as usize] {
                    continue;
                }
                let bit = if o.attr & 0x20 != 0 { col } else { 7 - col } as u8;
                let c = ((hi >> bit) & 1) << 1 | ((lo >> bit) & 1);
                if c == 0 {
                    continue;
                }
                let xi = x as usize;
                done[xi] = true;
                let bgc = bg_idx[xi];
                let behind = if self.cgb {
                    self.lcdc & 0x01 != 0 && bgc != 0 && (bg_attr[xi] & 0x80 != 0 || o.attr & 0x80 != 0)
                } else {
                    o.attr & 0x80 != 0 && bgc != 0
                };
                if behind {
                    continue;
                }
                line[xi] = if self.cgb {
                    Self::cgb_color(&self.obj_pal, o.attr & 7, c)
                } else {
                    let pal_reg = if o.attr & 0x10 != 0 { self.obp1 } else { self.obp0 };
                    let shade = (pal_reg >> (c * 2)) & 3;
                    self.dmg_out_pal(true, (o.attr >> 4) & 1, shade)
                };
            }
        }
        penalty
    }
}
