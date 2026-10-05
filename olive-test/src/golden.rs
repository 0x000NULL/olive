//! `tests/golden.toml` / `tests/compat.toml` schema.
//!
//! ```toml
//! [defaults]
//! frames = 600
//!
//! [[rom]]
//! path = "gb-test-roms/cpu_instrs/cpu_instrs.gb"  # relative to OLIVE_TESTS_DIR (or OLIVE_ROMS for compat)
//! check = "blargg"          # auto | blargg | blargg-mem | mooneye | image | none (default auto)
//! frames = 4000             # upper bound; blargg and mooneye checks stop as soon as the ROM reports
//! model = "cgb"             # dmg | cgb (default: from the header)
//! image = "acid2/dmg-src/img/reference-dmg.png"  # reference picture for check = "image"
//! golden = "3f2a9c1d7e5b8a04"  # optional frame hash after `frames`
//! input = [{ frame = 4, press = "A" }, { frame = 6, release = "A" }]
//! expect = "Passed"         # optional substring of the blargg text
//! milestone = "M1"          # which gate this belongs to (COMPAT grouping)
//! skip = "reason"
//! note = "free text"
//! ```

use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Defaults {
    #[serde(default = "default_frames")]
    pub frames: u32,
}

fn default_frames() -> u32 {
    600
}

impl Default for Defaults {
    fn default() -> Self {
        Defaults { frames: default_frames() }
    }
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Check {
    /// Mooneye if the ROM hits `LD B,B`, blargg if it prints a verdict on serial or writes the
    /// $A000 signature, otherwise only the golden hash.
    #[default]
    Auto,
    /// Blargg: "Passed" / "Failed" on the serial port, or the $A000 memory protocol.
    Blargg,
    /// Blargg's memory protocol only: $A001-$A003 = DE B0 61, status at $A000, text at $A004.
    BlarggMem,
    /// Mooneye: `LD B,B` breakpoint, then B C D E H L = 3 5 8 13 21 34 is a pass, all 0x42 a fail.
    Mooneye,
    /// Pixel-exact against a reference PNG after `frames`.
    Image,
    None,
}

impl std::str::FromStr for Check {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        Ok(match s {
            "auto" => Check::Auto,
            "blargg" => Check::Blargg,
            "blargg-mem" => Check::BlarggMem,
            "mooneye" => Check::Mooneye,
            "image" => Check::Image,
            "none" => Check::None,
            _ => return Err(format!("unknown check {s:?} (auto|blargg|blargg-mem|mooneye|image|none)")),
        })
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct InputStep {
    pub frame: u32,
    #[serde(default)]
    pub press: Option<String>,
    #[serde(default)]
    pub release: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct RomEntry {
    pub path: String,
    #[serde(default)]
    pub check: Check,
    #[serde(default)]
    pub golden: Option<String>,
    #[serde(default)]
    pub frames: Option<u32>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub image: Option<String>,
    #[serde(default)]
    pub input: Vec<InputStep>,
    /// Input script file (relative to the repo root), merged with `input`.
    #[serde(default)]
    pub input_file: Option<String>,
    #[serde(default)]
    pub expect: Option<String>,
    #[serde(default)]
    pub milestone: Option<String>,
    /// Display name (COMPAT tables); default: the path.
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub skip: Option<String>,
    /// Known failure: reported, but does not fail `cargo test` (COMPAT documents why).
    #[serde(default)]
    pub known_fail: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
}

impl RomEntry {
    pub fn display_name(&self) -> &str {
        self.name.as_deref().unwrap_or(&self.path)
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct GoldenFile {
    #[serde(default)]
    pub defaults: Defaults,
    #[serde(default, rename = "rom")]
    pub roms: Vec<RomEntry>,
}

impl GoldenFile {
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let text = std::fs::read_to_string(path)?;
        Ok(toml::from_str(&text)?)
    }

    pub fn frames_for(&self, e: &RomEntry) -> u32 {
        e.frames.unwrap_or(self.defaults.frames)
    }
}
