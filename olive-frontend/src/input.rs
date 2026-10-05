//! Keyboard (minifb) and gamepad (gilrs) -> the Game Boy's button mask; the gamepads
//! themselves are `basket_app::pads` (one port, `Ports::Assigned`).
//!
//! [`GB_BUTTONS`] describes the eight buttons to the generic input code, in the core's bit order
//! (`olive_core::button`: A B SELECT START RIGHT LEFT UP DOWN). The live layouts are
//! `ui::input::KeyMap` and `ui::input::PadMap`; the tables here are their defaults.

use crate::ui::input::{ButtonSet, KeyMap, MenuRoles, PadMap};
#[cfg(test)]
use basket_app::pads::stick_to_dpad;
use gilrs::Button;
use minifb::Key;
use olive_core::button;

const A: u16 = button::A as u16;
const B: u16 = button::B as u16;
const SELECT: u16 = button::SELECT as u16;
const START: u16 = button::START as u16;
const RIGHT: u16 = button::RIGHT as u16;
const LEFT: u16 = button::LEFT as u16;
const UP: u16 = button::UP as u16;
const DOWN: u16 = button::DOWN as u16;

/// Every button bit.
pub const ALL: u16 = 0xFF;

/// The handheld's buttons, ordered as the core's bits, and the ones the menus use: A confirms,
/// B backs out, SELECT and START turn pages (START also starts).
pub const GB_BUTTONS: ButtonSet = ButtonSet {
    names: &button::NAMES,
    bits: &[A, B, SELECT, START, RIGHT, LEFT, UP, DOWN],
    roles: MenuRoles { up: UP, down: DOWN, left: LEFT, right: RIGHT, confirm: A, back: B, prev_page: SELECT, next_page: START, start: START },
};

/// The button bit of a button name, as the generic code wants it.
pub fn bit(name: &str) -> u16 {
    button::from_name(name).map(u16::from).unwrap_or(0)
}

pub fn default_keymap() -> KeyMap {
    KeyMap::new(GB_BUTTONS, KEYBOARD_MAP)
}

pub fn default_padmap() -> PadMap {
    PadMap::new(GB_BUTTONS, GAMEPAD_MAP)
}

/// Default keyboard layout (Crabapple's: Z = A, X = B, Right Shift = Select, Enter = Start).
pub const KEYBOARD_MAP: &[(Key, u16)] = &[
    (Key::Z, A),
    (Key::X, B),
    (Key::RightShift, SELECT),
    (Key::Enter, START),
    (Key::Right, RIGHT),
    (Key::Left, LEFT),
    (Key::Up, UP),
    (Key::Down, DOWN),
];

/// Default gamepad layout (South = A, East = B).
pub const GAMEPAD_MAP: &[(Button, u16)] = &[
    (Button::South, A),
    (Button::East, B),
    (Button::Select, SELECT),
    (Button::Start, START),
    (Button::DPadRight, RIGHT),
    (Button::DPadLeft, LEFT),
    (Button::DPadUp, UP),
    (Button::DPadDown, DOWN),
];

/// How long SELECT+START must be held to open the pause menu from a pad.
pub const PAD_PAUSE_HOLD: std::time::Duration = std::time::Duration::from_secs(1);

/// The controller route to the pause menu (the Fruit Basket couch convention): the Guide button,
/// or SELECT+START held for [`PAD_PAUSE_HOLD`]. The hold fires once; both buttons must be
/// released before it can fire again. The game still sees them.
#[derive(Debug, Default)]
pub struct PadPause {
    held_since: Option<std::time::Instant>,
    fired: bool,
}

impl PadPause {
    /// `pad_pressed`: pad buttons that went down this frame; `mask`: the buttons held now. True
    /// when the pause menu should toggle.
    pub fn update(&mut self, pad_pressed: &[Button], mask: u8, now: std::time::Instant) -> bool {
        let combo = button::SELECT | button::START;
        let mut toggle = pad_pressed.contains(&Button::Mode);
        if mask & combo == combo {
            let since = *self.held_since.get_or_insert(now);
            if !self.fired && now.duration_since(since) >= PAD_PAUSE_HOLD {
                self.fired = true;
                toggle = true;
            }
        } else {
            self.held_since = None;
            self.fired = false;
        }
        toggle
    }
}

/// Drop simultaneous opposite directions (possible when keyboard and pad disagree); the
/// handheld's rocker cannot report them and some games misbehave.
pub fn sanitize(mask: u16) -> u16 {
    let mut m = mask & ALL;
    if m & (LEFT | RIGHT) == (LEFT | RIGHT) {
        m &= !(LEFT | RIGHT);
    }
    if m & (UP | DOWN) == (UP | DOWN) {
        m &= !(UP | DOWN);
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    const R: &MenuRoles = &GB_BUTTONS.roles;

    #[test]
    fn pad_pause_is_guide_or_a_one_second_select_start_hold() {
        use std::time::{Duration, Instant};
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let combo = button::SELECT | button::START;
        let mut p = PadPause::default();
        assert!(p.update(&[Button::Mode], 0, at(0)), "Guide toggles at once");
        assert!(!p.update(&[], 0, at(16)));
        assert!(!p.update(&[], combo, at(100)));
        assert!(!p.update(&[], combo | button::A, at(1099)));
        assert!(p.update(&[], combo, at(1100)), "a 1 s hold fires");
        assert!(!p.update(&[], combo, at(3000)), "once per hold");
        assert!(!p.update(&[], button::START, at(3016)));
        assert!(!p.update(&[], combo, at(3600)));
        assert!(p.update(&[], combo, at(4600)), "release, then hold again");
    }

    #[test]
    fn the_set_follows_the_core() {
        assert_eq!(GB_BUTTONS.names, &["A", "B", "SELECT", "START", "RIGHT", "LEFT", "UP", "DOWN"]);
        for (n, b) in GB_BUTTONS.names.iter().zip(GB_BUTTONS.bits) {
            assert_eq!(bit(n), *b, "{n}");
        }
        assert!(GB_BUTTONS.bits.iter().enumerate().all(|(i, b)| *b == 1 << i), "the core's bit order");
        assert_eq!(bit("nonsense"), 0);
    }

    #[test]
    fn default_maps_match_the_tables() {
        let m = default_keymap();
        assert_eq!(m.key_for(A), Key::Z);
        assert_eq!(m.key_for(B), Key::X);
        assert_eq!(m.key_for(START), Key::Enter);
        assert_eq!(m.key_for(SELECT), Key::RightShift);
        assert_eq!(m.key_for(UP), Key::Up);
        assert_eq!(m.mask(|k| matches!(k, Key::Z | Key::Left)), A | LEFT);
        let p = default_padmap();
        assert_eq!(p.button_for(A), Button::South);
        assert_eq!(p.button_for(B), Button::East);
        assert_eq!(p.button_for(START), Button::Start);
        assert_eq!(p.button_for(SELECT), Button::Select);
        assert_eq!(p.mask(|b| matches!(b, Button::South | Button::DPadLeft)), A | LEFT);
        // the menus: A confirms, B backs out, SELECT/START page, START starts
        let acts = crate::ui::input::actions(&m, &[Key::Z, Key::X, Key::RightShift, Key::Enter], &[Key::Up], 0, 0);
        use crate::ui::input::Action::*;
        assert_eq!(acts, vec![Up, Confirm, Back, PrevPage, NextPage, Start]);
    }

    #[test]
    fn stick_mapping() {
        assert_eq!(stick_to_dpad(0.0, 0.0, 0.5, R), 0);
        assert_eq!(stick_to_dpad(1.0, 0.0, 0.5, R), RIGHT);
        assert_eq!(stick_to_dpad(-0.6, 0.9, 0.5, R), LEFT | UP);
        assert_eq!(stick_to_dpad(0.0, -1.0, 0.5, R), DOWN);
    }

    #[test]
    fn sanitize_opposites() {
        assert_eq!(sanitize(LEFT | RIGHT | A), A);
        assert_eq!(sanitize(UP | DOWN | LEFT), LEFT);
        assert_eq!(sanitize(0xFFFF), ALL & !(LEFT | RIGHT | UP | DOWN));
    }
}
