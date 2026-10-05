//! M5: game audio, through the core's 48 kHz output. Needs OLIVE_ROMS (skips without it).
//! Checks: the right number of samples for the emulated time (no drops, no padding), music
//! present, nothing clipped, and the high-pass filter keeps it centred.

use olive_core::{Gb, Options};

fn game(rel: &str) -> Option<Gb> {
    let path = olive_test::roms_dir()?.join(rel);
    if !path.exists() {
        eprintln!("skipped: {} not present", path.display());
        return None;
    }
    Some(Gb::new(&olive_test::load_rom(&path).unwrap(), Options::default()).unwrap())
}

fn check(rel: &str, frames: u32) {
    let Some(mut gb) = game(rel) else { return };
    let start = gb.bus.dots;
    let mut audio = Vec::new();
    for _ in 0..frames {
        gb.run_frame();
        gb.drain_audio(&mut audio);
    }
    let secs = (gb.bus.dots - start) as f64 / olive_core::CLOCK_HZ as f64;
    let want = secs * olive_core::apu::SAMPLE_RATE as f64;
    assert!((audio.len() as f64 - want).abs() <= 2.0, "{rel}: {} samples for {secs:.3} s", audio.len());
    let loud = audio.iter().filter(|s| s[0].unsigned_abs() > 1000 || s[1].unsigned_abs() > 1000).count();
    assert!(loud as f64 > audio.len() as f64 * 0.2, "{rel}: music plays ({loud} loud samples)");
    assert!(!audio.iter().any(|s| s[0] == i16::MAX || s[0] == i16::MIN || s[1] == i16::MAX || s[1] == i16::MIN), "{rel}: no clipping");
    let mean = audio.iter().map(|s| s[0] as f64).sum::<f64>() / audio.len() as f64;
    assert!(mean.abs() < 200.0, "{rel}: centred ({mean})");
}

#[test]
fn pokemon_red_title_music() {
    check("gb/Pokemon - Red Version (USA, Europe) (SGB Enhanced).gb", 1500);
}

#[test]
fn links_awakening_intro_music() {
    check("gb/Legend of Zelda, The - Link's Awakening (USA, Europe) (Rev 2).gb", 1500);
}
