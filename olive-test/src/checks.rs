//! Pass/fail strategies for test ROMs, and the shared "run one manifest entry" routine.
//!
//! - Blargg (serial): the ROMs print their results over the link port; "Passed" or "Failed"
//!   ends a test.
//! - Blargg (memory): $A001-$A003 hold DE B0 61 once the test has started; $A000 is the status
//!   ($80 running, below $80 the result, 0 = passed); a NUL-terminated message starts at $A004.
//! - Mooneye: the test ends with `LD B,B`; B C D E H L = 3 5 8 13 21 34 means passed, 0x42 in
//!   each means failed.
//! - Image: the picture after `frames` must equal a reference PNG pixel for pixel.

use crate::golden::{Check, GoldenFile, RomEntry};
use crate::input_script::InputScript;
use crate::{cpu_state_line, fb_hash, picture_rgb};
use anyhow::{anyhow, Result};
use olive_core::{Gb, Options};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct RunOutcome {
    pub frames: u32,
    pub hash: u64,
    pub cpu_state: String,
    pub check: CheckResult,
    pub golden_ok: Option<bool>,
    pub serial: String,
}

impl RunOutcome {
    pub fn passed(&self) -> bool {
        self.check.passed() && self.golden_ok != Some(false)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckResult {
    NotChecked,
    Pass(String),
    Fail(String),
}

impl CheckResult {
    pub fn passed(&self) -> bool {
        !matches!(self, CheckResult::Fail(_))
    }
    pub fn message(&self) -> &str {
        match self {
            CheckResult::NotChecked => "",
            CheckResult::Pass(s) | CheckResult::Fail(s) => s,
        }
    }
}

/// Blargg memory status, if the signature is present.
pub fn blargg_mem_status(gb: &Gb) -> Option<u8> {
    if gb.peek(0xA001) == 0xDE && gb.peek(0xA002) == 0xB0 && gb.peek(0xA003) == 0x61 { Some(gb.peek(0xA000)) } else { None }
}

pub fn blargg_mem_text(gb: &Gb) -> String {
    let mut s = Vec::new();
    for a in 0xA004u16..0xBFFF {
        let b = gb.peek(a);
        if b == 0 {
            break;
        }
        s.push(b);
    }
    String::from_utf8_lossy(&s).trim().to_string()
}

pub fn serial_text(gb: &Gb) -> String {
    String::from_utf8_lossy(gb.serial_out()).to_string()
}

/// The serial verdict once the ROM has printed one.
fn serial_verdict(text: &str) -> Option<bool> {
    if text.contains("Failed") {
        Some(false)
    } else if text.contains("Passed") {
        Some(true)
    } else {
        None
    }
}

fn mooneye_verdict(gb: &Gb) -> Option<CheckResult> {
    if !gb.cpu.hit_ld_b_b {
        return None;
    }
    let c = &gb.cpu;
    let regs = [c.b, c.c, c.d, c.e, c.h, c.l];
    Some(if regs == [3, 5, 8, 13, 21, 34] {
        CheckResult::Pass("Fibonacci registers".into())
    } else if regs == [0x42; 6] {
        CheckResult::Fail("0x42 registers (test reported failure)".into())
    } else {
        CheckResult::Fail(format!("unexpected registers at LD B,B: B={:02X} C={:02X} D={:02X} E={:02X} H={:02X} L={:02X}", regs[0], regs[1], regs[2], regs[3], regs[4], regs[5]))
    })
}

/// Resolve a manifest path: absolute, relative to `base` (OLIVE_TESTS_DIR or OLIVE_ROMS), or
/// relative to the repo root.
pub fn resolve_path(p: &str, base: Option<&Path>) -> Result<PathBuf> {
    let path = Path::new(p);
    if path.is_absolute() && path.exists() {
        return Ok(path.to_path_buf());
    }
    if let Some(dir) = base {
        let c = dir.join(path);
        if c.exists() {
            return Ok(c);
        }
    }
    let c = crate::repo_root().join(path);
    if c.exists() {
        return Ok(c);
    }
    Err(anyhow!("not found: {p} (base {:?})", base))
}

/// Run up to `frames` frames applying `script`, then evaluate `check`. Blargg and Mooneye
/// ROMs stop as soon as they report.
pub fn run_and_check(gb: &mut Gb, frames: u32, script: &InputScript, check: Check, expect: Option<&str>, image: Option<&[u8]>) -> Result<RunOutcome> {
    run_and_check_capture(gb, frames, script, check, expect, image, None)
}

/// `run_and_check`, appending every audio sample to `capture` when given.
pub fn run_and_check_capture(
    gb: &mut Gb,
    frames: u32,
    script: &InputScript,
    check: Check,
    expect: Option<&str>,
    image: Option<&[u8]>,
    mut capture: Option<&mut Vec<[i16; 2]>>,
) -> Result<RunOutcome> {
    let mut ran = 0;
    let mut verdict: Option<CheckResult> = None;
    let mut audio = Vec::new();
    for f in 0..frames {
        if !script.is_empty() {
            gb.set_buttons(script.buttons_at(f)?);
        }
        gb.run_frame();
        audio.clear();
        gb.drain_audio(&mut audio);
        if let Some(c) = capture.as_deref_mut() {
            c.extend_from_slice(&audio);
        }
        ran = f + 1;
        verdict = match check {
            Check::Mooneye => mooneye_verdict(gb),
            Check::Blargg => blargg_verdict(gb, expect),
            Check::BlarggMem => blargg_mem_verdict(gb, expect),
            Check::Auto => mooneye_verdict(gb).or_else(|| blargg_verdict(gb, expect)),
            Check::Image | Check::None => None,
        };
        if verdict.is_some() {
            break;
        }
    }
    let check_result = match (check, verdict) {
        (_, Some(v)) => v,
        (Check::Image, None) => {
            let want = image.ok_or_else(|| anyhow!("check = \"image\" needs `image`"))?;
            let got = picture_rgb(gb);
            let diff = got.chunks(3).zip(want.chunks(3)).filter(|(a, b)| a != b).count();
            if diff == 0 { CheckResult::Pass("matches the reference".into()) } else { CheckResult::Fail(format!("{diff} pixels differ from the reference")) }
        }
        (Check::Mooneye, None) => CheckResult::Fail(format!("no LD B,B after {ran} frames")),
        (Check::Blargg, None) => CheckResult::Fail(format!("no verdict after {ran} frames: {:?}", serial_text(gb).trim())),
        (Check::BlarggMem, None) => CheckResult::Fail(format!("no result after {ran} frames (status {:?}): {}", blargg_mem_status(gb), blargg_mem_text(gb))),
        (Check::Auto | Check::None, None) => CheckResult::NotChecked,
    };
    Ok(RunOutcome { frames: ran, hash: fb_hash(gb.framebuffer()), cpu_state: cpu_state_line(gb), check: check_result, golden_ok: None, serial: serial_text(gb) })
}

fn with_expect(text: String, expect: Option<&str>) -> CheckResult {
    match expect {
        Some(e) if !text.contains(e) => CheckResult::Fail(format!("passed but text lacks {e:?}: {text}")),
        _ => CheckResult::Pass(text),
    }
}

fn blargg_verdict(gb: &Gb, expect: Option<&str>) -> Option<CheckResult> {
    let text = serial_text(gb);
    match serial_verdict(&text) {
        Some(true) => Some(with_expect(text.trim().to_string(), expect)),
        Some(false) => Some(CheckResult::Fail(text.trim().to_string())),
        None => blargg_mem_verdict(gb, expect),
    }
}

fn blargg_mem_verdict(gb: &Gb, expect: Option<&str>) -> Option<CheckResult> {
    match blargg_mem_status(gb) {
        None | Some(0x80) => None,
        Some(0) => Some(with_expect(blargg_mem_text(gb), expect)),
        Some(s) => Some(CheckResult::Fail(format!("status ${s:02X}: {}", blargg_mem_text(gb)))),
    }
}

/// Where a manifest's relative paths resolve.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Base {
    Tests,
    Roms,
}

impl Base {
    pub fn dir(self) -> Option<PathBuf> {
        match self {
            Base::Tests => crate::tests_dir(),
            Base::Roms => crate::roms_dir(),
        }
    }
}

/// Run one manifest entry end to end.
pub fn run_entry(file: &GoldenFile, e: &RomEntry, base: Base) -> Result<RunOutcome> {
    let dir = base.dir();
    let path = resolve_path(&e.path, dir.as_deref())?;
    let model = e.model.as_deref().map(crate::parse_model).transpose()?;
    let rom = crate::load_rom(&path)?;
    let mut gb = Gb::new(&rom, Options { model }).map_err(|err| anyhow!("{err}"))?;
    let mut steps = e.input.clone();
    if let Some(f) = &e.input_file {
        steps.extend(InputScript::load(&crate::repo_root().join(f))?.into_steps());
    }
    let script = InputScript::from_steps(steps);
    let image = match &e.image {
        Some(p) => Some(crate::read_png_rgb(&resolve_path(p, dir.as_deref())?)?),
        None => None,
    };
    let mut out = run_and_check(&mut gb, file.frames_for(e), &script, e.check, e.expect.as_deref(), image.as_deref())?;
    if let Some(g) = &e.golden {
        let want = u64::from_str_radix(g.trim_start_matches("0x"), 16).map_err(|_| anyhow!("bad golden {g:?}"))?;
        out.golden_ok = Some(want == out.hash);
    }
    Ok(out)
}
