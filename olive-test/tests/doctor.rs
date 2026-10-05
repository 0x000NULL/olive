//! M1: the per-instruction trace of each blargg cpu_instrs single (DMG, LY stubbed to 0x90)
//! equals Gameboy Doctor's truth log, line for line. The logs are streamed out of their zips and
//! compared as the emulator writes, so nothing large is held in memory.
//!
//! One documented divergence: the truth logs read IF ($FF0F) with bits 5-7 clear, while hardware
//! reads them as 1 (Pan Docs; Mooneye `if_ie_registers` and `unused_hwio` check it). Right after
//! the first `LDH A,($0F)`, a line that differs only by A having exactly those bits set is
//! accepted (the value also travels through PUSH AF / POP AF).

use olive_core::{Gb, Model, Options};
use std::io::{BufRead, BufReader, Read, Write};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Diff {
    line: u64,
    mismatch: Option<(u64, String, String)>,
}

/// A trace sink that checks each line against the truth log as it is written.
struct Compare {
    truth: Box<dyn BufRead + Send>,
    prev: String,
    /// The ROM has read IF: from here on A may carry its unused bits.
    if_taint: bool,
    pending: Vec<u8>,
    diff: Arc<Mutex<Diff>>,
}

impl Write for Compare {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.pending.extend_from_slice(buf);
        while let Some(nl) = self.pending.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = self.pending.drain(..=nl).collect();
            let mut d = self.diff.lock().unwrap();
            if d.mismatch.is_some() {
                continue;
            }
            let mut want = String::new();
            if self.truth.read_line(&mut want)? == 0 {
                // Past the end of the truth log: the rest is not compared.
                continue;
            }
            d.line += 1;
            let got = String::from_utf8_lossy(&line[..line.len() - 1]).to_string();
            let want_t = want.trim_end();
            self.if_taint |= self.prev.contains("PCMEM:F0,0F,");
            let tolerated = self.if_taint && a_differs_by_if_bits(want_t, &got);
            if got != want_t && !tolerated {
                let n = d.line;
                d.mismatch = Some((n, want_t.to_string(), got));
            }
            self.prev = want_t.to_string();
        }
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The only difference is A with IF's unused bits 5-7 set.
fn a_differs_by_if_bits(want: &str, got: &str) -> bool {
    let a = |l: &str| u8::from_str_radix(l.get(2..4)?, 16).ok();
    want != got && want.get(4..) == got.get(4..) && matches!((a(want), a(got)), (Some(w), Some(g)) if w & 0xE0 == 0 && g == w | 0xE0)
}

#[test]
fn cpu_instrs_traces_match_gameboy_doctor() {
    let Some(dir) = olive_test::tests_dir() else {
        assert!(!olive_test::tests_required(), "OLIVE_TESTS_DIR is not set and OLIVE_TESTS_REQUIRED=1");
        eprintln!("skipped: OLIVE_TESTS_DIR not set");
        return;
    };
    let singles = dir.join("gb-test-roms/cpu_instrs/individual");
    let truth = dir.join("gameboy-doctor/truth/zipped/cpu_instrs");
    let mut roms: Vec<_> = std::fs::read_dir(&singles).expect("cpu_instrs singles").map(|e| e.unwrap().path()).collect();
    roms.sort();
    assert_eq!(roms.len(), 11);
    let mut failures = Vec::new();
    for (i, rom) in roms.iter().enumerate() {
        let n = i + 1;
        let zip = std::fs::read(truth.join(format!("{n}.zip"))).expect("truth zip");
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(zip)).unwrap();
        let mut text = Vec::new();
        archive.by_index(0).unwrap().read_to_end(&mut text).unwrap();
        let diff = Arc::new(Mutex::new(Diff::default()));
        let mut gb = Gb::new(&std::fs::read(rom).unwrap(), Options { model: Some(Model::Dmg) }).unwrap();
        gb.bus.ly_stub = true;
        gb.trace = Some(Box::new(Compare { prev: String::new(), if_taint: false, truth: Box::new(BufReader::new(std::io::Cursor::new(text))), pending: Vec::new(), diff: diff.clone() }));
        for _ in 0..3000 {
            gb.run_frame();
            let text = String::from_utf8_lossy(gb.serial_out());
            if text.contains("Passed") || text.contains("Failed") || diff.lock().unwrap().mismatch.is_some() {
                break;
            }
        }
        gb.trace = None;
        let d = diff.lock().unwrap();
        match &d.mismatch {
            Some((line, want, got)) => failures.push(format!("{}: line {line}\n  want {want}\n  got  {got}", rom.display())),
            None => eprintln!("{}: {} lines identical", rom.display(), d.line),
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
