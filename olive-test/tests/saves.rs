//! M6: battery saves persist across a restart, and the MBC3 clock survives one. Needs OLIVE_ROMS
//! (skips without it).
//!
//! Each game is played by input script to an in-game SAVE (tests/inputs/*-new-game-save.toml),
//! its battery bytes go through a `.sav` file, and a fresh machine boots with them:
//! - Pokemon Red: the title menu offers CONTINUE (and does not without the save).
//! - Pokemon Crystal: the same, and the clock the game set at NEW GAME (DAY 10:00) has moved on
//!   by the three hours the host clock moved while "switched off"; the game shows 12:59 on its
//!   CONTINUE screen and loads back into the bedroom without asking to reset the clock.
//!
//! The pinned frame hashes were reviewed as PNGs.

use olive_core::{Gb, Options};
use olive_test::input_script::InputScript;
use std::path::PathBuf;

const T0: i64 = 1_760_000_000;

fn rom(rel: &str) -> Option<Vec<u8>> {
    let path = olive_test::roms_dir()?.join(rel);
    if !path.exists() {
        eprintln!("skipped: {} not present", path.display());
        return None;
    }
    Some(olive_test::load_rom(&path).unwrap())
}

fn play(rom: &[u8], save: Option<&[u8]>, script: &str, frames: u32, host: i64) -> (Gb, bool) {
    let mut gb = Gb::new(rom, Options::default()).unwrap();
    if let Some(s) = save {
        assert!(gb.load_save(s), "the .sav loads");
    }
    gb.set_host_time(host);
    let sc = InputScript::load(&olive_test::repo_root().join(script)).unwrap();
    let mut dirty = false;
    let mut audio = Vec::new();
    for f in 0..frames {
        gb.set_buttons(sc.buttons_at(f).unwrap());
        gb.run_frame();
        gb.drain_audio(&mut audio);
        audio.clear();
        dirty |= gb.save_dirty();
    }
    (gb, dirty)
}

/// Write the battery bytes to a `.sav` file and read them back.
fn through_file(name: &str, gb: &Gb) -> Vec<u8> {
    let dir: PathBuf = std::env::temp_dir().join(format!("olive-saves-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = olive_test::save_path_for(&dir.join(format!("{name}.gb")));
    std::fs::write(&path, gb.save_data().expect("battery cart")).unwrap();
    let back = std::fs::read(&path).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    back
}

fn hash(gb: &Gb) -> String {
    format!("{:016x}", olive_test::fb_hash(gb.framebuffer()))
}

#[test]
fn pokemon_red_save_persists() {
    let Some(rom) = rom("gb/Pokemon - Red Version (USA, Europe) (SGB Enhanced).gb") else { return };
    let (saved, dirty) = play(&rom, None, "tests/inputs/red-new-game-save.toml", 5400, T0);
    assert!(dirty, "the game wrote its battery RAM");
    let sav = through_file("red", &saved);
    assert_eq!(sav.len(), 0x8000);

    let (fresh, _) = play(&rom, None, "tests/inputs/red-continue.toml", 1100, T0);
    let (loaded, _) = play(&rom, Some(&sav), "tests/inputs/red-continue.toml", 1100, T0);
    assert_eq!(hash(&fresh), "c379dcc214e4005b", "no save: NEW GAME / OPTION");
    assert_eq!(hash(&loaded), "c39bcca4c4d5c202", "with the save: CONTINUE / NEW GAME / OPTION");
}

#[test]
fn pokemon_crystal_save_and_clock_survive_a_restart() {
    let Some(rom) = rom("gbc/Pokemon - Crystal Version (USA, Europe) (Rev 1).gbc") else { return };
    let (saved, dirty) = play(&rom, None, "tests/inputs/crystal-new-game-save.toml", 6600, T0);
    assert!(dirty, "the game wrote its battery RAM");
    let sav = through_file("crystal", &saved);
    assert_eq!(sav.len(), 0x8000 + 48, "RAM plus the clock footer");
    let r = saved.bus.cart.rtc.as_ref().unwrap();
    assert_eq!((r.days, r.hours, r.mins, r.secs), (0, 0, 1, 50), "the clock ran with the game");

    // Switched back on three hours later (host time), to the CONTINUE menu.
    let later = T0 + 3 * 3600;
    let (menu, _) = play(&rom, Some(&sav), "tests/inputs/crystal-continue.toml", 760, later);
    let r = menu.bus.cart.rtc.as_ref().unwrap();
    assert_eq!((r.days, r.hours, r.mins, r.secs), (0, 3, 0, 12), "the cartridge clock followed the host clock");
    assert_eq!(hash(&menu), "fb858e4da80ddb73", "CONTINUE / NEW GAME / OPTION and SUNDAY DAY 12:59");

    // CONTINUE loads straight back into the bedroom: no "reset the clock" prompt.
    let (back, _) = play(&rom, Some(&sav), "tests/inputs/crystal-continue.toml", 1300, later);
    assert_eq!(hash(&back), "7b9e33efa5b756db", "back in the bedroom");
    let (back2, _) = play(&rom, Some(&sav), "tests/inputs/crystal-continue.toml", 1600, later);
    assert_eq!(hash(&back2), hash(&back), "and staying there (no clock prompt)");

}
