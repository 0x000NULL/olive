//! The memory map and the machine clock (Pan Docs "Memory Map", "I/O Ranges").
//!
//! Time moves only inside [`CpuBus`] calls, one M-cycle each: [`Bus::tick`] advances every
//! component to the end of the cycle, then the access happens. The master clock counts dots at
//! 4.194304 MHz: an M-cycle is 4 dots at normal speed and 2 in CGB double speed. The timer,
//! serial port and OAM DMA run per M-cycle (CPU clock); the PPU, APU and cartridge clock run
//! per dot. Each component tracks its own next event (PPU mode edges, the TIMA reload, the end
//! of a serial transfer), so the bus only steps what is due.

use crate::apu::Apu;
use crate::cart::Cart;
use crate::cpu::CpuBus;
use crate::joypad::Joypad;
use crate::ppu::Ppu;
use crate::serial::Serial;
use crate::timer::Timer;
use crate::Model;

#[cfg(feature = "savestate")]
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default)]
#[cfg_attr(feature = "savestate", derive(Serialize, Deserialize))]
pub struct OamDma {
    pub reg: u8,
    /// Source address of the next byte.
    src: u16,
    /// Bytes copied so far (0-160); `active` while < 160 and started.
    pub index: u8,
    pub active: bool,
    /// M-cycles until a newly written transfer starts copying.
    delay: u8,
}

#[derive(Debug, Clone, Default)]
#[cfg_attr(feature = "savestate", derive(Serialize, Deserialize))]
pub struct Hdma {
    pub src: u16,
    pub dst: u16,
    /// Blocks of 16 bytes left, minus one (HDMA5 low bits).
    pub len: u8,
    /// An H-Blank transfer is running.
    pub hblank: bool,
}

#[derive(Debug, Clone)]
#[cfg_attr(feature = "savestate", derive(Serialize, Deserialize))]
pub struct Bus {
    pub cart: Cart,
    pub model: Model,
    /// CGB features enabled (a Color game on a CGB).
    pub cgb: bool,
    pub wram: Vec<u8>,
    pub wram_bank: u8,
    pub hram: Vec<u8>,
    pub ie: u8,
    pub iflag: u8,
    pub timer: Timer,
    pub ppu: Ppu,
    pub apu: Apu,
    pub serial: Serial,
    pub joypad: Joypad,
    pub dma: OamDma,
    pub hdma: Hdma,
    pub key0: u8,
    pub key1_armed: bool,
    pub double_speed: bool,
    /// FF50: the boot ROM is gone (always, here).
    pub boot_off: u8,
    /// FF72-FF75 (CGB scratch registers) and FF6C (OPRI) live in `ppu`.
    pub scratch: [u8; 4],
    /// Master clock in dots.
    pub dots: u64,
    /// M-cycles since power-on.
    pub mcycles: u64,
    /// Reads of LY return 0x90 (for Gameboy Doctor truth logs).
    pub ly_stub: bool,
}

impl Bus {
    pub fn new(cart: Cart, model: Model, cgb: bool) -> Bus {
        Bus {
            cart,
            model,
            cgb,
            wram: vec![0; 0x8000],
            wram_bank: 1,
            hram: vec![0; 0x7F],
            ie: 0,
            iflag: 0xE1,
            timer: Timer::default(),
            ppu: Ppu::new(model == Model::Cgb, cgb),
            apu: Apu::new(model == Model::Cgb),
            serial: Serial::default(),
            joypad: Joypad::default(),
            dma: OamDma::default(),
            hdma: Hdma::default(),
            key0: 0,
            key1_armed: false,
            double_speed: false,
            boot_off: 1,
            scratch: [0; 4],
            dots: 0,
            mcycles: 0,
            ly_stub: false,
        }
    }

    fn cgb_hw(&self) -> bool {
        self.model == Model::Cgb
    }

    /// One M-cycle of everything but the CPU.
    pub fn tick(&mut self) {
        self.mcycles += 1;
        let old = self.timer.tick(&mut self.iflag);
        self.frame_seq_edge(old, self.timer.counter);
        self.serial.tick(old, self.timer.counter, &mut self.iflag);
        self.dma_step();
        let dots = if self.double_speed { 2 } else { 4 };
        self.dots += dots as u64;
        self.ppu.advance(dots, &mut self.iflag);
        self.apu.advance(dots);
        self.cart.advance(dots);
        if self.ppu.hblank_edge {
            self.ppu.hblank_edge = false;
            if self.hdma.hblank {
                self.hdma_block();
            }
        }
    }

    /// DIV-APU: the frame sequencer clocks when counter bit 12 falls (bit 13 in double speed).
    fn frame_seq_edge(&mut self, old: u16, new: u16) {
        let bit = if self.double_speed { 1 << 13 } else { 1 << 12 };
        if old & bit != 0 && new & bit == 0 {
            self.apu.frame_seq();
        }
    }

    fn dma_step(&mut self) {
        if self.dma.delay > 0 {
            self.dma.delay -= 1;
            if self.dma.delay == 0 {
                self.dma.active = true;
                self.dma.index = 0;
            }
            return;
        }
        if !self.dma.active {
            return;
        }
        let v = self.dma_read(self.dma.src);
        self.ppu.oam[self.dma.index as usize] = v;
        self.dma.src = self.dma.src.wrapping_add(1);
        self.dma.index += 1;
        if self.dma.index == 160 {
            self.dma.active = false;
        }
    }

    /// OAM DMA source read: sources at E000 and above read WRAM (there is no echo/OAM/IO path).
    fn dma_read(&self, addr: u16) -> u8 {
        let a = if addr >= 0xE000 { addr - 0x2000 } else { addr };
        match a {
            0x0000..=0x7FFF => self.cart.read_rom(a),
            0x8000..=0x9FFF => self.ppu.vram[self.ppu.vram_bank as usize * 0x2000 + (a as usize & 0x1FFF)],
            0xA000..=0xBFFF => self.cart.read_ram(a),
            _ => self.wram_read(a),
        }
    }

    fn wram_read(&self, addr: u16) -> u8 {
        let a = addr as usize & 0x1FFF;
        if a < 0x1000 { self.wram[a] } else { self.wram[self.wram_bank as usize * 0x1000 + (a - 0x1000)] }
    }

    fn wram_write(&mut self, addr: u16, v: u8) {
        let a = addr as usize & 0x1FFF;
        if a < 0x1000 {
            self.wram[a] = v;
        } else {
            self.wram[self.wram_bank as usize * 0x1000 + (a - 0x1000)] = v;
        }
    }

    /// Copy one 16-byte HDMA block (General DMA runs all of them at once).
    fn hdma_block(&mut self) {
        for _ in 0..16 {
            let v = self.dma_read(self.hdma.src);
            let dst = 0x8000 | (self.hdma.dst & 0x1FFF);
            self.ppu.vram[self.ppu.vram_bank as usize * 0x2000 + (dst as usize & 0x1FFF)] = v;
            self.hdma.src = self.hdma.src.wrapping_add(1);
            self.hdma.dst = self.hdma.dst.wrapping_add(1);
        }
        // The CPU is halted while a block copies: 8 M-cycles at either speed... in dots,
        // 32 at normal speed and 64 in double speed.
        let mcycles = if self.double_speed { 16 } else { 8 };
        for _ in 0..mcycles {
            self.tick_no_hdma();
        }
        if self.hdma.len == 0 {
            self.hdma.hblank = false;
            self.hdma.len = 0x7F;
        } else {
            self.hdma.len -= 1;
        }
    }

    fn tick_no_hdma(&mut self) {
        let hb = self.hdma.hblank;
        self.hdma.hblank = false;
        self.tick();
        self.hdma.hblank = hb;
    }

    fn write_hdma5(&mut self, v: u8) {
        if self.hdma.hblank && v & 0x80 == 0 {
            // Cancel a running H-Blank transfer. The written length bits are kept, so a 0 write
            // reads back 0x80 (SameSuite dma/hdma_lcd_off).
            self.hdma.hblank = false;
            self.hdma.len = v & 0x7F;
            return;
        }
        self.hdma.len = v & 0x7F;
        if v & 0x80 != 0 {
            self.hdma.hblank = true;
            // Starting with the LCD off, or during H-Blank, copies a block at once (SameSuite
            // dma/hdma_lcd_off, hdma_mode0, gdma_addr_mask).
            if !self.ppu.lcd_on() || self.ppu.mode == 0 {
                self.hdma_block();
            }
        } else {
            loop {
                let last = self.hdma.len == 0;
                self.hdma_block();
                if last {
                    break;
                }
            }
        }
    }

    fn read_hdma5(&self) -> u8 {
        if self.hdma.hblank { self.hdma.len } else { 0x80 | self.hdma.len }
    }

    /// A read with no side effects and no time (debuggers, harness checks).
    pub fn peek(&self, addr: u16) -> u8 {
        match addr {
            0x0000..=0x7FFF => self.cart.read_rom(addr),
            0x8000..=0x9FFF => self.ppu.read_vram(addr),
            0xA000..=0xBFFF => self.cart.read_ram(addr),
            0xC000..=0xFDFF => self.wram_read(addr),
            0xFE00..=0xFE9F => {
                if self.dma.active {
                    0xFF
                } else {
                    self.ppu.read_oam(addr)
                }
            }
            0xFEA0..=0xFEFF => 0x00,
            0xFF00..=0xFF7F => self.read_io(addr),
            0xFF80..=0xFFFE => self.hram[(addr - 0xFF80) as usize],
            _ => self.ie,
        }
    }

    fn read_io(&self, addr: u16) -> u8 {
        let cgb = self.cgb;
        match addr {
            0xFF00 => self.joypad.read(),
            0xFF01 => self.serial.sb,
            0xFF02 => self.serial.read_sc(self.cgb),
            0xFF04 => self.timer.div(),
            0xFF05 => self.timer.tima,
            0xFF06 => self.timer.tma,
            0xFF07 => self.timer.read_tac(),
            0xFF0F => 0xE0 | self.iflag,
            0xFF10..=0xFF3F => self.apu.read(addr),
            0xFF40 => self.ppu.lcdc,
            0xFF41 => self.ppu.read_stat(),
            0xFF42 => self.ppu.scy,
            0xFF43 => self.ppu.scx,
            0xFF44 => {
                if self.ly_stub {
                    0x90
                } else {
                    self.ppu.ly
                }
            }
            0xFF45 => self.ppu.lyc,
            0xFF46 => self.dma.reg,
            0xFF47 => self.ppu.bgp,
            0xFF48 => self.ppu.obp0,
            0xFF49 => self.ppu.obp1,
            0xFF4A => self.ppu.wy,
            0xFF4B => self.ppu.wx,
            0xFF4D if cgb => 0x7E | (self.double_speed as u8) << 7 | self.key1_armed as u8,
            // VBK, BCPS and OCPS stay readable in compatibility mode (Mooneye misc/boot_hwio-C).
            0xFF4F if self.cgb_hw() => 0xFE | self.ppu.vram_bank,
            0xFF55 if cgb => self.read_hdma5(),
            0xFF68 if self.cgb_hw() => self.ppu.bcps | 0x40,
            0xFF69 if cgb => self.ppu.read_pal(false),
            0xFF6A if self.cgb_hw() => self.ppu.ocps | 0x40,
            0xFF6B if cgb => self.ppu.read_pal(true),
            0xFF6C if cgb => 0xFE | self.ppu.opri,
            0xFF70 if cgb => 0xF8 | self.wram_bank,
            0xFF72 | 0xFF73 if self.cgb_hw() => self.scratch[(addr - 0xFF72) as usize],
            0xFF74 if cgb => self.scratch[2],
            0xFF75 if self.cgb_hw() => 0x8F | self.scratch[3],
            0xFF76 if self.cgb_hw() => self.apu.pcm12(),
            0xFF77 if self.cgb_hw() => self.apu.pcm34(),
            _ => 0xFF,
        }
    }

    fn write_io(&mut self, addr: u16, v: u8) {
        let cgb = self.cgb;
        match addr {
            0xFF00 => self.joypad.write(v, &mut self.iflag),
            0xFF01 => self.serial.sb = v,
            0xFF02 => self.serial.write_sc(v, self.cgb),
            0xFF04 => {
                let old = self.timer.write_div();
                self.frame_seq_edge(old, 0);
            }
            0xFF05 => self.timer.write_tima(v),
            0xFF06 => self.timer.write_tma(v),
            0xFF07 => self.timer.write_tac(v),
            0xFF0F => self.iflag = v & 0x1F,
            0xFF26 => {
                let bit = if self.double_speed { 1 << 13 } else { 1 << 12 };
                self.apu.write_nr52(v, self.timer.counter & bit != 0);
            }
            0xFF10..=0xFF3F => self.apu.write(addr, v),
            0xFF40 => self.ppu.write_lcdc(v, &mut self.iflag),
            0xFF41 => self.ppu.write_stat(v, &mut self.iflag),
            0xFF42 => self.ppu.scy = v,
            0xFF43 => self.ppu.scx = v,
            0xFF44 => {}
            0xFF45 => self.ppu.write_lyc(v, &mut self.iflag),
            0xFF46 => {
                self.dma.reg = v;
                self.dma.src = (v as u16) << 8;
                // The copy starts one M-cycle after the write; a running copy continues until then.
                self.dma.delay = 2;
            }
            0xFF47 => self.ppu.bgp = v,
            0xFF48 => self.ppu.obp0 = v,
            0xFF49 => self.ppu.obp1 = v,
            0xFF4A => self.ppu.wy = v,
            0xFF4B => self.ppu.wx = v,
            0xFF4C if self.cgb_hw() && self.boot_off == 0 => self.key0 = v,
            0xFF4D if cgb => self.key1_armed = v & 1 != 0,
            0xFF4F if cgb => self.ppu.vram_bank = v & 1,
            0xFF50 => self.boot_off |= v & 1,
            0xFF51 if cgb => self.hdma.src = (self.hdma.src & 0x00FF) | (v as u16) << 8,
            0xFF52 if cgb => self.hdma.src = (self.hdma.src & 0xFF00) | (v & 0xF0) as u16,
            0xFF53 if cgb => self.hdma.dst = (self.hdma.dst & 0x00FF) | ((v & 0x1F) as u16) << 8,
            0xFF54 if cgb => self.hdma.dst = (self.hdma.dst & 0xFF00) | (v & 0xF0) as u16,
            0xFF55 if cgb => self.write_hdma5(v),
            0xFF68 if cgb => self.ppu.bcps = v & 0xBF,
            0xFF69 if cgb => self.ppu.write_pal(false, v),
            0xFF6A if cgb => self.ppu.ocps = v & 0xBF,
            0xFF6B if cgb => self.ppu.write_pal(true, v),
            0xFF6C if cgb => self.ppu.opri = v & 1,
            0xFF70 if cgb => self.wram_bank = if v & 7 == 0 { 1 } else { v & 7 },
            0xFF72 | 0xFF73 if self.cgb_hw() => self.scratch[(addr - 0xFF72) as usize] = v,
            0xFF74 if cgb => self.scratch[2] = v,
            0xFF75 if self.cgb_hw() => self.scratch[3] = v & 0x70,
            _ => {}
        }
    }

    fn write_mem(&mut self, addr: u16, v: u8) {
        match addr {
            0x0000..=0x7FFF => self.cart.write_rom(addr, v),
            0x8000..=0x9FFF => self.ppu.write_vram(addr, v),
            0xA000..=0xBFFF => self.cart.write_ram(addr, v),
            0xC000..=0xFDFF => self.wram_write(addr, v),
            0xFE00..=0xFE9F => {
                if !self.dma.active {
                    self.ppu.write_oam(addr, v);
                }
            }
            0xFEA0..=0xFEFF => {}
            0xFF00..=0xFF7F => self.write_io(addr, v),
            0xFF80..=0xFFFE => self.hram[(addr - 0xFF80) as usize] = v,
            _ => self.ie = v,
        }
    }

    /// Set the held buttons (CORE-ABI order, bits 0-7).
    pub fn set_buttons(&mut self, held: u8) {
        self.joypad.set(held, &mut self.iflag);
    }
}

impl CpuBus for Bus {
    fn read(&mut self, addr: u16) -> u8 {
        self.tick();
        self.peek(addr)
    }

    fn write(&mut self, addr: u16, val: u8) {
        self.tick();
        self.write_mem(addr, val);
    }

    fn idle(&mut self) {
        self.tick();
    }

    fn pending(&self) -> u8 {
        self.ie & self.iflag & 0x1F
    }

    fn ack(&mut self, bit: u8) {
        self.iflag &= !(1 << bit);
    }

    fn stop(&mut self) -> bool {
        if self.cgb && self.key1_armed {
            self.key1_armed = false;
            self.double_speed = !self.double_speed;
            self.timer.counter = 0;
            // The switch stalls the CPU for 2050 M-cycles (Pan Docs "CGB Registers"); DIV
            // does not count during it.
            for _ in 0..2050 {
                let c = self.timer.counter;
                self.tick();
                self.timer.counter = c;
            }
            true
        } else {
            self.timer.counter = 0;
            false
        }
    }

    fn joypad_wake(&self) -> bool {
        self.joypad.held != 0
    }
}
