//! Mode 3: the pixel FIFO (Pan Docs "Pixel FIFO", "Mode 3 length"; the fetcher model is the
//! one the public GBEDG write-up and the Mooneye timing tests describe).
//!
//! One call to [`Ppu::fifo_dot`] is one dot of mode 3:
//! - The BG/window fetcher runs in 2-dot steps (tile number, data low, data high), then tries
//!   to push 8 pixels each dot until the BG FIFO is empty. The first fetch of each line is done
//!   twice, so the first pixel leaves the FIFO 12 dots into mode 3 (172 dots for a plain line).
//! - SCX & 7 pixels are shifted out and dropped at the start of the line.
//! - When the window starts, the BG FIFO is cleared and the fetcher restarts on the window map
//!   (6 dots).
//! - An object at the current X stops pixel output: the BG fetcher finishes its current fetch,
//!   then the object's row is fetched (6 dots) and merged into the object FIFO. That is the
//!   6-11 dot penalty per object.
//! - Registers are read when they are used, so mid-line writes (SCX coarse, BGP, LCDC bits,
//!   palettes) take effect where hardware shows them.

use super::{Ppu, SCREEN_W};

#[cfg(feature = "savestate")]
use serde::{Deserialize, Serialize};

/// A BG/window pixel: colour index and the CGB map attributes.
#[derive(Debug, Clone, Copy, Default)]
#[cfg_attr(feature = "savestate", derive(Serialize, Deserialize))]
struct BgPx {
    color: u8,
    attr: u8,
}

/// An object pixel: colour index, OAM attributes and OAM index (CGB priority).
#[derive(Debug, Clone, Copy, Default)]
#[cfg_attr(feature = "savestate", derive(Serialize, Deserialize))]
struct ObjPx {
    color: u8,
    attr: u8,
    index: u8,
}

#[derive(Debug, Clone, Copy, Default)]
#[cfg_attr(feature = "savestate", derive(Serialize, Deserialize))]
pub(super) struct LineObj {
    /// OAM X (screen X + 8).
    x: u8,
    /// OAM Y (screen Y + 16).
    y: u8,
    tile: u8,
    attr: u8,
    index: u8,
    done: bool,
}

#[derive(Debug, Clone, Default)]
#[cfg_attr(feature = "savestate", derive(Serialize, Deserialize))]
pub(super) struct Fifo {
    bg: Vec<BgPx>,
    obj: Vec<ObjPx>,
    /// Pixels output on this line (0-160).
    lx: u8,
    /// Pixels still to drop for SCX fine scroll.
    discard: u8,
    /// Fetcher dot within the current fetch (0-5 fetching, 6+ waiting to push).
    step: u8,
    /// Tile column the fetcher reads next (BG: in map space before SCX; window: from 0).
    fetch_x: u8,
    tile: u8,
    attr: u8,
    lo: u8,
    hi: u8,
    /// The doubled first fetch has not happened yet.
    first_fetch: bool,
    window: bool,
    /// The window started on this line.
    window_drawn: bool,
    /// An object fetch in progress: index into `objs` and dots left.
    obj_fetch: Option<(usize, u8)>,
    pub(super) objs: Vec<LineObj>,
    pub(super) done: bool,
    /// Mode-3 length for this line, in dots (see [`Ppu::object_penalty`]).
    pub(super) target: u32,
    /// Dots of mode 3 so far.
    pub(super) elapsed: u32,
}

impl Ppu {
    fn bg_tile_addr(&self, tile: u8) -> usize {
        if self.lcdc & 0x10 != 0 { tile as usize * 16 } else { (0x1000i32 + (tile as i8 as i32) * 16) as usize }
    }

    fn cgb_color(pal: &[u8], palette: u8, color: u8) -> u16 {
        let i = (palette as usize * 4 + color as usize) * 2;
        u16::from_le_bytes([pal[i], pal[i + 1]]) & 0x7FFF
    }

    /// OAM scan (mode 2): up to 10 objects on this line, in OAM order.
    pub(super) fn oam_scan(&mut self) {
        let h = if self.lcdc & 0x04 != 0 { 16 } else { 8 };
        let ly = self.line as i16;
        let mut objs = Vec::with_capacity(10);
        for i in 0..40 {
            let o = &self.oam[i * 4..i * 4 + 4];
            let top = o[0] as i16 - 16;
            if ly >= top && ly < top + h {
                objs.push(LineObj { y: o[0], x: o[1], tile: o[2], attr: o[3], index: i as u8, done: false });
                if objs.len() == 10 {
                    break;
                }
            }
        }
        self.fifo.objs = objs;
    }

    /// Mode 3 starts.
    pub(super) fn fifo_start(&mut self) {
        let f = &mut self.fifo;
        f.bg.clear();
        f.obj.clear();
        f.lx = 0;
        f.discard = self.scx & 7;
        f.step = 0;
        f.fetch_x = 0;
        f.first_fetch = true;
        f.window = false;
        f.window_drawn = false;
        f.obj_fetch = None;
        f.done = false;
        f.elapsed = 0;
        self.fifo.target = 172 + (self.scx & 7) as u32 + self.object_penalty();
    }

    /// The objects' share of mode 3 (fitted to every case of Mooneye
    /// intr_2_mode0_timing_sprites): the first object in each 8-pixel tile costs
    /// 6 + (5 - min(5, (X + SCX) mod 8)) dots and the others 6; objects at X >= 168 cost nothing;
    /// the line's total is 3 dots less than the sum (not below 0).
    pub(super) fn object_penalty(&self) -> u32 {
        if self.lcdc & 0x02 == 0 && !self.cgb {
            return 0;
        }
        let mut sum = 0u32;
        let mut tiles_seen: Vec<u16> = Vec::with_capacity(10);
        let mut objs: Vec<u8> = self.fifo.objs.iter().map(|o| o.x).filter(|&x| x < 168).collect();
        objs.sort_unstable();
        for x in objs {
            let pos = x as u16 + (self.scx & 7) as u16;
            let tile = pos / 8;
            if tiles_seen.contains(&tile) {
                sum += 6;
            } else {
                tiles_seen.push(tile);
                sum += 6 + 5u32.saturating_sub((pos % 8) as u32);
            }
        }
        sum.saturating_sub(3)
    }

    /// One dot of mode 3. Sets `fifo.done` after the 160th pixel.
    pub(super) fn fifo_dot(&mut self) {
        if self.fifo.done {
            return;
        }
        // An object fetch in progress: pixel output is paused.
        if let Some((i, left)) = self.fifo.obj_fetch {
            if left > 1 {
                self.fifo.obj_fetch = Some((i, left - 1));
            } else {
                self.fifo.obj_fetch = None;
                self.merge_object(i);
            }
            return;
        }

        // Window start: the current output position reaches WX - 7.
        if !self.fifo.window && self.window_triggers() {
            self.fifo.window = true;
            self.fifo.target += 6;
            self.fifo.window_drawn = true;
            self.fifo.bg.clear();
            self.fifo.step = 0;
            self.fifo.fetch_x = 0;
            self.fifo.first_fetch = false;
        }

        // An object waiting at this X: let the BG fetcher finish its fetch, then fetch it.
        if self.fifo.discard == 0
            && let Some(i) = self.pending_object()
        {
            if self.fifo.step >= 5 && !self.fifo.bg.is_empty() {
                self.fifo.objs[i].done = true;
                // This dot is the first of the object fetch's six.
                self.fifo.obj_fetch = Some((i, 5));
            } else {
                self.fetcher_dot();
            }
            return;
        }

        self.fetcher_dot();
        self.shift_out();
    }

    fn window_triggers(&self) -> bool {
        let lcdc_on = self.lcdc & 0x20 != 0 && (self.cgb || self.lcdc & 0x01 != 0);
        lcdc_on && self.wy_hit && self.wx <= 166 && self.fifo.discard == 0 && self.fifo.lx as u16 + 7 >= self.wx as u16
    }

    /// The first unfetched object whose left edge is at or before the next output pixel.
    fn pending_object(&self) -> Option<usize> {
        if self.lcdc & 0x02 == 0 && !self.cgb {
            // DMG: with objects off nothing is fetched.
            return None;
        }
        let x = self.fifo.lx as u16 + 8;
        self.fifo.objs.iter().position(|o| !o.done && (o.x as u16) <= x && o.x < 168)
    }

    fn fetcher_dot(&mut self) {
        let f = &mut self.fifo;
        match f.step {
            1 => {
                let (tile, attr) = self.fetch_tile_number();
                self.fifo.tile = tile;
                self.fifo.attr = attr;
            }
            3 => self.fifo.lo = self.fetch_tile_data(0),
            5 => self.fifo.hi = self.fetch_tile_data(1),
            _ => {}
        }
        let f = &mut self.fifo;
        if f.step < 6 {
            f.step += 1;
            if f.step < 6 {
                return;
            }
        }
        // Push step: retried every dot until the BG FIFO is empty.
        if !f.bg.is_empty() {
            return;
        }
        if f.first_fetch {
            // The first fetch of the line is thrown away and done again.
            f.first_fetch = false;
            f.step = 0;
            return;
        }
        let (lo, hi, attr) = (f.lo, f.hi, f.attr);
        let flip = self.cgb && attr & 0x20 != 0;
        for i in 0..8 {
            let bit = if flip { i } else { 7 - i };
            let color = ((hi >> bit) & 1) << 1 | ((lo >> bit) & 1);
            f.bg.push(BgPx { color, attr });
        }
        f.fetch_x = f.fetch_x.wrapping_add(1);
        f.step = 0;
    }

    fn fetch_tile_number(&self) -> (u8, u8) {
        let f = &self.fifo;
        let (map, col, row) = if f.window {
            let map = if self.lcdc & 0x40 != 0 { 0x1C00 } else { 0x1800 };
            (map, f.fetch_x as usize & 31, self.window_line as usize)
        } else {
            let map = if self.lcdc & 0x08 != 0 { 0x1C00 } else { 0x1800 };
            let col = ((self.scx as usize / 8) + f.fetch_x as usize) & 31;
            (map, col, self.line.wrapping_add(self.scy) as usize)
        };
        let m = map + (row / 8) * 32 + col;
        let attr = if self.cgb { self.vram[0x2000 + m] } else { 0 };
        (self.vram[m], attr)
    }

    fn fetch_tile_data(&self, plane: usize) -> u8 {
        let f = &self.fifo;
        let y = if f.window { self.window_line as usize } else { self.line.wrapping_add(self.scy) as usize };
        let mut row = y % 8;
        if self.cgb && f.attr & 0x40 != 0 {
            row = 7 - row;
        }
        let bank = if self.cgb { ((f.attr >> 3) & 1) as usize } else { 0 };
        self.vram[bank * 0x2000 + self.bg_tile_addr(f.tile) + row * 2 + plane]
    }

    /// Fetch object `i`'s row and merge it into the object FIFO.
    fn merge_object(&mut self, i: usize) {
        let o = self.fifo.objs[i];
        let tall = self.lcdc & 0x04 != 0;
        let h = if tall { 16 } else { 8 };
        let mut row = (self.line as i16 - (o.y as i16 - 16)) as usize;
        if o.attr & 0x40 != 0 {
            row = h - 1 - row;
        }
        let tile = if tall { o.tile & 0xFE } else { o.tile } as usize;
        let bank = if self.cgb { ((o.attr >> 3) & 1) as usize } else { 0 };
        let base = bank * 0x2000 + tile * 16 + row * 2;
        let (lo, hi) = (self.vram[base], self.vram[base + 1]);
        // Pixels left of the screen edge, or already passed, are dropped.
        let skip = (self.fifo.lx as i16 + 8 - o.x as i16).max(0) as usize;
        while self.fifo.obj.len() < 8 {
            self.fifo.obj.push(ObjPx::default());
        }
        let cgb_order = self.cgb && self.opri & 1 == 0;
        for p in skip..8 {
            let bit = if o.attr & 0x20 != 0 { p } else { 7 - p };
            let color = ((hi >> bit) & 1) << 1 | ((lo >> bit) & 1);
            if color == 0 {
                continue;
            }
            let slot = &mut self.fifo.obj[p - skip];
            // DMG: the object fetched first (lower X, then lower OAM index) keeps the pixel.
            // CGB: the lower OAM index wins.
            if slot.color == 0 || (cgb_order && o.index < slot.index) {
                *slot = ObjPx { color, attr: o.attr, index: o.index };
            }
        }
    }

    /// Shift one pixel out of the FIFOs to the LCD (or drop it for fine scroll).
    fn shift_out(&mut self) {
        if self.fifo.bg.is_empty() {
            return;
        }
        let bg = self.fifo.bg.remove(0);
        if self.fifo.discard > 0 {
            self.fifo.discard -= 1;
            return;
        }
        let obj = if self.fifo.obj.is_empty() { ObjPx::default() } else { self.fifo.obj.remove(0) };
        let x = self.fifo.lx as usize;
        let color = self.resolve(bg, obj);
        self.fb[self.line as usize * SCREEN_W + x] = color;
        self.fifo.lx += 1;
        if self.fifo.lx as usize == SCREEN_W {
            self.fifo.done = true;
            if self.fifo.window_drawn {
                self.window_line += 1;
            }
        }
    }

    fn resolve(&self, bg: BgPx, obj: ObjPx) -> u16 {
        // DMG: LCDC bit 0 off blanks BG and window to colour 0 (white).
        let bg_color = if self.cgb || self.lcdc & 0x01 != 0 { bg.color } else { 0 };
        let obj_on = self.lcdc & 0x02 != 0;
        let show_obj = obj_on
            && obj.color != 0
            && if self.cgb {
                self.lcdc & 0x01 == 0 || bg_color == 0 || (bg.attr & 0x80 == 0 && obj.attr & 0x80 == 0)
            } else {
                obj.attr & 0x80 == 0 || bg_color == 0
            };
        if show_obj {
            if self.cgb {
                Self::cgb_color(&self.obj_pal, obj.attr & 7, obj.color)
            } else {
                let reg = if obj.attr & 0x10 != 0 { self.obp1 } else { self.obp0 };
                self.dmg_out(true, (obj.attr >> 4) & 1, (reg >> (obj.color * 2)) & 3)
            }
        } else if self.cgb {
            Self::cgb_color(&self.bg_pal, bg.attr & 7, bg_color)
        } else {
            self.dmg_out(false, 0, (self.bgp >> (bg_color * 2)) & 3)
        }
    }

    /// A DMG shade as output: the shade itself on a DMG, or a compatibility-palette colour on
    /// a CGB running a DMG game (BG uses palette 0, objects palettes 0 and 1).
    fn dmg_out(&self, obj: bool, palette: u8, shade: u8) -> u16 {
        if self.cgb_hw {
            let pal = if obj { &self.obj_pal } else { &self.bg_pal };
            Self::cgb_color(pal, palette, shade)
        } else {
            shade as u16
        }
    }
}
