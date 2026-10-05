//! The Olive mark, name and icons (`docs/branding/`), and the Game Boy-shaped line drawings
//! (`docs/gui/drawings/`: the handheld of the Library, the handheld's face of Settings ›
//! Controls, the grease-pencil ring sized for a 160x144 frame). The mark is a `ui::mark` sprite;
//! the icons are embedded for the window (`icon::install`) and the exe (`build.rs`).
//!
//! The mark shows only where no game is (the empty library); never over a game picture.

#![allow(dead_code)]

pub use crate::ui::mark::{parse_mark, Sprite, SPRITE};
use std::sync::OnceLock;

pub const NAME: &str = "Olive";
pub const WORDMARK: &str = "OLIVE";
pub const SERIES: &str = "Fruit Basket · No. 9";
/// The number in the pause panel's head (Silkscreen there).
pub const NUMBER: &str = "No.9";

pub const MARK_SVG: &str = include_str!("../../docs/branding/logo/olive-mark.svg");
pub const MARK_NIGHT_SVG: &str = include_str!("../../docs/branding/logo/olive-mark-night.svg");
/// `olive.ico`: 16 to 256 px entries.
pub const ICO: &[u8] = include_bytes!("../../docs/branding/icons/olive.ico");
pub const ICON_48_PNG: &[u8] = include_bytes!("../../docs/branding/icons/png/olive-icon-48.png");
pub const ICON_128_PNG: &[u8] = include_bytes!("../../docs/branding/icons/png/olive-icon-128.png");

/// The window icon (`icon::install`).
pub const ICON: crate::icon::Icon = crate::icon::Icon { ico: ICO, ico_name: "olive.ico", pngs: &[ICON_48_PNG, ICON_128_PNG], sprite: mark };

/// The handheld's face of the Settings Controls page and the Library's handheld.
pub const CONTROLLER_CONTROLS: &str = include_str!("../../docs/gui/drawings/controller-controls.svg");
pub const HANDHELD_LIBRARY: &str = include_str!("../../docs/gui/drawings/handheld-library.svg");
/// The Save states selection ring for a 160x144 frame, and its centre.
pub const PENCIL_RING: &str = include_str!("../../docs/gui/drawings/pencil-ring-gb.svg");
pub const PENCIL_RING_CENTRE: (f32, f32) = (100.0, 106.0);

/// Where the Library's handheld shows the picture and takes the cartridge.
pub const HANDHELD_PICTURE: (f32, f32) = (138.0, 80.0);
pub const HANDHELD_CART: (f32, f32) = (143.0, 0.0);
/// Where the Library's handheld puts the Z (A button) and X (B button) keycaps.
pub const HANDHELD_KEYS: [(f32, f32); 2] = [(352.0, 261.0), (352.0, 289.0)];

/// The paper mark, parsed once.
pub fn mark() -> &'static Sprite {
    static MARK: OnceLock<Sprite> = OnceLock::new();
    MARK.get_or_init(|| parse_mark(MARK_SVG))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::drawings::{self, Geometry};
    use crate::ui::mark::Px;
    use crate::ui::tokens::{hex, PAPER};

    #[test]
    fn mark_parses_to_the_documented_cells() {
        let s = mark();
        assert_eq!(s.count(Px::Red), 4, "the stone, 2x2");
        assert_eq!(s.count(Px::Cream), 13, "the highlight");
        assert!(s.count(Px::Ink) > 100, "the olive itself");
        assert_eq!(s.count(Px::Shade), 0);
        assert_eq!(s.at(9, 4), Px::Red);
        assert_eq!(s.at(9, 1), Px::Ink, "the top");
        assert_eq!(s.at(0, 0), Px::None);
    }

    #[test]
    fn night_mark_is_the_paper_body_and_stone() {
        let day = mark();
        let night = parse_mark(MARK_NIGHT_SVG);
        for i in 0..SPRITE * SPRITE {
            let want = match day.px[i] {
                Px::Ink => Px::Ink,
                Px::Red => Px::Red,
                _ => Px::None,
            };
            assert_eq!(night.px[i], want, "cell {i}");
        }
        let tex = crate::pixels::mark_night(day);
        assert_eq!(tex.iter().filter(|t| **t == crate::pixels::CREAM).count(), day.count(Px::Ink));
        assert_eq!(tex.iter().filter(|t| **t == crate::pixels::RED).count(), 4);
    }

    #[test]
    fn the_sprite_png_is_the_parsed_mark() {
        let png = include_bytes!("../../docs/branding/logo/png/olive-sprite-16.png");
        let (w, h, argb) = crate::icon::decode_argb(png).expect("16 px sprite");
        assert_eq!((w, h), (16, 16));
        let want = mark().argb_paper();
        for i in 0..256 {
            if want[i] >> 24 == 0 {
                assert_eq!(argb[i] >> 24, 0, "cell {i} clear");
            } else {
                assert_eq!(argb[i], want[i], "cell {i}");
            }
        }
    }

    #[test]
    fn icon_bytes_are_an_ico_of_pngs() {
        assert_eq!(&ICO[0..4], &[0, 0, 1, 0]);
        let n = u16::from_le_bytes([ICO[4], ICO[5]]) as usize;
        assert!(n >= 4, "{n} entries");
        assert_eq!(&ICON_48_PNG[..4], b"\x89PNG");
        assert_eq!(&ICON_128_PNG[..4], b"\x89PNG");
        let buf = crate::icon::net_wm_icon(&ICON);
        assert_eq!((buf[0], buf[1]), (48, 48));
        let next = 2 + 48 * 48;
        assert_eq!((buf[next], buf[next + 1]), (128, 128));
    }

    #[test]
    fn controller_drawing_parses() {
        let d = drawings::parse(CONTROLLER_CONTROLS);
        assert_eq!((d.width, d.height), (504.0, 280.0));
        let dots: Vec<_> = d.shapes.iter().filter(|s| s.fill == Some(hex(0xC8322A))).collect();
        assert_eq!(dots.len(), 5, "one callout per button group");
        assert!(dots.iter().all(|s| s.stroke.is_none()));
        assert_eq!(d.shapes.iter().filter(|s| s.stroke_width == 1.0).count(), 5, "five leaders");
        assert_eq!(d.shapes[0].fill, Some(PAPER.bg), "the body is paper");
    }

    #[test]
    fn handheld_drawing_parses_and_holds_the_picture() {
        let d = drawings::parse(HANDHELD_LIBRARY);
        assert_eq!((d.width, d.height), (436.0, 336.0));
        let ring = d.shapes.iter().find(|s| s.stroke == Some(hex(0xC8322A))).expect("the selection ring");
        assert_eq!(ring.stroke_width, 3.0);
        // the bezel surrounds the 160x144 picture, the body hides the cartridge below y=56
        let Geometry::Rect { x, y, w, h, .. } = d.shapes[1].geom else { panic!("bezel") };
        let (px, py) = HANDHELD_PICTURE;
        assert!(x < px && y < py && x + w > px + 160.0 && y + h > py + 144.0);
        let Geometry::Rect { x: bx, y: by, w: bw, .. } = d.shapes[0].geom else { panic!("body") };
        let (cx, _) = HANDHELD_CART;
        assert!(by == 56.0 && bx < cx && bx + bw > cx + 150.0);
        let r = drawings::parse(PENCIL_RING);
        assert_eq!(r.shapes.len(), 1);
        assert_eq!(r.shapes[0].stroke_width, 3.5);
    }

    #[test]
    fn drawings_render() {
        use crate::ui::{Canvas, Fonts};
        let mut c = Canvas::new(520, 360, Fonts::new());
        c.clear(PAPER.bg);
        for svg in [CONTROLLER_CONTROLS, HANDHELD_LIBRARY, PENCIL_RING] {
            c.drawing(&drawings::parse(svg), 0.0, 0.0);
        }
        let ink = (0..520).flat_map(|x| (0..360).map(move |y| (x, y))).filter(|&(x, y)| c.pixel(x, y) != PAPER.bg).count();
        assert!(ink > 1000);
    }
}
