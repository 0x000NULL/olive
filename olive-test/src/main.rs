//! `olive-test`: run one test ROM, or a whole manifest, headless.
//!
//!     olive-test run ROM [--frames N] [--check C] [--model dmg|cgb] [--png out.png] [--trace out.log]
//!     olive-test suite [--manifest tests/golden.toml] [--filter TEXT] [--write-compat]
//!
//! Exit codes: 0 pass, 1 fail, 2 error.

use anyhow::Result;
use clap::{Parser, Subcommand};
use olive_test::checks::Base;
use olive_test::compat;
use olive_test::golden::{Check, GoldenFile};
use olive_test::input_script::InputScript;
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Parser)]
#[command(name = "olive-test", about = "Olive's headless test-ROM harness", version)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Run one ROM.
    Run {
        rom: PathBuf,
        #[arg(long, default_value_t = 600)]
        frames: u32,
        #[arg(long, default_value = "auto")]
        check: Check,
        #[arg(long)]
        model: Option<String>,
        /// Reference PNG for --check image.
        #[arg(long)]
        image: Option<PathBuf>,
        /// Write the last frame as a PNG.
        #[arg(long)]
        png: Option<PathBuf>,
        /// Write a Gameboy Doctor trace (LY reads 0x90, as the truth logs assume).
        #[arg(long)]
        trace: Option<PathBuf>,
        /// Input script (TOML `steps`, see input_script.rs).
        #[arg(long)]
        input: Option<PathBuf>,
        /// Write the audio of the run as a 48 kHz stereo WAV.
        #[arg(long)]
        wav: Option<PathBuf>,
    },
    /// Run a manifest and print (optionally write) the table.
    Suite {
        #[arg(long)]
        manifest: Option<PathBuf>,
        /// Paths are relative to OLIVE_ROMS instead of OLIVE_TESTS_DIR (the compat manifest).
        #[arg(long)]
        roms: bool,
        #[arg(long)]
        filter: Option<String>,
        /// Rewrite the generated block in docs/COMPAT.md (both manifests).
        #[arg(long)]
        write_compat: bool,
    },
}

fn main() -> ExitCode {
    match run() {
        Ok(true) => ExitCode::from(0),
        Ok(false) => ExitCode::from(1),
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::from(2)
        }
    }
}

fn run() -> Result<bool> {
    let cli = Cli::parse();
    match cli.cmd {
        Cmd::Run { rom, frames, check, model, image, png, trace, input, wav } => {
            let model = model.as_deref().map(olive_test::parse_model).transpose()?;
            let mut gb = olive_test::build_gb(&rom, model)?;
            if let Some(t) = &trace {
                gb.bus.ly_stub = true;
                gb.trace = Some(Box::new(std::io::BufWriter::new(std::fs::File::create(t)?)));
            }
            let image = image.map(|p| olive_test::read_png_rgb(&p)).transpose()?;
            let script = input.map(|p| InputScript::load(&p)).transpose()?.unwrap_or_default();
            let mut audio = Vec::new();
            let capture = wav.as_ref().map(|_| &mut audio);
            let out = olive_test::checks::run_and_check_capture(&mut gb, frames, &script, check, None, image.as_deref(), capture)?;
            if let Some(p) = &wav {
                olive_test::write_wav(p, &audio, olive_core::apu::SAMPLE_RATE)?;
            }
            gb.trace = None;
            if let Some(p) = &png {
                olive_test::write_png(p, &gb)?;
            }
            println!("frames={} fb_hash={:016x} {}", out.frames, out.hash, out.cpu_state);
            if !out.serial.trim().is_empty() {
                println!("serial: {}", out.serial.trim());
            }
            println!("check: {:?}", out.check);
            Ok(out.passed())
        }
        Cmd::Suite { manifest, roms, filter, write_compat } => {
            let root = olive_test::repo_root();
            if write_compat {
                let mut body = String::new();
                let mut ok = true;
                for (file, base, title) in [("tests/golden.toml", Base::Tests, "Test ROMs"), ("tests/compat.toml", Base::Roms, "Games")] {
                    let g = GoldenFile::load(&root.join(file))?;
                    let r = compat::run_manifest(&g, base, filter.as_deref());
                    ok &= compat::failures(&r).is_empty();
                    body.push_str(&compat::render(&r, title));
                    body.push('\n');
                }
                compat::write_block(&root.join("docs/COMPAT.md"), body.trim_end())?;
                println!("{body}");
                return Ok(ok);
            }
            let base = if roms { Base::Roms } else { Base::Tests };
            let path = manifest.unwrap_or_else(|| root.join(if roms { "tests/compat.toml" } else { "tests/golden.toml" }));
            let g = GoldenFile::load(&path)?;
            let r = compat::run_manifest(&g, base, filter.as_deref());
            for x in &r {
                println!("{:<10} {}  {}", x.status.word(), x.entry.path, x.detail);
            }
            println!("\n{}", compat::render(&r, "Results"));
            Ok(compat::failures(&r).is_empty())
        }
    }
}
