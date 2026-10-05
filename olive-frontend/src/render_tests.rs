//! Review renders: `cargo test -p olive-frontend -- render` writes PNGs of every screen under
//! `target/ui-renders/` (never committed) to compare with the mocks in `docs/mocks/` by eye, and
//! checks that none is blank.
//!
//! The game window uses a real game when one is at hand: `OLIVE_ROM`, else
//! `$OLIVE_ROMS/gb/Tetris (World) (Rev 1).gb`; otherwise the test cartridge stands in.

#![cfg(test)]

use crate::config::{SCREEN_H, SCREEN_W};
use crate::pixels::Shades;
use crate::screens::game::{GameScreen, Mode, View};
use crate::settings::ScreenFit;
use crate::slots::SlotSet;
use crate::ui::{Canvas, Fonts};
use olive_core::Gb;
use std::path::PathBuf;

pub fn out_dir() -> PathBuf {
    let d = olive_test::repo_root().join("target").join("ui-renders");
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A 160x144 BGR555 test picture: diagonal colour bands that differ by `seed`.
pub fn test_frame(seed: u16) -> Vec<u16> {
    (0..SCREEN_W * SCREEN_H)
        .map(|i| {
            let (x, y) = ((i % SCREEN_W) as u16, (i / SCREEN_W) as u16);
            let r = (x / 5 + seed * 7) & 0x1F;
            let g = (y / 5 + seed * 3) & 0x1F;
            let b = ((x + y) / 10 + seed * 11) & 0x1F;
            r | g << 5 | b << 10
        })
        .collect()
}

/// Write `cv` as `target/ui-renders/<name>.png` and check it is not blank (many colours, and
/// no colour covering nearly everything).
pub fn save_and_check(name: &str, cv: &Canvas) {
    let path = out_dir().join(format!("{name}.png"));
    cv.save_png(&path).unwrap();
    let (w, h) = (cv.width() as u32, cv.height() as u32);
    let mut counts = std::collections::HashMap::new();
    for y in (0..h).step_by(3) {
        for x in (0..w).step_by(3) {
            *counts.entry(cv.pixel(x, y)).or_insert(0usize) += 1;
        }
    }
    let total: usize = counts.values().sum();
    let top = counts.values().copied().max().unwrap_or(0);
    assert!(counts.len() > 8, "{name}: only {} colours", counts.len());
    assert!(top * 100 < total * 98, "{name}: one colour covers {top} of {total} samples");
    println!("wrote {}", path.display());
}

/// The game to show: a real one when available, else the test cartridge, run for `frames`.
pub fn sample_game(frames: u32) -> (Gb, String) {
    let candidates: Vec<PathBuf> = std::env::var_os("OLIVE_ROM")
        .map(PathBuf::from)
        .into_iter()
        .chain(olive_test::roms_dir().map(|d| d.join("gb").join("Tetris (World) (Rev 1).gb")))
        .collect();
    for p in candidates {
        if let Ok(mut gb) = olive_test::build_gb(&p, None) {
            let mut audio = Vec::new();
            for f in 0..frames {
                // past the copyright and the menus with START, so the picture is a game in play
                let start = f >= 300 && f % 60 < 6 && f < 660;
                gb.set_buttons(if start { olive_core::button::START } else { 0 });
                gb.run_frame();
                audio.clear();
                gb.drain_audio(&mut audio);
            }
            return (gb, crate::app::game_title(&p));
        }
    }
    let mut gb = Gb::new(&crate::glue::tests::test_rom(0x03, 0), olive_core::Options::default()).unwrap();
    for _ in 0..frames.min(30) {
        gb.run_frame();
    }
    (gb, "Olive Test Cartridge".to_string())
}

fn slots_with_two() -> SlotSet {
    let mut set = SlotSet { slots: vec![None; 8] };
    let now = std::time::SystemTime::now();
    for (n, seed, ago) in [(1u8, 0u16, 600u64), (2, 3, 3 * 86_400)] {
        set.set(crate::slots::SlotMeta {
            slot: n,
            path: PathBuf::from(format!("game.s{n}.state")),
            frame: 1000 * n as u64,
            saved_at: now - std::time::Duration::from_secs(ago),
            play_secs: 60,
            core_ver: olive_core::STATE_VERSION,
            emulator: "test".into(),
            size: 1,
            frame_full: test_frame(seed),
            broken: None,
        });
    }
    set
}

/// The game window's four faces (and a Color game), at the 1280x800 design size.
#[test]
fn render_game_window() {
    let (gb, title) = sample_game(900);
    let slots = slots_with_two();
    let shades = Shades::PeaSoup;
    let mut s = GameScreen::new();
    let mut cv = Canvas::new(1280, 800, Fonts::new());
    let faces: [(&str, Mode, Shades); 4] = [
        ("02-playing", Mode::Playing, shades),
        ("02-paused", Mode::Paused, shades),
        ("02-palette", Mode::Palette { preview: Shades::Pocket, before: shades, every: false }, Shades::Pocket),
        ("02-resume", Mode::Resume, shades),
    ];
    for (name, mode, drawn) in faces {
        s.mode = mode;
        let lut = crate::pixels::frame_lut(gb.color_output(), drawn);
        let view = View {
            fb: gb.framebuffer(),
            lut: lut.table(),
            game: &title,
            fps: 59.73,
            color_output: gb.color_output(),
            color_mode: gb.is_color(),
            shades,
            slots: &slots,
            slot: 1,
            fast: false,
            ff_label: "2×",
            fit: ScreenFit::Integer,
            fixed_scale: None,
            sav_written: Some(std::time::SystemTime::now()),
            rtc: false,
            toast: None,
            fullscreen: false,
        };
        s.render(&mut cv, &view);
        save_and_check(name, &cv);
        if name == "02-paused" || name == "02-palette" {
            // the minimum window: 3x beside the panel
            let mut small = Canvas::new(960, 640, Fonts::new());
            s.render(&mut small, &view);
            save_and_check(&format!("{name}-960"), &small);
        }
    }
    // a Color game: no palette in the status, the panel or the foot
    let colour = Gb::new(&crate::glue::tests::test_rom(0x10, 0xC0), olive_core::Options::default()).unwrap();
    let pic = test_frame(5);
    let view = View {
        fb: &pic,
        lut: crate::pixels::color_lut(),
        game: "Colour Test",
        fps: 59.73,
        color_output: true,
        color_mode: colour.is_color(),
        shades,
        slots: &slots,
        slot: 2,
        fast: true,
        ff_label: "2×",
        fit: ScreenFit::Fill,
        fixed_scale: None,
        sav_written: None,
        rtc: true,
        toast: None,
        fullscreen: false,
    };
    s.pause();
    s.render(&mut cv, &view);
    save_and_check("02-paused-color", &cv);
}
