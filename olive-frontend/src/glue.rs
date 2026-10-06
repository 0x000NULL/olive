//! How `olive_core` plugs into the generic frontend traits.

use crate::library::{Art, Library, LibraryEntry, Platform, RomInfo};
use crate::pixels::Shades;
use crate::saves::SaveRam;
use crate::slots::{SlotFormat, Snapshot};
use anyhow::{Context, Result};
use olive_core::{CgbFlag, Gb, SCREEN_H, SCREEN_W};
use std::path::Path;

/// Olive's slot files: `GBCL`, the core's state version, a 160x144 picture in BGR555 (DMG
/// shades are converted through the palette in use when the slot was saved).
pub const GB_SLOTS: SlotFormat = SlotFormat {
    magic: *b"GBCL",
    core_version: olive_core::STATE_VERSION,
    emulator: env!("CARGO_PKG_VERSION"),
    frame_w: SCREEN_W,
    frame_h: SCREEN_H,
};

/// Where a session that quits mid-game keeps its place (`<rom>.s9.state`): past the eight
/// slots, so the slot lists never show it.
pub const RESUME_SLOT: u8 = 9;

/// The host's local wall-clock time in Unix seconds (UTC seconds plus the local offset): the
/// cartridge clock follows the computer's clock as the player reads it.
pub fn local_now() -> i64 {
    let now = chrono::Local::now();
    now.timestamp() + now.offset().local_minus_utc() as i64
}

/// A running machine as the generic save and slot code sees it, with the palette its DMG
/// picture is shown in (the traits and `Gb` are both foreign to this crate, so a local wrapper
/// carries the impls).
pub struct Machine<'a> {
    pub gb: &'a mut Gb,
    /// The frame as BGR555, made when `Snapshot::picture` first asks for it.
    picture: std::cell::OnceCell<Vec<u16>>,
    shades: Shades,
}

impl<'a> Machine<'a> {
    pub fn new(gb: &'a mut Gb, shades: Shades) -> Self {
        Machine { gb, picture: std::cell::OnceCell::new(), shades }
    }
}

impl Snapshot for Machine<'_> {
    fn save_state(&self) -> Vec<u8> {
        self.gb.save_state()
    }
    fn load_state(&mut self, body: &[u8]) -> Result<(), String> {
        self.gb.load_state(body).map_err(|e| e.to_string())
    }
    fn frame_count(&self) -> u64 {
        self.gb.frame_count()
    }
    fn picture(&self) -> &[u16] {
        self.picture.get_or_init(|| crate::pixels::frame_bgr555(self.gb.framebuffer(), self.gb.color_output(), self.shades))
    }
    /// The slot's `.png` for the Fruit Basket launcher: the frame as the screen shows it.
    fn picture_rgb(&self) -> Option<Vec<u8>> {
        Some(crate::pixels::frame_rgb(self.gb.framebuffer(), self.gb.color_output(), self.shades))
    }
}

impl SaveRam for Machine<'_> {
    fn save_dirty(&mut self) -> bool {
        self.gb.save_dirty()
    }
    fn save_data(&self) -> Option<Vec<u8>> {
        self.gb.save_data()
    }
    fn load_save(&mut self, data: &[u8]) {
        self.gb.load_save(data);
    }
}

/// The slots of `rom`.
pub fn scan_slots(rom: &Path) -> crate::slots::SlotSet {
    GB_SLOTS.scan(rom)
}

/// The game code the library and the title bar show: the CRC32 of the ROM, as 8 hex digits.
pub fn code_of(crc32: u32) -> String {
    format!("{crc32:08X}")
}

/// A Color game: the header asks for Game Boy Color features (`$0143` = `$80` or `$C0`).
pub fn is_color_flag(cgb: CgbFlag) -> bool {
    cgb != CgbFlag::DmgOnly
}

/// The library's system tag for a Game Boy game ([`GbPlatform::probe_system`]).
pub const SYSTEM_GB: &str = "gb";
/// The library's system tag for a Color game: the header's CGB flag is Enhanced or CGB only.
pub const SYSTEM_GBC: &str = "gbc";

/// The library's save id: the save memory (`battery`, `clock` = battery and MBC3 clock, or
/// `none`). The system is the library's tag ([`SYSTEM_GB`], [`SYSTEM_GBC`]), not part of it.
pub fn save_kind(battery: bool, rtc: bool) -> String {
    match (battery, rtc) {
        (true, true) => "clock",
        (true, false) => "battery",
        _ => "none",
    }
    .to_string()
}

/// A save id from v0.2.0 and earlier, which ended in `+color` for a Color game. Such an id
/// lasts until the first scan with tags re-reads the ROM; until then it still says Color.
pub fn is_color_save(save: &str) -> bool {
    save.ends_with("+color")
}

/// A library entry is a Color game: its system tag, or for an entry not yet tagged (an index
/// from before tags, until the scan re-reads it) the old `+color` save id.
pub fn is_color_entry(lib: &Library, e: &LibraryEntry) -> bool {
    match lib.system_of(&e.path) {
        SYSTEM_GBC => true,
        SYSTEM_GB => false,
        _ => is_color_save(&e.save),
    }
}

fn kind_of(save: &str) -> &str {
    save.strip_suffix("+color").unwrap_or(save)
}


/// Longer save name for the library details row.
pub fn save_name(save: &str) -> &'static str {
    match kind_of(save) {
        "battery" => "battery save",
        "clock" => "battery save and clock",
        _ => "no save",
    }
}

/// The system on a cartridge label: `GB` or `GBC`.
pub fn system_tag(lib: &Library, e: &LibraryEntry) -> &'static str {
    if is_color_entry(lib, e) { "GBC" } else { "GB" }
}

/// Frames a title capture runs (10 s of game time: past the logos, before most attract modes).
pub const CAPTURE_FRAMES: u32 = 600;

/// The library's view of the Game Boy: `.gb` / `.gbc` / `.zip` files, cartridge headers, slot
/// frames, and title captures run headless (a DMG game's capture in `shades`).
pub struct GbPlatform {
    pub shades: Shades,
}

/// A 160x144 BGR555 frame as art.
pub fn art_from_frame(fb: &[u16]) -> Art {
    Art::new(SCREEN_W, SCREEN_H, crate::pixels::bgr555_frame_rgb(&fb[..SCREEN_W * SCREEN_H]))
}

impl Platform for GbPlatform {
    fn extensions(&self) -> &'static [&'static str] {
        &["gb", "gbc", "zip"]
    }

    fn probe(&self, path: &Path) -> RomInfo {
        self.probe_system(path).0
    }

    /// The cartridge header, tagged [`SYSTEM_GBC`] for a Color game and [`SYSTEM_GB`]
    /// otherwise; an unreadable file has no tag.
    fn probe_system(&self, path: &Path) -> (RomInfo, String) {
        let rom = match olive_test::load_rom(path) {
            Ok(rom) => rom,
            Err(e) => return (RomInfo { unreadable: Some(format!("{e:#}")), ..RomInfo::default() }, String::new()),
        };
        let rom_len = rom.len() as u64;
        let gb = match Gb::new(&rom, olive_core::Options::default()) {
            Ok(g) => g,
            Err(e) => return (RomInfo { rom_len, unreadable: Some(e.to_string()), ..RomInfo::default() }, String::new()),
        };
        let h = &gb.header;
        let info = RomInfo {
            rom_len,
            code: code_of(gb.rom_crc32()),
            version: h.version,
            save: save_kind(h.battery, h.rtc),
            header_title: h.title.clone(),
            unreadable: None,
        };
        (info, if is_color_flag(h.cgb) { SYSTEM_GBC } else { SYSTEM_GB }.to_string())
    }

    fn slot_art(&self, rom: &Path) -> Option<Art> {
        GB_SLOTS.scan(rom).latest().map(|m| art_from_frame(&m.frame_full[..]))
    }

    /// Run `rom` for [`CAPTURE_FRAMES`] and write the final frame to `out` (temp file + rename).
    fn capture_title(&self, rom: &Path, out: &Path) -> Result<Art> {
        let mut gb = olive_test::build_gb(rom, None)?;
        let mut audio = Vec::new();
        for _ in 0..CAPTURE_FRAMES {
            gb.run_frame();
            audio.clear();
            gb.drain_audio(&mut audio);
        }
        let rgb = crate::pixels::frame_rgb(gb.framebuffer(), gb.color_output(), self.shades);
        if let Some(dir) = out.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        let tmp = out.with_extension("png.tmp");
        olive_test::write_rgb_png(&tmp, &rgb)?;
        std::fs::rename(&tmp, out).with_context(|| format!("renaming {}", tmp.display()))?;
        Ok(Art::new(SCREEN_W, SCREEN_H, rgb))
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::library::capture::read_png;
    use crate::library::scan::scan_collect;
    use crate::saves::SaveManager;
    use crate::slots::slot_path;
    use std::fs;
    use std::path::PathBuf;

    /// A minimal 32 KiB cartridge with a valid header. `kind` is the cartridge type byte ($00
    /// ROM only, $03 MBC1+RAM+battery, $10 MBC3+timer+RAM+battery); `cgb` the $0143 byte. The
    /// program enables the RAM and then, every pass of its loop, writes $42 to $A000 (harmless
    /// on a cartridge without RAM), bumps $C000 and writes it to BGP, so the picture changes
    /// all the time.
    pub fn test_rom(kind: u8, cgb: u8) -> Vec<u8> {
        let mut rom = vec![0u8; 0x8000];
        rom[0x100..0x104].copy_from_slice(&[0x00, 0xC3, 0x50, 0x01]); // NOP; JP $0150
        rom[0x104..0x134].copy_from_slice(&olive_core::cart::header::NINTENDO_LOGO);
        rom[0x134..0x13C].copy_from_slice(b"OLIVETST");
        rom[0x143] = cgb;
        rom[0x147] = kind;
        rom[0x148] = 0; // 32 KiB
        rom[0x149] = if kind == 0 { 0 } else { 2 }; // 8 KiB RAM
        #[rustfmt::skip]
        let code: &[u8] = &[
            0x3E, 0x0A, 0xEA, 0x00, 0x00, // LD A,$0A; LD ($0000),A   (RAM on)
            0x3E, 0x42, 0xEA, 0x00, 0xA0, // loop ($0155): LD A,$42; LD ($A000),A
            0xFA, 0x00, 0xC0, 0x3C, 0xEA, 0x00, 0xC0, // LD A,($C000); INC A; LD ($C000),A
            0xE0, 0x47,                   // LDH ($47),A   (BGP)
            0xC3, 0x55, 0x01,             // JP loop
        ];
        rom[0x150..0x150 + code.len()].copy_from_slice(code);
        rom[0x14D] = olive_core::cart::header::header_checksum(&rom);
        rom
    }

    fn temp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("olive-glue-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn gb(rom: &[u8]) -> Gb {
        Gb::new(rom, olive_core::Options::default()).unwrap()
    }

    #[test]
    fn slot_format_is_gbcl_and_resume_is_slot_9() {
        assert_eq!(&GB_SLOTS.magic, b"GBCL");
        assert_eq!(GB_SLOTS.core_version, olive_core::STATE_VERSION);
        assert_eq!((GB_SLOTS.frame_w, GB_SLOTS.frame_h), (160, 144));
        assert_eq!(GB_SLOTS.emulator, env!("CARGO_PKG_VERSION"));
        assert_eq!(RESUME_SLOT, 9);
        assert!(RESUME_SLOT as usize > crate::slots::SLOTS, "outside the eight slots");
        let p = slot_path(Path::new("C:/Games/Tetris (World).gb"), RESUME_SLOT);
        assert_eq!(p, PathBuf::from("C:/Games/Tetris (World).s9.state"));
    }

    #[test]
    fn probes_good_tiny_and_broken_roms() {
        let dir = temp_dir("probe");
        fs::write(dir.join("Loop Test (World).gb"), test_rom(0x03, 0)).unwrap();
        fs::write(dir.join("Colour Test (World).gbc"), test_rom(0x10, 0xC0)).unwrap();
        fs::write(dir.join("Tiny.gb"), [0u8; 16]).unwrap();
        fs::write(dir.join("Broken (USA).zip"), b"PK\x03\x04 not really a zip").unwrap();
        fs::write(dir.join("ZZZZ.zip.txt"), b"ignored").unwrap();
        let got = scan_collect(std::slice::from_ref(&dir), &[], &GbPlatform { shades: Shades::PeaSoup });
        assert_eq!(got.len(), 4, "{got:?}");
        let good = got.iter().find(|e| e.title == "Loop Test").expect("the good ROM");
        assert_eq!((good.subtitle.as_str(), good.rom_len, good.save.as_str()), ("World", 0x8000, "battery"));
        assert_eq!(good.code, code_of(gb(&test_rom(0x03, 0)).rom_crc32()));
        let colour = got.iter().find(|e| e.title == "Colour Test").expect("the Color ROM");
        assert_eq!(colour.save, "clock", "no +color suffix: the system is the library's tag");
        let p = GbPlatform { shades: Shades::PeaSoup };
        assert_eq!(p.probe_system(&dir.join("Colour Test (World).gbc")).1, SYSTEM_GBC);
        assert_eq!(p.probe_system(&dir.join("Loop Test (World).gb")).1, SYSTEM_GB);
        assert_eq!(p.probe_system(&dir.join("Tiny.gb")).1, "", "an unreadable file has no tag");
        assert_eq!(p.probe(&dir.join("Loop Test (World).gb")), p.probe_system(&dir.join("Loop Test (World).gb")).0);
        let tiny = got.iter().find(|e| e.title == "Tiny.gb").expect("too small is listed, unreadable");
        assert!(tiny.unreadable.is_some());
        let bad = got.iter().find(|e| e.title == "Broken (USA).zip").expect("bad zip is listed, unreadable");
        assert!(bad.unreadable.is_some());
        let _ = fs::remove_dir_all(&dir);
    }

    /// The library tabs come from the scan's tags; a v0.2.0 library (index only, `+color` save
    /// ids) still shows its Color games as Color until the scan re-reads them, then heals.
    #[test]
    fn library_tags_and_old_color_ids() {
        let dir = temp_dir("tags");
        let cache = temp_dir("tags-cache");
        fs::write(dir.join("Loop Test (World).gb"), test_rom(0x03, 0)).unwrap();
        fs::write(dir.join("Colour Test (World).gbc"), test_rom(0x10, 0x80)).unwrap();
        let platform = std::sync::Arc::new(GbPlatform { shades: Shades::PeaSoup });
        let mut lib = Library::new(vec![dir.clone()], Some(cache.clone()), platform.clone());
        let t0 = std::time::Instant::now();
        while lib.is_scanning() || lib.entries().len() < 2 {
            lib.poll();
            assert!(t0.elapsed().as_secs() < 30, "scan timed out");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let colour = dir.join("Colour Test (World).gbc");
        assert_eq!(lib.system_of(&colour), SYSTEM_GBC);
        assert_eq!(lib.system_of(&dir.join("Loop Test (World).gb")), SYSTEM_GB);
        assert_eq!(lib.systems(), vec![SYSTEM_GB, SYSTEM_GBC]);
        let titles = |s: Option<&str>| lib.entries_in(s).map(|e| e.title.clone()).collect::<Vec<_>>();
        assert_eq!(titles(Some(SYSTEM_GBC)), vec!["Colour Test"]);
        assert_eq!(titles(Some(SYSTEM_GB)), vec!["Loop Test"]);
        assert_eq!(titles(None).len(), 2);
        let e = lib.entry(&colour).unwrap();
        assert!(is_color_entry(&lib, e) && e.save == "clock");
        assert_eq!(system_tag(&lib, e), "GBC");

        // an untagged v0.2.0 entry: the old save id still says which system
        let mut old = e.clone();
        old.save = "battery+color".into();
        let fixed = Library::from_entries(vec![dir.clone()], vec![old]);
        let e = &fixed.entries()[0];
        assert_eq!(fixed.system_of(&e.path), "");
        assert!(is_color_entry(&fixed, e));
        assert_eq!((system_tag(&fixed, e), save_name(&e.save)), ("GBC", "battery save"));
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&cache);
    }

    #[test]
    fn save_round_trip_through_core() {
        let d = temp_dir("sav");
        let sav = d.join("test.sav");
        let rom = test_rom(0x03, 0);
        let mut g = gb(&rom);
        let mut mgr = SaveManager::new(sav.clone());
        assert!(!mgr.load(&mut Machine::new(&mut g, Shades::PeaSoup)).unwrap(), "no save yet");
        g.run_frame();
        mgr.poll(&mut Machine::new(&mut g, Shades::PeaSoup));
        assert!(mgr.is_pending(), "the program wrote the cartridge RAM");
        assert!(mgr.flush(&mut Machine::new(&mut g, Shades::PeaSoup)).unwrap());
        let on_disk = fs::read(&sav).unwrap();
        assert_eq!((on_disk.len(), on_disk[0]), (8192, 0x42));
        let mut fresh = gb(&rom);
        assert!(SaveManager::new(sav.clone()).load(&mut Machine::new(&mut fresh, Shades::PeaSoup)).unwrap());
        assert!(!fresh.save_dirty(), "loading does not dirty the cart");
        assert_eq!(fresh.save_data().unwrap()[0], 0x42);
        let mut plain = gb(&test_rom(0x00, 0));
        assert!(!SaveManager::new(d.join("none.sav")).force_write(&mut Machine::new(&mut plain, Shades::PeaSoup)).unwrap(), "no battery, nothing to write");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_clock_save_keeps_its_footer_byte_for_byte() {
        let d = temp_dir("rtc");
        let sav = d.join("clock.sav");
        let rom = test_rom(0x10, 0);
        let mut g = gb(&rom);
        g.set_host_time(1_790_000_000);
        g.run_frame();
        let mut mgr = SaveManager::new(sav.clone());
        assert!(mgr.force_write(&mut Machine::new(&mut g, Shades::PeaSoup)).unwrap());
        let on_disk = fs::read(&sav).unwrap();
        assert_eq!(on_disk, g.save_data().unwrap(), "exactly the core's bytes");
        assert!(on_disk.len() > 8192, "RAM plus the clock footer");
        let mut back = gb(&rom);
        assert!(mgr.load(&mut Machine::new(&mut back, Shades::PeaSoup)).unwrap());
        assert_eq!(back.save_data().unwrap(), on_disk, "loads back unchanged");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn slot_art_is_the_newest_slot_frame() {
        let dir = temp_dir("slotart");
        let rom = dir.join("g.gb");
        let p = GbPlatform { shades: Shades::PeaSoup };
        assert!(p.slot_art(&rom).is_none());
        let fb = vec![0x001Fu16; SCREEN_W * SCREEN_H];
        fs::write(slot_path(&rom, 3), GB_SLOTS.encode(10, 100, 5, &fb, b"body")).unwrap();
        let art = p.slot_art(&rom).expect("slot 3 has a frame");
        assert_eq!(&art.rgb[..3], &[0xFF, 0, 0]);
    }

    #[test]
    fn slots_round_trip_a_real_machine() {
        use crate::slots::SlotError;
        let rom = temp_dir("slots-rt").join("game.gb");
        let mut g = gb(&test_rom(0x00, 0));
        for _ in 0..3 {
            g.run_frame();
        }
        let frame = g.frame_count();
        let meta = GB_SLOTS.save(&Machine::new(&mut g, Shades::Pocket), &rom, 2, 458).unwrap();
        assert_eq!((meta.slot, meta.frame, meta.play_secs), (2, frame, 458));
        assert!(meta.broken.is_none());
        assert_eq!(meta.core_ver, olive_core::STATE_VERSION);
        assert_eq!(meta.frame_full, crate::pixels::frame_bgr555(g.framebuffer(), false, Shades::Pocket), "the picture is BGR555 in the palette");
        assert_eq!(slot_path(&rom, 2).file_name().unwrap(), "game.s2.state");
        // the launcher's picture beside it: the same frame, as the screen shows it
        let pic = read_png(&rom.with_file_name("game.s2.png")).expect("slot picture");
        assert_eq!((pic.w, pic.h), (SCREEN_W, SCREEN_H));
        assert_eq!(pic.rgb, crate::pixels::frame_rgb(g.framebuffer(), false, Shades::Pocket));
        for _ in 0..5 {
            g.run_frame();
        }
        assert_ne!(g.frame_count(), frame);
        let m2 = GB_SLOTS.load(&mut Machine::new(&mut g, Shades::Pocket), &rom, 2).unwrap();
        assert_eq!((g.frame_count(), m2.frame), (frame, frame));
        // a future core version is listed, not loaded
        let mut bytes = GB_SLOTS.encode(10, 0, 1, &vec![0u16; SCREEN_W * SCREEN_H], &g.save_state());
        bytes[32..36].copy_from_slice(&(olive_core::STATE_VERSION + 1).to_le_bytes());
        fs::write(slot_path(&rom, 3), &bytes).unwrap();
        assert!(GB_SLOTS.read_meta(&rom, 3).unwrap().broken.unwrap().contains("state format"));
        fs::write(slot_path(&rom, 4), b"nonsense").unwrap();
        assert!(matches!(GB_SLOTS.load(&mut Machine::new(&mut g, Shades::Pocket), &rom, 4), Err(SlotError::Corrupt(_))));
        // another emulator's magic is corrupt, not ours
        let mut other = GB_SLOTS.encode(10, 0, 1, &vec![0u16; SCREEN_W * SCREEN_H], b"x");
        other[0..4].copy_from_slice(b"NESL");
        fs::write(slot_path(&rom, 5), &other).unwrap();
        assert!(matches!(GB_SLOTS.read_meta(&rom, 5), Err(SlotError::Corrupt(_))));
    }

    #[test]
    fn colour_frames_go_into_slots_unchanged() {
        let rom = temp_dir("slots-colour").join("colour.gbc");
        let mut g = gb(&test_rom(0x00, 0xC0));
        g.run_frame();
        assert!(g.color_output());
        let meta = GB_SLOTS.save(&Machine::new(&mut g, Shades::Paper), &rom, 1, 1).unwrap();
        assert_eq!(meta.frame_full, g.framebuffer().iter().map(|p| p & 0x7FFF).collect::<Vec<_>>());
    }

    #[test]
    fn codes_and_save_names() {
        assert_eq!(code_of(0x3337_EC46), "3337EC46");
        assert_eq!(code_of(0xAB), "000000AB");
        assert_eq!((save_kind(true, false), save_kind(false, false), save_kind(true, true)), ("battery".to_string(), "none".to_string(), "clock".to_string()));
        // v0.2.0 ids carried "+color"; they read the same until the scan replaces them
        assert_eq!(save_name("battery+color"), "battery save");
        assert_eq!((save_name("clock"), save_name("none+color"), save_name("??")), ("battery save and clock", "no save", "no save"));
        assert!(is_color_save("battery+color") && !is_color_save("battery"));
        assert!(is_color_flag(CgbFlag::Enhanced) && is_color_flag(CgbFlag::CgbOnly) && !is_color_flag(CgbFlag::DmgOnly));
    }

    #[test]
    fn local_time_is_utc_plus_the_offset() {
        let now = chrono::Local::now();
        let want = now.timestamp() + now.offset().local_minus_utc() as i64;
        assert!((local_now() - want).abs() <= 1);
    }

    /// A No-Intro style `.zip` launched as `{rom}`: it loads, and the save, the slot files, the
    /// launcher's slot picture and its cover are all named by the zip's stem.
    #[test]
    fn a_zipped_rom_names_everything_by_its_stem() {
        use std::io::Write;
        let dir = temp_dir("zip-stem");
        let rom = dir.join("Tetris (World) (Rev 1).zip");
        let mut zw = zip::ZipWriter::new(fs::File::create(&rom).unwrap());
        let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        zw.start_file("Tetris (World) (Rev 1).gb", opts).unwrap();
        zw.write_all(&test_rom(0x03, 0)).unwrap();
        zw.finish().unwrap();
        let mut g = olive_test::build_gb(&rom, None).expect("the .gb inside the zip");
        g.run_frame();
        GB_SLOTS.save(&Machine::new(&mut g, Shades::PeaSoup), &rom, 2, 1).unwrap();
        let name = |p: PathBuf| p.file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(name(slot_path(&rom, 2)), "Tetris (World) (Rev 1).s2.state");
        assert!(dir.join("Tetris (World) (Rev 1).s2.png").is_file(), "the slot picture");
        assert_eq!(name(olive_test::save_path_for(&rom)), "Tetris (World) (Rev 1).sav");
        let captures = dir.join("cache").join("captures");
        let cover = crate::library::capture::cover_path(&captures, &rom);
        assert_eq!(cover, dir.join("cache").join("covers").join("Tetris (World) (Rev 1).png"));
        let capture = captures.join("title.png");
        GbPlatform { shades: Shades::PeaSoup }.capture_title(&rom, &capture).expect("title capture of the zip");
        crate::library::capture::write_cover(&captures, &rom, &capture);
        assert!(cover.is_file(), "the cover");
        let _ = fs::remove_dir_all(&dir);
    }
}
