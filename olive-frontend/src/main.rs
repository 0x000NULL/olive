//! Olive: Fruit Basket No. 9, a Game Boy and Game Boy Color emulator.

mod config;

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
        run(&cli)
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

fn run(_cli: &Cli) -> Result<bool> {
    Err(anyhow!("{} has no window yet (M4); use --headless", config::APP_NAME))
}
