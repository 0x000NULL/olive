//! Hotkeys and the debug actions behind them (register dump, screenshot, title bar text).

use anyhow::Result;
use minifb::Key;
use olive_core::Gb;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Hotkey {
    /// Esc (or Pause): open/close the pause panel (pauses the game)
    Pause,
    /// N (while paused)
    FrameStep,
    /// F10
    DumpIo,
    /// F12
    Screenshot,
    /// F6: write the battery save now
    SaveNow,
    /// F5: save the current slot
    SaveState,
    /// F7: load the current slot
    LoadState,
    /// F2: the save states screen
    SaveStates,
    /// F4: power-cycle (the battery save and the clock stay)
    Reset,
    /// Backspace, held: play backwards through the last seconds (Settings › Rewind)
    Rewind,
    /// P: the next palette for this Game Boy game
    NextPalette,
    /// F11: full screen on and off
    FullScreen,
}

/// Default hotkeys; `HotkeyMap` carries the live (rebindable) copy.
pub const HOTKEYS: &[(Key, Hotkey)] = &[
    (Key::Escape, Hotkey::Pause),
    (Key::Pause, Hotkey::Pause),
    (Key::N, Hotkey::FrameStep),
    (Key::F10, Hotkey::DumpIo),
    (Key::F12, Hotkey::Screenshot),
    (Key::F6, Hotkey::SaveNow),
    (Key::F5, Hotkey::SaveState),
    (Key::F7, Hotkey::LoadState),
    (Key::F2, Hotkey::SaveStates),
    (Key::F4, Hotkey::Reset),
    (Key::Backspace, Hotkey::Rewind),
    (Key::P, Hotkey::NextPalette),
    (Key::F11, Hotkey::FullScreen),
];

/// Live hotkey bindings (Settings can change them).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HotkeyMap {
    pub keys: Vec<(Key, Hotkey)>,
    /// Fast-forward on and off (a toggle).
    pub fast_forward: Key,
}

impl Default for HotkeyMap {
    fn default() -> Self {
        HotkeyMap { keys: HOTKEYS.to_vec(), fast_forward: Key::Tab }
    }
}

impl HotkeyMap {
    /// Hotkeys among this frame's edge-triggered key presses.
    pub fn pressed(&self, input: &crate::ui::input::UiInput) -> Vec<Hotkey> {
        let mut out: Vec<Hotkey> = Vec::new();
        for (k, h) in &self.keys {
            if input.pressed(*k) && !out.contains(h) {
                out.push(*h);
            }
        }
        out
    }

    /// The first key bound to `h` (for keycaps).
    pub fn key_for(&self, h: Hotkey) -> Option<Key> {
        self.keys.iter().find(|(_, x)| *x == h).map(|(k, _)| *k)
    }
}

/// F10: print the CPU state and the LCD registers.
pub fn dump_io(gb: &Gb) {
    println!("--- frame {} ---", gb.frame_count());
    println!("{}", olive_test::cpu_state_line(gb));
    let r = |a: u16| gb.peek(a);
    println!(
        "LCDC {:02X} STAT {:02X} SCY {:02X} SCX {:02X} LY {:02X} LYC {:02X} BGP {:02X} WY {:02X} WX {:02X} IE {:02X} IF {:02X}",
        r(0xFF40),
        r(0xFF41),
        r(0xFF42),
        r(0xFF43),
        r(0xFF44),
        r(0xFF45),
        r(0xFF47),
        r(0xFF4A),
        r(0xFF4B),
        r(0xFFFF),
        r(0xFF0F)
    );
}

/// `<rom stem>-<frame>.png` beside the ROM.
pub fn screenshot_path(rom: &Path, frame: u64) -> PathBuf {
    let stem = rom.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "gb".into());
    rom.with_file_name(format!("{stem}-{frame}.png"))
}

/// F12: write the current picture (as shown, in the palette) as PNG. Returns the path written.
pub fn screenshot(gb: &Gb, rom: &Path, shades: crate::pixels::Shades) -> Result<PathBuf> {
    let path = screenshot_path(rom, gb.frame_count());
    olive_test::write_rgb_png(&path, &crate::pixels::frame_rgb(gb.framebuffer(), gb.color_output(), shades))?;
    Ok(path)
}

/// Everything the title bar shows.
pub struct TitleInfo<'a> {
    pub game: &'a str,
    pub fps: f64,
    pub paused: bool,
    pub fast_forward: bool,
}

/// `Olive · <game>` with the state while it is not plain play.
pub fn format_title(t: &TitleInfo) -> String {
    let mut s = format!("{} · {}", crate::config::APP_NAME, t.game);
    if t.paused {
        s.push_str(" · paused");
    } else if t.fast_forward {
        s.push_str(&format!(" · fast forward {:.0} fps", t.fps));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screenshot_path_beside_rom() {
        let p = screenshot_path(Path::new("C:/Games/Tetris (World) (Rev 1).zip"), 1234);
        assert_eq!(p, PathBuf::from("C:/Games/Tetris (World) (Rev 1)-1234.png"));
        let p = screenshot_path(Path::new("rom.gb"), 0);
        assert_eq!(p, PathBuf::from("rom-0.png"));
    }

    #[test]
    fn title_text() {
        let t = TitleInfo { game: "Tetris", fps: 59.7, paused: false, fast_forward: false };
        assert_eq!(format_title(&t), "Olive · Tetris");
        let t = TitleInfo { game: "X", fps: 119.4, paused: false, fast_forward: true };
        assert_eq!(format_title(&t), "Olive · X · fast forward 119 fps");
        let t = TitleInfo { game: "X", fps: 0.0, paused: true, fast_forward: true };
        assert_eq!(format_title(&t), "Olive · X · paused");
    }

    #[test]
    fn every_hotkey_has_a_default_key() {
        let hk = HotkeyMap::default();
        for h in crate::settings::ALL_HOTKEYS {
            assert!(hk.key_for(h).is_some(), "{h:?}");
        }
        assert_eq!(hk.key_for(Hotkey::Pause), Some(Key::Escape));
        assert_eq!(hk.key_for(Hotkey::SaveState), Some(Key::F5));
        assert_eq!(hk.key_for(Hotkey::LoadState), Some(Key::F7));
        assert_eq!(hk.key_for(Hotkey::NextPalette), Some(Key::P));
        assert_eq!(hk.key_for(Hotkey::FullScreen), Some(Key::F11));
        assert_eq!(hk.fast_forward, Key::Tab);
    }
}
