//! M0: every supported cartridge type loads and runs, and the post-boot state is the documented
//! one for each model.

use olive_core::cart::header::{header_checksum, NINTENDO_LOGO};
use olive_core::{CgbFlag, Gb, LoadError, MapperKind, Model, Options, StopReason};

/// A ROM whose program at 0x0150 is `JR -2` (spin), after a `JP 0x0150` at the entry point.
fn rom(cart_type: u8, rom_size: u8, ram_size: u8, cgb: u8) -> Vec<u8> {
    let mut r = vec![0u8; 0x8000 << rom_size];
    r[0x100..0x104].copy_from_slice(&[0x00, 0xC3, 0x50, 0x01]);
    r[0x104..0x134].copy_from_slice(&NINTENDO_LOGO);
    r[0x134..0x139].copy_from_slice(b"OLIVE");
    r[0x143] = cgb;
    r[0x147] = cart_type;
    r[0x148] = rom_size;
    r[0x149] = ram_size;
    r[0x14D] = header_checksum(&r);
    r[0x150..0x152].copy_from_slice(&[0x18, 0xFE]);
    r
}

#[test]
fn every_supported_cart_type_loads_and_runs() {
    let types: &[(u8, MapperKind)] = &[
        (0x00, MapperKind::RomOnly),
        (0x01, MapperKind::Mbc1),
        (0x03, MapperKind::Mbc1),
        (0x06, MapperKind::Mbc2),
        (0x0F, MapperKind::Mbc3),
        (0x10, MapperKind::Mbc3),
        (0x13, MapperKind::Mbc3),
        (0x19, MapperKind::Mbc5),
        (0x1B, MapperKind::Mbc5),
        (0x1E, MapperKind::Mbc5),
    ];
    for &(t, kind) in types {
        for cgb in [0x00, 0x80, 0xC0] {
            let r = rom(t, 2, if t == 0x00 { 0 } else { 3 }, cgb);
            let mut gb = Gb::new(&r, Options::default()).unwrap_or_else(|e| panic!("type {t:02X}: {e}"));
            assert_eq!(gb.header.mapper, kind);
            for _ in 0..5 {
                assert_eq!(gb.run_frame(), StopReason::Frame, "type {t:02X} cgb {cgb:02X}");
            }
            assert_eq!(gb.cpu.pc, 0x0150, "spinning at 0x0150");
            assert_eq!(gb.is_color(), cgb != 0);
        }
    }
}

#[test]
fn bad_roms_are_refused() {
    assert!(matches!(Gb::new(&[0; 0x100], Options::default()), Err(LoadError::Header(_))));
    assert!(matches!(Gb::new(&rom(0x42, 0, 0, 0), Options::default()), Err(LoadError::Header(_))));
}

#[test]
fn dmg_post_boot_state() {
    let gb = Gb::new(&rom(0x00, 0, 0, 0), Options::default()).unwrap();
    assert_eq!(gb.model(), Model::Dmg);
    let c = &gb.cpu;
    assert_eq!((c.af(), c.bc(), c.de(), c.hl(), c.sp, c.pc), (0x01B0, 0x0013, 0x00D8, 0x014D, 0xFFFE, 0x0100));
    let io = |a| gb.peek(a);
    assert_eq!(io(0xFF00), 0xCF, "P1");
    assert_eq!(io(0xFF04), 0xAB, "DIV");
    assert_eq!(io(0xFF07), 0xF8, "TAC");
    assert_eq!(io(0xFF0F), 0xE1, "IF");
    assert_eq!(io(0xFF26), 0xF1, "NR52");
    assert_eq!(io(0xFF40), 0x91, "LCDC");
    assert_eq!(io(0xFF41), 0x85, "STAT");
    assert_eq!(io(0xFF44), 0x00, "LY");
    assert_eq!(io(0xFF46), 0xFF, "DMA");
    assert_eq!(io(0xFF47), 0xFC, "BGP");
    assert_eq!(io(0xFFFF), 0x00, "IE");
    // The logo the boot ROM drew: tile 1's first row is the doubled high nibble of 0xCE.
    assert_eq!(gb.bus.ppu.vram[0x10], 0xF0);
    assert_eq!(gb.bus.ppu.vram[0x1904], 1);
}

#[test]
fn cgb_post_boot_state() {
    let gb = Gb::new(&rom(0x00, 0, 0, 0x80), Options::default()).unwrap();
    assert_eq!((gb.model(), gb.header.cgb, gb.is_color()), (Model::Cgb, CgbFlag::Enhanced, true));
    let c = &gb.cpu;
    assert_eq!((c.af(), c.bc(), c.de(), c.hl()), (0x1180, 0x0000, 0xFF56, 0x000D));
    assert_eq!(gb.peek(0xFF4D), 0x7E, "KEY1: normal speed");
    assert_eq!(gb.peek(0xFF70), 0xF9, "SVBK bank 1");

    // A DMG game on a CGB: compatibility mode, no CGB registers.
    let gb = Gb::new(&rom(0x00, 0, 0, 0), Options { model: Some(Model::Cgb) }).unwrap();
    assert!(!gb.is_color() && gb.color_output());
    assert_eq!(gb.cpu.a, 0x11);
    assert_eq!(gb.peek(0xFF4D), 0xFF, "KEY1 is not mapped in compatibility mode");
}
