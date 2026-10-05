//! Post-boot state. There is no boot ROM: the machine starts at PC=0x0100 with the registers,
//! I/O and VRAM the boot ROM leaves behind (Pan Docs "Power Up Sequence"), set separately for
//! DMG and CGB.

use crate::bus::Bus;
use crate::cart::Header;
use crate::cpu::Cpu;
use crate::Model;

/// Initial system counter (DIV = top byte) at PC=0x0100.
pub const DMG_DIV: u16 = 0xABCC;
pub const CGB_DIV: u16 = 0x1EA0;

pub fn cpu(model: Model, cgb_game: bool, header: &Header, checksum_zero: bool) -> Cpu {
    let mut c = Cpu { sp: 0xFFFE, pc: 0x0100, ..Default::default() };
    match (model, cgb_game) {
        (Model::Dmg, _) => {
            c.a = 0x01;
            c.f = if checksum_zero { 0x80 } else { 0xB0 };
            c.set_bc(0x0013);
            c.set_de(0x00D8);
            c.set_hl(0x014D);
        }
        (Model::Cgb, true) => {
            c.a = 0x11;
            c.f = 0x80;
            c.set_bc(0x0000);
            c.set_de(0xFF56);
            c.set_hl(0x000D);
        }
        (Model::Cgb, false) => {
            c.a = 0x11;
            c.f = 0x80;
            c.b = if header.is_nintendo() { header.title_hash() } else { 0 };
            c.c = 0x00;
            c.set_de(0x0008);
            c.set_hl(0x007C);
        }
    }
    c
}

pub fn io(bus: &mut Bus) {
    let cgb_hw = bus.model == Model::Cgb;
    bus.joypad.select = 0x00;
    bus.serial.sc = 0;
    bus.timer.counter = if cgb_hw { CGB_DIV } else { DMG_DIV };
    bus.timer.tac = 0;
    bus.iflag = 0x01;
    // Sound: the boot ROM's chime leaves channel 1 on.
    bus.apu.write(0xFF26, 0x80);
    for (a, v) in [
        (0xFF10, 0x80),
        (0xFF11, 0xBF),
        (0xFF12, 0xF3),
        (0xFF13, 0xFF),
        (0xFF14, 0xBF),
        (0xFF16, 0x3F),
        (0xFF17, 0x00),
        (0xFF18, 0xFF),
        (0xFF19, 0xBF),
        (0xFF1A, 0x7F),
        (0xFF1B, 0xFF),
        (0xFF1C, 0x9F),
        (0xFF1D, 0xFF),
        (0xFF1E, 0xBF),
        (0xFF20, 0xFF),
        (0xFF21, 0x00),
        (0xFF22, 0x00),
        (0xFF23, 0xBF),
        (0xFF24, 0x77),
        (0xFF25, 0xF3),
    ] {
        bus.apu.write(a, v);
    }
    bus.apu.boot_channel1_on();

    let p = &mut bus.ppu;
    p.lcdc = 0x91;
    p.stat_sel = 0;
    p.bgp = 0xFC;
    p.obp0 = 0xFF;
    p.obp1 = 0xFF;
    // The DMG boot ROM hands over inside line 153, after LY has wrapped to 0 (STAT reads 0x85).
    p.line = 153;
    p.ly = 0;
    p.mode = 1;
    p.dot = 400;
    bus.dma.reg = 0xFF;
    if cgb_hw {
        bus.key0 = if bus.cgb { 0x80 } else { 0x04 };
        bus.ppu.bg_pal.fill(0xFF);
    }
    if !cgb_hw {
        logo_tiles(bus);
    }
}

/// The DMG boot ROM's logo: each header logo byte becomes four rows of a 2x-scaled tile
/// (tiles 1-24 at 0x8010), the (R) tile is tile 25, and the map shows them at rows 8-9.
fn logo_tiles(bus: &mut Bus) {
    let logo: Vec<u8> = (0x104..0x134).map(|a| bus.cart.read_rom(a)).collect();
    let double = |n: u8| -> u8 { (0..4).fold(0u8, |acc, i| acc | (((n >> i) & 1) * 3) << (i * 2)) };
    let vram = &mut bus.ppu.vram;
    let mut addr = 0x0010;
    for &b in &logo {
        for nib in [b >> 4, b & 0x0F] {
            let d = double(nib);
            vram[addr] = d;
            vram[addr + 2] = d;
            addr += 4;
        }
    }
    let reg = [0x3C, 0x42, 0xB9, 0xA5, 0xB9, 0xA5, 0x42, 0x3C];
    for (i, &r) in reg.iter().enumerate() {
        vram[0x0190 + i * 2] = r;
    }
    for i in 0..12 {
        vram[0x1904 + i] = 1 + i as u8;
        vram[0x1924 + i] = 13 + i as u8;
    }
    vram[0x1910] = 0x19;
}
