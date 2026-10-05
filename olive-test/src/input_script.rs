//! Scripted input: `{frame, press|release}` steps applied before the given frame runs.
//! Files are TOML: `steps = [{ frame = 4, press = "A" }, { frame = 6, release = "A" }]`.
//! Several buttons may be combined with `+` ("A+START"). A press stays held until released.

use crate::golden::InputStep;
use anyhow::{anyhow, Result};
use olive_core::button;
use serde::Deserialize;
use std::path::Path;

#[derive(Debug, Default, Deserialize)]
struct ScriptFile {
    #[serde(default)]
    steps: Vec<InputStep>,
}

#[derive(Debug, Clone, Default)]
pub struct InputScript {
    steps: Vec<InputStep>,
}

impl InputScript {
    pub fn from_steps(mut steps: Vec<InputStep>) -> Self {
        steps.sort_by_key(|s| s.frame);
        InputScript { steps }
    }

    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)?;
        let f: ScriptFile = toml::from_str(&text)?;
        Ok(Self::from_steps(f.steps))
    }

    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    pub fn into_steps(self) -> Vec<InputStep> {
        self.steps
    }

    /// Buttons held while `frame` runs.
    pub fn buttons_at(&self, frame: u32) -> Result<u8> {
        let mut m = 0u8;
        for s in self.steps.iter().take_while(|s| s.frame <= frame) {
            if let Some(k) = &s.press {
                m |= parse_buttons(k)?;
            }
            if let Some(k) = &s.release {
                m &= !parse_buttons(k)?;
            }
        }
        Ok(m)
    }
}

pub fn parse_buttons(s: &str) -> Result<u8> {
    let mut m = 0;
    for name in s.split('+') {
        let name = name.trim();
        if name.is_empty() {
            continue;
        }
        m |= button::from_name(name).ok_or_else(|| anyhow!("unknown button {name:?}"))?;
    }
    Ok(m)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presses_hold_until_released() {
        let s = InputScript::from_steps(vec![
            InputStep { frame: 10, press: Some("A+START".into()), release: None },
            InputStep { frame: 12, press: None, release: Some("A".into()) },
        ]);
        assert_eq!(s.buttons_at(9).unwrap(), 0);
        assert_eq!(s.buttons_at(10).unwrap(), button::A | button::START);
        assert_eq!(s.buttons_at(12).unwrap(), button::START);
        assert!(parse_buttons("Z").is_err());
    }
}
