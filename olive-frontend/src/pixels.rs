//! The Game Boy picture for the generic drawing code (`Canvas::blit_indexed` looks every texel up
//! in a table of 0RGB8888 colours).
//!
//! The core's frame holds one of two things (`Gb::color_output`):
//!
//! * DMG shades 0..=3 (0 lightest): drawn through a four-entry table built from the chosen
//!   [`Shades`] palette (`dmg_lut`).
//! * BGR555 colours (a Color game, or any game on the CGB): drawn through the 32768-entry
//!   [`color_lut`], 5 bits to 8 by replication (`v << 3 | v >> 2`), no colour correction.
//!
//! Slot pictures (the slot file's header and its launcher `.png`) are always BGR555, so a slot
//! frame is unambiguous whatever the game: a DMG frame is converted through the palette in use
//! when it was saved (`frame_bgr555`). The overlay colours of the brand marks have their own
//! small table (`mark_lut`).

use crate::ui::mark::{Px, Sprite, SPRITE};
use crate::ui::tokens::{pixel as tok, Rgb};
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

/// The four-shade palettes for Game Boy games (lightest first). Pea soup is the default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shades {
    #[default]
    PeaSoup,
    Pocket,
    Backlight,
    Paper,
}

impl Shades {
    pub const ALL: [Shades; 4] = [Shades::PeaSoup, Shades::Pocket, Shades::Backlight, Shades::Paper];

    /// The name the screens show.
    pub fn name(self) -> &'static str {
        match self {
            Shades::PeaSoup => "Pea soup",
            Shades::Pocket => "Pocket",
            Shades::Backlight => "Backlight",
            Shades::Paper => "Paper",
        }
    }

    /// The Palette screen's mono subtitle.
    pub fn subtitle(self) -> &'static str {
        match self {
            Shades::PeaSoup => "the first screen",
            Shades::Pocket => "the smaller, greyer one",
            Shades::Backlight => "lit from behind",
            Shades::Paper => "the basket's own",
        }
    }

    /// The settings file's name (`pea_soup`, ...).
    pub fn id(self) -> &'static str {
        match self {
            Shades::PeaSoup => "pea_soup",
            Shades::Pocket => "pocket",
            Shades::Backlight => "backlight",
            Shades::Paper => "paper",
        }
    }

    pub fn from_id(s: &str) -> Option<Shades> {
        Self::ALL.into_iter().find(|p| p.id() == s)
    }

    /// Shade 0 (lightest) to shade 3 (darkest).
    pub fn colors(self) -> [Rgb; 4] {
        let h = crate::ui::tokens::hex;
        match self {
            Shades::PeaSoup => [h(0x9BBC0F), h(0x8BAC0F), h(0x306230), h(0x0F380F)],
            Shades::Pocket => [h(0xC4CFA1), h(0x8B956D), h(0x4D533C), h(0x1F1F1F)],
            Shades::Backlight => [h(0x6FD1B0), h(0x3FA588), h(0x1E6A5A), h(0x0B3B33)],
            Shades::Paper => [h(0xF0E8D8), h(0xB8B0A0), h(0x6E685C), h(0x181818)],
        }
    }

    /// The next palette (P while playing), wrapping.
    pub fn next(self) -> Shades {
        self.step(1)
    }

    /// The palette `dir` places on (`dir` -1 or 1), wrapping.
    pub fn step(self, dir: i32) -> Shades {
        let i = Self::ALL.iter().position(|p| *p == self).unwrap_or(0) as i32;
        Self::ALL[(i + dir).rem_euclid(Self::ALL.len() as i32) as usize]
    }
}

pub fn pack(c: Rgb) -> u32 {
    (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32
}

pub fn unpack(c: u32) -> Rgb {
    [(c >> 16) as u8, (c >> 8) as u8, c as u8]
}

/// The four-entry table for DMG shades in `shades`.
pub fn dmg_lut(shades: Shades) -> [u32; 4] {
    shades.colors().map(pack)
}

/// One 5-bit channel to 8 bits by replicating the top bits.
#[inline]
pub fn expand5(v: u16) -> u8 {
    let v = (v & 0x1F) as u8;
    v << 3 | v >> 2
}

/// BGR555 (red in the low bits) to RGB888.
#[inline]
pub fn bgr555_rgb(c: u16) -> Rgb {
    [expand5(c), expand5(c >> 5), expand5(c >> 10)]
}

/// RGB888 to BGR555 (the top five bits of each channel).
pub fn rgb_bgr555(c: Rgb) -> u16 {
    (c[0] as u16 >> 3) | (c[1] as u16 >> 3) << 5 | (c[2] as u16 >> 3) << 10
}

/// BGR555 -> 0RGB8888 for every colour (32768 entries).
pub fn color_lut() -> &'static [u32] {
    static LUT: OnceLock<Vec<u32>> = OnceLock::new();
    LUT.get_or_init(|| (0..0x8000u16).map(|c| pack(bgr555_rgb(c))).collect())
}

/// The table `blit_indexed` needs for a live frame.
pub fn frame_lut(color_output: bool, shades: Shades) -> FrameLut {
    if color_output { FrameLut::Color } else { FrameLut::Dmg(dmg_lut(shades)) }
}

/// The table of a live frame: four shades, or every BGR555 colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameLut {
    Dmg([u32; 4]),
    Color,
}

impl FrameLut {
    pub fn table(&self) -> &[u32] {
        match self {
            FrameLut::Dmg(t) => &t[..],
            FrameLut::Color => color_lut(),
        }
    }
}

/// The frame as BGR555: DMG shades through `shades`, colours as they are.
pub fn frame_bgr555(fb: &[u16], color_output: bool, shades: Shades) -> Vec<u16> {
    if color_output {
        fb.iter().map(|p| p & 0x7FFF).collect()
    } else {
        let t = shades.colors().map(rgb_bgr555);
        fb.iter().map(|p| t[(p & 3) as usize]).collect()
    }
}

/// The frame as packed RGB8 (the launcher's slot `.png`, title captures).
pub fn frame_rgb(fb: &[u16], color_output: bool, shades: Shades) -> Vec<u8> {
    let mut out = Vec::with_capacity(fb.len() * 3);
    if color_output {
        for &p in fb {
            out.extend_from_slice(&bgr555_rgb(p));
        }
    } else {
        let t = shades.colors();
        for &p in fb {
            out.extend_from_slice(&t[(p & 3) as usize]);
        }
    }
    out
}

/// A BGR555 picture (a slot frame) as packed RGB8.
pub fn bgr555_frame_rgb(fb: &[u16]) -> Vec<u8> {
    let mut out = Vec::with_capacity(fb.len() * 3);
    for &p in fb {
        out.extend_from_slice(&bgr555_rgb(p));
    }
    out
}

/// Rec. 601 luma of a BGR555 colour, as a BGR555 grey (a save state that cannot be loaded).
pub fn grey555(c: u16) -> u16 {
    let [r, g, b] = bgr555_rgb(c);
    let y = ((r as u32 * 299 + g as u32 * 587 + b as u32 * 114 + 500) / 1000) as u8;
    rgb_bgr555([y, y, y])
}

// --- the brand marks --------------------------------------------------------------------------

/// Texels of the mark table (`mark_lut`); bit 15 is transparent.
pub const CREAM: u16 = 0;
pub const SHADE: u16 = 1;
pub const INK: u16 = 2;
pub const RED: u16 = 3;
pub const DIM: u16 = 4;

/// The Pixel palette of the marks and the empty library's screen.
pub fn mark_lut() -> &'static [u32] {
    static LUT: OnceLock<[u32; 6]> = OnceLock::new();
    LUT.get_or_init(|| [tok::CREAM, tok::SHADE, tok::INK, tok::RED, tok::DIM, tok::EMPTY].map(pack))
}

/// RGB of a mark texel.
pub fn mark_rgb(t: u16) -> Rgb {
    unpack(mark_lut()[(t & 7) as usize])
}

/// The mark on paper: ink, cream and red, the rest transparent.
pub fn mark_paper(s: &Sprite) -> [u16; SPRITE * SPRITE] {
    s.bgr555(|p| match p {
        Px::Ink => Some(INK),
        Px::Cream => Some(CREAM),
        Px::Red => Some(RED),
        Px::Shade => Some(SHADE),
        Px::None => None,
    })
}

/// The mark on an ink screen: the body in cream, the stone in red, the highlights transparent.
pub fn mark_night(s: &Sprite) -> [u16; SPRITE * SPRITE] {
    s.bgr555(|p| match p {
        Px::Ink => Some(CREAM),
        Px::Red => Some(RED),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::tokens::hex;

    #[test]
    fn the_four_palettes_are_the_mocks() {
        assert_eq!(Shades::default(), Shades::PeaSoup);
        assert_eq!(Shades::PeaSoup.colors(), [hex(0x9BBC0F), hex(0x8BAC0F), hex(0x306230), hex(0x0F380F)]);
        assert_eq!(Shades::Pocket.colors(), [hex(0xC4CFA1), hex(0x8B956D), hex(0x4D533C), hex(0x1F1F1F)]);
        assert_eq!(Shades::Backlight.colors(), [hex(0x6FD1B0), hex(0x3FA588), hex(0x1E6A5A), hex(0x0B3B33)]);
        assert_eq!(Shades::Paper.colors(), [hex(0xF0E8D8), hex(0xB8B0A0), hex(0x6E685C), hex(0x181818)]);
        let names: Vec<_> = Shades::ALL.iter().map(|p| (p.name(), p.subtitle())).collect();
        assert_eq!(
            names,
            [("Pea soup", "the first screen"), ("Pocket", "the smaller, greyer one"), ("Backlight", "lit from behind"), ("Paper", "the basket's own")]
        );
        for p in Shades::ALL {
            // lightest first: luma falls shade by shade
            let luma = p.colors().map(|c| c[0] as u32 * 299 + c[1] as u32 * 587 + c[2] as u32 * 114);
            assert!(luma.windows(2).all(|w| w[0] > w[1]), "{p:?}");
            assert_eq!(Shades::from_id(p.id()), Some(p));
        }
        assert_eq!(Shades::Paper.next(), Shades::PeaSoup, "wraps");
        assert_eq!(Shades::PeaSoup.step(-1), Shades::Paper);
        assert_eq!(dmg_lut(Shades::PeaSoup), [0x9BBC0F, 0x8BAC0F, 0x306230, 0x0F380F]);
    }

    #[test]
    fn bgr555_expands_by_replication() {
        let l = color_lut();
        assert_eq!(l.len(), 32768);
        assert_eq!(l[0], 0);
        assert_eq!(l[0x7FFF], 0xFFFFFF);
        assert_eq!(l[0x001F], 0xFF0000, "red is the low five bits");
        assert_eq!(l[0x03E0], 0x00FF00);
        assert_eq!(l[0x7C00], 0x0000FF);
        // 5 -> 8: (v << 3) | (v >> 2)
        for v in 0..32u16 {
            let e = ((v << 3) | (v >> 2)) as u32;
            assert_eq!(l[v as usize], e << 16);
            assert_eq!(l[(v << 5) as usize], e << 8);
            assert_eq!(l[(v << 10) as usize], e);
        }
        assert_eq!(bgr555_rgb(0x10 | 0x08 << 5 | 0x01 << 10), [0x84, 0x42, 0x08]);
        assert_eq!(bgr555_rgb(0x1234), olive_test::rgb555(0x1234), "the harness agrees");
        for c in [0u16, 0x1F, 0x3E0, 0x7C00, 0x7FFF, 0x1234] {
            assert_eq!(rgb_bgr555(bgr555_rgb(c)), c, "round trip {c:04X}");
        }
    }

    #[test]
    fn frames_convert_through_the_palette_or_as_colours() {
        let fb = [0u16, 1, 2, 3];
        assert_eq!(frame_rgb(&fb, false, Shades::Paper), [0xF0, 0xE8, 0xD8, 0xB8, 0xB0, 0xA0, 0x6E, 0x68, 0x5C, 0x18, 0x18, 0x18]);
        let pic = frame_bgr555(&fb, false, Shades::PeaSoup);
        assert_eq!(pic[0], rgb_bgr555(hex(0x9BBC0F)));
        assert_eq!(pic[3], rgb_bgr555(hex(0x0F380F)));
        let colour = [0x001Fu16, 0x7FFF];
        assert_eq!(frame_bgr555(&colour, true, Shades::Paper), colour);
        assert_eq!(frame_rgb(&colour, true, Shades::Paper), [0xFF, 0, 0, 0xFF, 0xFF, 0xFF]);
        assert_eq!(bgr555_frame_rgb(&colour), frame_rgb(&colour, true, Shades::PeaSoup));
        assert_eq!(frame_lut(false, Shades::Pocket).table(), &dmg_lut(Shades::Pocket)[..]);
        assert_eq!(frame_lut(true, Shades::Pocket).table().len(), 32768);
        let g = bgr555_rgb(grey555(0x001F));
        assert!(g[0] == g[1] && g[1] == g[2]);
    }

    #[test]
    fn mark_table() {
        assert_eq!(mark_rgb(CREAM), tok::CREAM);
        assert_eq!(mark_rgb(SHADE), tok::SHADE);
        assert_eq!(mark_rgb(INK), tok::INK);
        assert_eq!(mark_rgb(RED), tok::RED);
        assert_eq!(mark_rgb(DIM), tok::DIM);
        assert_eq!(mark_rgb(5), tok::EMPTY);
    }
}
