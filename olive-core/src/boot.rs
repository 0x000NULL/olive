//! Post-boot state. There is no boot ROM: the machine starts at PC=0x0100 with the registers,
//! I/O and VRAM the boot ROM leaves behind (Pan Docs "Power Up Sequence"), set separately for
//! DMG and CGB.

use crate::bus::Bus;
use crate::cart::Header;
use crate::cpu::Cpu;
use crate::Model;

/// Initial system counter (DIV = top byte) at PC=0x0100.
pub const DMG_DIV: u16 = 0xABC8;
/// A DMG game on a CGB (the boot ROM's compatibility path; Mooneye misc/boot_div-cgbABCDE).
pub const CGB_DMG_DIV: u16 = 0x2674;
/// A Color game on a CGB. No test pins this path's length yet: unverified.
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
            c.set_hl(if c.b == 0x43 || c.b == 0x58 { 0x991A } else { 0x007C });
        }
    }
    c
}

/// The CGB boot ROM's palette choice for a DMG game (Pan Docs "Compatibility palettes"):
/// Nintendo-licensed titles are looked up by title checksum, using the fourth title letter where
/// the checksum alone is ambiguous; everything else gets the default set.
pub fn compat_palettes(header: &Header) -> [[u16; 4]; 3] {
    use crate::compat_palettes::{ASSIGNED, DEFAULT, SETS};
    if !header.is_nintendo() {
        return SETS[DEFAULT];
    }
    let sum = header.title_hash();
    let letter = header.title_bytes[3];
    let rows = ASSIGNED.iter().filter(|r| r.0 == sum);
    let pick = rows.clone().find(|r| r.1 == Some(letter)).or_else(|| rows.clone().find(|r| r.1.is_none()));
    SETS[pick.map_or(DEFAULT, |r| r.2 as usize)]
}

pub fn io(bus: &mut Bus, header: &Header) {
    let cgb_hw = bus.model == Model::Cgb;
    bus.joypad.select = 0x00;
    bus.serial.sc = 0;
    bus.timer.counter = match (cgb_hw, bus.cgb) {
        (false, _) => DMG_DIV,
        (true, false) => CGB_DMG_DIV,
        (true, true) => CGB_DIV,
    };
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
        // The values are the registers' read-back; bit 7 of NRx4 is the trigger, which the boot
        // ROM's chime used long ago, so it is not replayed here.
        let v = if matches!(a, 0xFF14 | 0xFF19 | 0xFF1E | 0xFF23) { v & 0x7F } else { v };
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
    p.lyc_flag = p.ly == p.lyc;
    bus.dma.reg = 0xFF;
    if cgb_hw {
        // The CGB boot ROM leaves both joypad select lines high (P1 reads 0xFF).
        bus.joypad.select = 0x30;
        bus.ppu.bg_pal.fill(0xFF);
        if bus.cgb {
            bus.key0 = 0x80;
        } else {
            // Compatibility mode: DMG object priority and the palettes picked for this title.
            bus.key0 = 0x04;
            bus.ppu.opri = 1;
            let [bg, obj0, obj1] = compat_palettes(header);
            let put = |pal: &mut [u8], at: usize, colors: [u16; 4]| {
                for (i, c) in colors.iter().enumerate() {
                    pal[at + i * 2..at + i * 2 + 2].copy_from_slice(&c.to_le_bytes());
                }
            };
            put(&mut bus.ppu.bg_pal, 0, bg);
            put(&mut bus.ppu.obj_pal, 0, obj0);
            put(&mut bus.ppu.obj_pal, 8, obj1);
            // The palette indices are left where the boot ROM's auto-incrementing writes ended.
            bus.ppu.bcps = 0x88;
            bus.ppu.ocps = 0x90;
        }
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
