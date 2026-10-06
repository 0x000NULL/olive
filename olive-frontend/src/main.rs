//! Olive: Fruit Basket No. 9, a Game Boy and Game Boy Color emulator. The desktop player for
//! olive-core: minifb window, cpal audio, gilrs gamepads, and the GUI of the Fruit Basket
//! emulators (library, the game window with its pause and palette panels, save states,
//! settings) on the shared `fruit-basket` crates.
//!
//! Layout: `app` (screens and the game session), `ui` (basket-ui: window-resolution rendering),
//! `window` (minifb, input snapshot, full screen), `input` (the button mask), `glue` (olive-core
//! behind the generic traits), `pixels` (the four-shade palettes and the BGR555 table),
//! `debug_ui` (hotkeys, register dump, screenshots, title bar), `config` (CLI + constants).
//!
//! `--headless --frames N [--dump-screen out.png] [--serial-log out.txt] rom.gb` runs without a
//! window through the same harness code as `olive-test` (exit code 0 pass, 1 fail, 2 error);
//! `--bench N` measures the core's speed.
//!
//! Default keys: Z=A X=B RShift=Select Enter=Start arrows=D-pad; Esc pause; F5 save state; F7
//! load state; Tab fast forward (2×, on and off); P next palette; F11 full screen; F2 save
//! states; F4 reset; F6 write .sav; N frame step (paused); Backspace (held) rewind; F10 dump
//! registers; F12 screenshot. Gamepad: South=A East=B Start Select D-pad (the left stick is a
//! D-pad too). Keys and pad buttons are rebindable in Settings.

mod app;
mod brand;
mod config;
mod debug_ui;
mod glue;
mod input;
mod overlay;
mod pixels;
mod render_tests;
mod rewind;
mod screens;
mod settings;
mod window;

// the generic half of the frontend (fruit-basket), under the module names Crabapple uses
use basket_app::{audio, icon, library, pacing, prefs, saves, slots};
use basket_ui as ui;

use anyhow::{anyhow, Result};
use clap::Parser;
use config::Cli;
use olive_test::checks::{run_and_check, CheckResult};
use olive_test::golden::Check;
use olive_test::input_script::InputScript;
use std::process::ExitCode;
use std::time::Instant;

fn main() -> ExitCode {
    let cli = Cli::parse();
    let r = if cli.headless {
        headless(&cli)
    } else if cli.bench.is_some() {
        bench(&cli)
    } else {
        run(&cli).map(|_| true)
    };
    match r {
        Ok(true) => ExitCode::from(0),
        Ok(false) => ExitCode::from(1),
        Err(e) => {
            eprintln!("olive: {e:#}");
            ExitCode::from(2)
        }
    }
}

fn model(cli: &Cli) -> Result<Option<olive_core::Model>> {
    cli.model.as_deref().map(olive_test::parse_model).transpose()
}

/// `--headless`: run `--frames` frames, print the frame hash and the test-ROM verdict.
fn headless(cli: &Cli) -> Result<bool> {
    let rom = cli.rom.as_ref().ok_or_else(|| anyhow!("--headless needs a ROM"))?;
    let mut gb = olive_test::build_gb(rom, model(cli)?)?;
    let h = &gb.header;
    println!(
        "rom: {:?} mapper={:?} cgb={:?} rom_banks={} ram={} battery={} rtc={} model={:?}",
        h.title,
        h.mapper,
        h.cgb,
        h.rom_banks,
        h.ram_bytes,
        h.battery,
        h.rtc,
        gb.model()
    );
    if let Some(t) = &cli.trace {
        gb.bus.ly_stub = true;
        gb.trace = Some(Box::new(std::io::BufWriter::new(std::fs::File::create(t)?)));
    }
    let out = run_and_check(&mut gb, cli.frames, &InputScript::default(), Check::Auto, None, None)?;
    gb.trace = None;
    println!("frames={} fb_hash={:016x} {}", out.frames, out.hash, out.cpu_state);
    if let Some(p) = &cli.dump_screen {
        olive_test::write_png(p, &gb)?;
    }
    if let Some(p) = &cli.serial_log {
        std::fs::write(p, gb.serial_out())?;
    }
    match &out.check {
        CheckResult::NotChecked => {}
        c => println!("result: {} ({})", if c.passed() { "PASS" } else { "FAIL" }, c.message()),
    }
    Ok(out.passed())
}

/// `--bench N`: N frames unpaced, then fps.
fn bench(cli: &Cli) -> Result<bool> {
    let rom = cli.rom.as_ref().ok_or_else(|| anyhow!("--bench needs a ROM"))?;
    let n = cli.bench.unwrap_or(600);
    let mut gb = olive_test::build_gb(rom, model(cli)?)?;
    let t = Instant::now();
    let mut audio = Vec::new();
    for _ in 0..n {
        gb.run_frame();
        audio.clear();
        gb.drain_audio(&mut audio);
    }
    let secs = t.elapsed().as_secs_f64();
    println!(
        "{n} frames in {secs:.3} s = {:.1} fps ({:.1}x real time) fb_hash={:016x}",
        n as f64 / secs,
        n as f64 / secs / config::fps(),
        olive_test::fb_hash(gb.framebuffer())
    );
    Ok(true)
}

/// The windowed player.
fn run(cli: &Cli) -> Result<()> {
    let mut app = app::App::new(cli)?;
    let (w, h) = app.initial_window_size();
    let title = match &app.session {
        Some(s) => s.title(),
        None => config::APP_NAME.to_string(),
    };
    if app.session.is_none() {
        println!("library: {} folder(s)", app.library.folders().len());
    }
    let mut video = if cli.fullscreen { window::Video::new_fullscreen(&title, w, h)? } else { window::Video::new(&title, w, h)? };
    video.set_brand_icon(app::App::cache_dir().as_deref());
    let (vw, vh) = video.size();
    println!("window: {vw}x{vh}{}", if cli.fullscreen { " (fullscreen)" } else { "" });
    let mut pads = basket_app::pads::Gamepads::new(app.settings.ports());

    while video.is_open() && !app.quit {
        let polls = pads.poll_ports(&[&app.padmap]);
        app.rumble_supported = pads.rumble_supported();
        let input = video.gather_input(&app.keymap, &polls, Instant::now());
        app.update(&input, &video)?;
        if app.quit {
            break;
        }
        if app.fullscreen_request {
            app.fullscreen_request = false;
            let on = !video.is_fullscreen();
            if let Err(e) = video.set_fullscreen(on) {
                eprintln!("full screen: {e:#}");
            }
        }
        if app.settings_dirty {
            app.apply_settings();
            pads.set_ports(app.settings.ports());
        }
        app.render(&mut video)?;
        app.pace();
        // after the frames this pass played (fast forward plays several)
        if let Some(strength) = app.take_rumble() {
            pads.set_rumble(strength);
        }
    }
    let size = video.windowed_size();
    app.shutdown(size);
    Ok(())
}
