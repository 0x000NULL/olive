//! CORE-ABI tests (fruit-basket-ios docs/CORE-ABI.md): v1.0 tests 1-6 and the v1.1 tests that
//! apply to a Game Boy core (1, 2, 4 and 5), through the C functions, on test ROMs from
//! `OLIVE_TESTS_DIR`. Skips when it is unset, unless `OLIVE_TESTS_REQUIRED=1`. Test 7 (the
//! iOS builds) is `scripts/gate.ps1` and CI.

use std::path::PathBuf;

use olive_ffi::*;

fn load_rom(rel: &str) -> Option<Vec<u8>> {
    let Some(dir) = std::env::var_os("OLIVE_TESTS_DIR").filter(|p| !p.is_empty()).map(PathBuf::from) else {
        let msg = "skipped: OLIVE_TESTS_DIR not set (run scripts/fetch-tests.ps1)";
        if std::env::var("OLIVE_TESTS_REQUIRED").is_ok_and(|v| v == "1") {
            panic!("{msg}");
        }
        eprintln!("{msg}");
        return None;
    };
    let path = dir.join(rel);
    Some(std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display())))
}

/// MBC1, CGB-enhanced: a CGB-mode picture of text after a couple of seconds.
const CPU_TEST: &str = "gb-test-roms/cpu_instrs/individual/01-special.gb";
/// DMG-only, a fixed picture.
const DMG_ACID2: &str = "acid2/dmg-acid2.gb";
/// CGB-only, a fixed picture.
const CGB_ACID2: &str = "acid2/cgb-acid2.gbc";
/// MBC1 + RAM + battery (type 0x03, 8 KiB).
const BATTERY: &str = "mooneye/emulator-only/mbc1/ram_64kb.gb";

const W: usize = 160;
const H: usize = 144;

struct Core(*mut FbCore);

impl Core {
    fn new(rom: &[u8]) -> Core {
        let mut st = FbStatus::ErrPanic;
        let p = unsafe { fb_gb_create(rom.as_ptr(), rom.len(), std::ptr::null(), 0, &mut st) };
        assert_eq!(st, FbStatus::Ok);
        assert!(!p.is_null());
        Core(p)
    }

    fn frames(&self, n: usize) {
        for _ in 0..n {
            assert_eq!(unsafe { fb_gb_run_frame(self.0) }, FbStatus::Ok);
        }
    }

    fn frame(&self) -> &[u8] {
        let p = unsafe { fb_gb_framebuffer(self.0) };
        assert!(!p.is_null());
        unsafe { std::slice::from_raw_parts(p, W * H * 4) }
    }

    fn hash(&self) -> u64 {
        // FNV-1a: enough to tell frames apart.
        self.frame().iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3))
    }

    fn save(&self) -> Vec<u8> {
        let (mut p, mut n) = (std::ptr::null_mut(), 0usize);
        assert_eq!(unsafe { fb_gb_state_save(self.0, &mut p, &mut n) }, FbStatus::Ok);
        let v = unsafe { std::slice::from_raw_parts(p, n) }.to_vec();
        unsafe { fb_gb_buffer_free(p, n) };
        v
    }

    fn sram(&self) -> Vec<u8> {
        let n = unsafe { fb_gb_sram_size(self.0) };
        let mut v = vec![0u8; n];
        assert_eq!(unsafe { fb_gb_sram_read(self.0, v.as_mut_ptr(), n) }, n);
        v
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        unsafe { fb_gb_destroy(self.0) };
    }
}

#[test]
fn t1_null_safety() {
    let n = std::ptr::null_mut::<FbCore>();
    let mut st = FbStatus::Ok;
    unsafe {
        assert_eq!(fb_gb_abi_version(), 1);
        assert!(fb_gb_create(std::ptr::null(), 0, std::ptr::null(), 0, &mut st).is_null());
        assert_eq!(st, FbStatus::ErrArg);
        assert!(fb_gb_create(std::ptr::null(), 0, std::ptr::null(), 0, std::ptr::null_mut()).is_null());
        fb_gb_destroy(n);
        assert_eq!(fb_gb_info(n), FbInfo::default());
        assert_eq!(fb_gb_display(n), FbDisplay::default());
        let (mut w, mut h) = (7u32, 7u32);
        fb_gb_frame_size(n, &mut w, &mut h);
        assert_eq!((w, h), (0, 0));
        fb_gb_frame_size(n, std::ptr::null_mut(), std::ptr::null_mut());
        assert_eq!(fb_gb_reset(n), FbStatus::ErrArg);
        assert_eq!(fb_gb_run_frame(n), FbStatus::ErrArg);
        assert!(fb_gb_framebuffer(n).is_null());
        let mut pcm = [0i16; 8];
        assert_eq!(fb_gb_audio_read(n, pcm.as_mut_ptr(), 4), 0);
        assert_eq!(fb_gb_audio_read(n, std::ptr::null_mut(), 4), 0);
        fb_gb_set_input(n, 0, 0xFF);
        assert_eq!(fb_gb_sram_size(n), 0);
        let mut buf = [0u8; 16];
        assert_eq!(fb_gb_sram_read(n, buf.as_mut_ptr(), buf.len()), 0);
        assert_eq!(fb_gb_sram_write(n, buf.as_ptr(), buf.len()), FbStatus::ErrArg);
        assert!(!fb_gb_sram_dirty(n));
        let (mut p, mut len) = (std::ptr::null_mut(), 0usize);
        assert_eq!(fb_gb_state_save(n, &mut p, &mut len), FbStatus::ErrArg);
        assert_eq!(fb_gb_state_load(n, buf.as_ptr(), buf.len()), FbStatus::ErrArg);
        fb_gb_buffer_free(std::ptr::null_mut(), 0);
        fb_gb_set_rtc(n, 1_700_000_000);
        assert_eq!(fb_gb_set_dmg_palette(n, PEA_SOUP.as_ptr()), FbStatus::ErrArg);
        assert!(!fb_gb_is_color(n));
    }
    // NULL arguments on a live core.
    let Some(rom) = load_rom(DMG_ACID2) else { return };
    let c = Core::new(&rom);
    unsafe {
        assert_eq!(fb_gb_sram_write(c.0, std::ptr::null(), 0), FbStatus::ErrArg);
        assert_eq!(fb_gb_state_save(c.0, std::ptr::null_mut(), std::ptr::null_mut()), FbStatus::ErrArg);
        assert_eq!(fb_gb_state_load(c.0, std::ptr::null(), 0), FbStatus::ErrArg);
        assert_eq!(fb_gb_audio_read(c.0, std::ptr::null_mut(), 100), 0);
        assert_eq!(fb_gb_sram_read(c.0, std::ptr::null_mut(), 100), 0);
        assert_eq!(fb_gb_set_dmg_palette(c.0, std::ptr::null()), FbStatus::ErrArg);
        fb_gb_frame_size(c.0, std::ptr::null_mut(), std::ptr::null_mut());
    }
}

#[test]
fn t2_create_and_run_120_frames() {
    let Some(rom) = load_rom(CPU_TEST) else { return };
    let c = Core::new(&rom);
    let info = unsafe { fb_gb_info(c.0) };
    assert_eq!(info, FbInfo { width: 160, height: 144, fps_num: 262_144, fps_den: 4_389, sample_rate: 48_000, ports: 1 });
    c.frames(120);
    let f = c.frame();
    assert_eq!(f.len(), W * H * 4);
    assert!(f.chunks(4).all(|p| p[3] == 255), "alpha is 255 everywhere");
    assert!(f.chunks(4).any(|p| p != &f[..4]), "not all one colour");
}

#[test]
fn t3_audio_rate() {
    let Some(rom) = load_rom(CPU_TEST) else { return };
    let c = Core::new(&rom);
    // Drain as the app does: after every frame. The ring holds 200 ms, so drain each frame.
    let mut pcm = vec![0i16; 4096 * 2];
    let mut total = 0usize;
    for _ in 0..60 {
        c.frames(1);
        total += unsafe { fb_gb_audio_read(c.0, pcm.as_mut_ptr(), 4096) };
    }
    let secs = 60.0 * 4_389.0 / 262_144.0;
    let rate = total as f64 / secs;
    assert!((rate - 48_000.0).abs() / 48_000.0 < 0.02, "{rate} frames/s");
}

#[test]
fn t4_state_round_trip() {
    let Some(rom) = load_rom(CPU_TEST) else { return };
    let c = Core::new(&rom);
    c.frames(60);
    let state = c.save();
    c.frames(60);
    let want = c.hash();
    assert_eq!(unsafe { fb_gb_state_load(c.0, state.as_ptr(), state.len()) }, FbStatus::Ok);
    c.frames(60);
    assert_eq!(c.hash(), want);
}

#[test]
fn t5_sram_round_trip() {
    let Some(rom) = load_rom(BATTERY) else { return };
    let c = Core::new(&rom);
    assert_eq!(unsafe { fb_gb_sram_size(c.0) }, 8192);
    // The test writes and checks its RAM.
    c.frames(120);
    assert!(unsafe { fb_gb_sram_dirty(c.0) }, "the ROM wrote its RAM");
    let data = c.sram();
    assert!(!unsafe { fb_gb_sram_dirty(c.0) }, "reading clears dirty");
    let d = Core::new(&rom);
    assert_eq!(unsafe { fb_gb_sram_write(d.0, data.as_ptr(), data.len()) }, FbStatus::Ok);
    assert_eq!(d.sram(), data);
    assert_eq!(unsafe { fb_gb_sram_write(d.0, data.as_ptr(), data.len() - 1) }, FbStatus::ErrSave);
    // A cart without a battery has no save.
    let Some(dmg) = load_rom(DMG_ACID2) else { return };
    let e = Core::new(&dmg);
    assert_eq!(unsafe { fb_gb_sram_size(e.0) }, 0);
    assert_eq!(unsafe { fb_gb_sram_write(e.0, data.as_ptr(), data.len()) }, FbStatus::ErrSave);
}

#[test]
fn t6_bad_rom_and_bad_state() {
    let garbage = vec![0x5Au8; 0x8000];
    let mut st = FbStatus::Ok;
    let p = unsafe { fb_gb_create(garbage.as_ptr(), garbage.len(), std::ptr::null(), 0, &mut st) };
    assert!(p.is_null());
    assert_eq!(st, FbStatus::ErrRom);
    let short = [0u8; 100];
    assert!(unsafe { fb_gb_create(short.as_ptr(), short.len(), std::ptr::null(), 0, &mut st) }.is_null());
    assert_eq!(st, FbStatus::ErrRom);

    let Some(rom) = load_rom(CPU_TEST) else { return };
    let Some(other) = load_rom(DMG_ACID2) else { return };
    let c = Core::new(&rom);
    let o = Core::new(&other);
    let theirs = o.save();
    assert_eq!(unsafe { fb_gb_state_load(c.0, theirs.as_ptr(), theirs.len()) }, FbStatus::ErrState, "another game");
    let random: Vec<u8> = (0..4096u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
    assert_eq!(unsafe { fb_gb_state_load(c.0, random.as_ptr(), random.len()) }, FbStatus::ErrState);
    let mut damaged = c.save();
    let last = damaged.len() - 1;
    damaged[last] ^= 0xFF;
    assert_eq!(unsafe { fb_gb_state_load(c.0, damaged.as_ptr(), damaged.len()) }, FbStatus::ErrState, "body CRC");
    // Still alive afterwards.
    c.frames(1);
}

#[test]
fn v11_t1_versions() {
    assert_eq!(fb_gb_abi_version(), 1);
    assert_eq!(fb_gb_abi_minor(), 1);
}

#[test]
fn v11_t2_display_and_frame_size() {
    let Some(rom) = load_rom(DMG_ACID2) else { return };
    let c = Core::new(&rom);
    let d = unsafe { fb_gb_display(c.0) };
    assert_eq!(d, FbDisplay { base_width: 160, base_height: 144, max_width: 160, max_height: 144, tv_par_num: 1, tv_par_den: 1, flags: 0 });
    let info = unsafe { fb_gb_info(c.0) };
    for _ in 0..3 {
        let (mut w, mut h) = (0u32, 0u32);
        unsafe { fb_gb_frame_size(c.0, &mut w, &mut h) };
        assert_eq!((w, h), (info.width, info.height));
        c.frames(1);
    }
}

#[test]
fn v11_t4_x_and_y_have_no_effect() {
    let Some(rom) = load_rom(CPU_TEST) else { return };
    let a = Core::new(&rom);
    let b = Core::new(&rom);
    unsafe { fb_gb_set_input(b.0, 0, (1 << 10) | (1 << 11) | (1 << 8) | (1 << 9)) };
    a.frames(30);
    b.frames(30);
    assert_eq!(a.hash(), b.hash());
    assert_eq!(a.save(), b.save(), "no joypad state changed");
}

#[test]
fn v11_t5_dmg_palette_is_color_and_rtc() {
    let Some(dmg) = load_rom(DMG_ACID2) else { return };
    let Some(cgb) = load_rom(CGB_ACID2) else { return };
    let paper: [u8; 12] = [0xF0, 0xE8, 0xD8, 0xB8, 0xB0, 0xA0, 0x6E, 0x68, 0x5C, 0x18, 0x18, 0x18];

    // DMG: the picture is made of the palette's shades, and changes with it.
    let c = Core::new(&dmg);
    assert!(!unsafe { fb_gb_is_color(c.0) });
    c.frames(60);
    let pea: Vec<[u8; 3]> = PEA_SOUP.chunks(3).map(|s| [s[0], s[1], s[2]]).collect();
    assert!(c.frame().chunks(4).all(|p| pea.contains(&[p[0], p[1], p[2]])), "Pea soup by default");
    assert_eq!(unsafe { fb_gb_set_dmg_palette(c.0, paper.as_ptr()) }, FbStatus::Ok);
    c.frames(1);
    let pap: Vec<[u8; 3]> = paper.chunks(3).map(|s| [s[0], s[1], s[2]]).collect();
    assert!(c.frame().chunks(4).all(|p| pap.contains(&[p[0], p[1], p[2]])), "Paper after set_dmg_palette");

    // CGB: the palette does nothing.
    let g = Core::new(&cgb);
    assert!(unsafe { fb_gb_is_color(g.0) });
    let h = Core::new(&cgb);
    assert_eq!(unsafe { fb_gb_set_dmg_palette(h.0, paper.as_ptr()) }, FbStatus::Ok);
    g.frames(60);
    h.frames(60);
    assert_eq!(g.hash(), h.hash(), "Game Boy Color games keep their own colours");

    // MBC3 clock: the clock state travels in the sram bytes and follows host time.
    let rom = mbc3_rtc_rom();
    let a = Core::new(&rom);
    let t0 = 1_760_000_000i64;
    unsafe { fb_gb_set_rtc(a.0, t0) };
    let size = unsafe { fb_gb_sram_size(a.0) };
    assert_eq!(size, 0x2000 + 48, "RAM plus the 48-byte clock footer");
    let saved = a.sram();
    let b = Core::new(&rom);
    assert_eq!(unsafe { fb_gb_sram_write(b.0, saved.as_ptr(), saved.len()) }, FbStatus::Ok);
    // Reopened a day, an hour and five seconds later.
    unsafe { fb_gb_set_rtc(b.0, t0 + 86_400 + 3_600 + 5) };
    let after = b.sram();
    let reg = |i: usize| u32::from_le_bytes(after[0x2000 + i * 4..0x2000 + i * 4 + 4].try_into().unwrap());
    assert_eq!((reg(0), reg(1), reg(2), reg(3)), (5, 0, 1, 1), "s m h dl");
}

/// A 32 KiB MBC3 + timer + RAM + battery image (type 0x10, 8 KiB RAM) that spins.
fn mbc3_rtc_rom() -> Vec<u8> {
    use olive_core::cart::header::{NINTENDO_LOGO, header_checksum};
    let mut r = vec![0u8; 0x8000];
    r[0x100..0x104].copy_from_slice(&[0x00, 0xC3, 0x50, 0x01]);
    r[0x104..0x134].copy_from_slice(&NINTENDO_LOGO);
    r[0x147] = 0x10;
    r[0x149] = 0x02;
    r[0x14D] = header_checksum(&r);
    r[0x150..0x152].copy_from_slice(&[0x18, 0xFE]);
    r
}
