//! The game window (Olive's desktop mocks `Olive-Desk-Play`, `-Pause` and `-Palette`, night
//! theme): a 56 px head, the picture centred at a whole-number scale (4× = 640×576 at the
//! 1280×800 design size), and a 44 px foot of key hints. Nothing is ever drawn over the picture
//! but the pause scrim.
//!
//! * Playing: head `‹ Library`, the status line (`<game> · 59.7 fps · 4× integer · <palette>`),
//!   Save state, Pause and Full screen buttons; foot Esc / F5 / F7 / Tab / P hints and
//!   `olive <version> · .sav written <HH:MM>`.
//! * Paused: the picture under a 62 % black scrim and the 400 px side panel: OLIVE No.9 (the pixel
//!   face), Resume, the 2×2 grid (Save state, Load state…, Fast forward, Controls…), four slot
//!   thumbnails at 10:9, Screen (Integer · N× | Fill), Palette, Clock, Quit to library.
//! * Palette: the picture drawn unscrimmed in the previewed palette and the Palette panel: four
//!   shade rows, Use for (This game | Every GB game), Keep <name> and Cancel.
//! * Resume: the picture of where the last session quit, scrimmed, and a panel asking whether to
//!   resume or start over.
//!
//! Driven like every screen: `update(&input, &view)` reports an [`Outcome`] for the app, then
//! `render(&mut canvas, &view)` draws; the rectangles of the last render answer the mouse.

use crate::overlay::{pixel_height, pixel_text, pixel_width};
use crate::pixels::Shades;
use crate::settings::ScreenFit;
use crate::slots::SlotSet;
use crate::ui::canvas::Canvas;
use crate::ui::input::{Action, UiInput};
use crate::ui::text::Style;
use crate::ui::tokens::hex;
use crate::ui::Rgb;
use minifb::Key;
use std::time::SystemTime;
use tiny_skia::{PathBuilder, Transform};

// --- the night theme of the mocks ---------------------------------------------------------------

pub const BG: Rgb = hex(0x141414);
pub const PANEL: Rgb = hex(0x1C1B19);
pub const INK: Rgb = hex(0xEDE6D6);
pub const RULE: Rgb = hex(0x3A3733);
pub const MUTED: Rgb = hex(0xA39D90);
pub const FADED: Rgb = hex(0x8C8679);
pub const SEED: Rgb = hex(0xE5483C);
/// The pause scrim: rgba(0, 0, 0, 0.62).
pub const SCRIM_ALPHA: f32 = 0.62;

pub const HEAD_H: f32 = 56.0;
pub const FOOT_H: f32 = 44.0;
pub const PAD_X: f32 = 24.0;
pub const PANEL_W: f32 = 400.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x, y, w, h }
    }
    pub fn contains(&self, p: (f32, f32)) -> bool {
        p.0 >= self.x && p.0 < self.x + self.w && p.1 >= self.y && p.1 < self.y + self.h
    }
    fn cy(&self) -> f32 {
        self.y + self.h / 2.0
    }
}

/// Where the picture goes in `area`: whole-number `fixed` scale (or the largest that fits) or,
/// with `Fill`, as large as fits at 10:9. Returns the rectangle and the head's scale text.
pub fn picture_rect(area: Rect, fit: ScreenFit, fixed: Option<u32>) -> (Rect, String) {
    let (sw, sh) = (crate::config::SCREEN_W as f32, crate::config::SCREEN_H as f32);
    match fit {
        ScreenFit::Integer => {
            let max = crate::config::SCREEN.fit_scale(area.w.max(1.0) as u32, area.h.max(1.0) as u32);
            let s = fixed.map(|f| f.min(max)).unwrap_or(max).max(1) as f32;
            let (w, h) = (sw * s, sh * s);
            (Rect::new((area.x + (area.w - w) / 2.0).floor(), (area.y + (area.h - h) / 2.0).floor(), w, h), format!("{}× integer", s as u32))
        }
        ScreenFit::Fill => {
            let k = (area.w / sw).min(area.h / sh).max(0.25);
            let (w, h) = ((sw * k).floor(), (sh * k).floor());
            (Rect::new((area.x + (area.w - w) / 2.0).floor(), (area.y + (area.h - h) / 2.0).floor(), w, h), "fill".to_string())
        }
    }
}

/// Nearest-neighbour blit of a `fw` x `fh` indexed picture into `r` (any size), clipped to the
/// canvas.
pub fn blit_fit(cv: &mut Canvas, fb: &[u16], fw: usize, fh: usize, lut: &[u32], r: Rect) {
    let (x0, y0, w, h) = (r.x as i32, r.y as i32, r.w.max(1.0) as i32, r.h.max(1.0) as i32);
    if w % fw as i32 == 0 && h % fh as i32 == 0 && w / fw as i32 == h / fh as i32 {
        cv.blit_indexed(fb, fw, fh, lut, x0, y0, (w / fw as i32) as usize);
        return;
    }
    let (cw, ch) = (cv.pix.width() as i32, cv.pix.height() as i32);
    let cols: Vec<usize> = (0..w).map(|dx| (dx as usize * fw / w as usize).min(fw - 1)).collect();
    let data = cv.pix.data_mut();
    for dy in 0..h {
        let y = y0 + dy;
        if y < 0 || y >= ch {
            continue;
        }
        let sy = (dy as usize * fh / h as usize).min(fh - 1);
        let row = &fb[sy * fw..(sy + 1) * fw];
        for (dx, &sx) in cols.iter().enumerate() {
            let x = x0 + dx as i32;
            if x < 0 || x >= cw {
                continue;
            }
            let c = lut[(row[sx] & 0x7FFF) as usize];
            let i = (y as usize * cw as usize + x as usize) * 4;
            data[i] = (c >> 16) as u8;
            data[i + 1] = (c >> 8) as u8;
            data[i + 2] = c as u8;
            data[i + 3] = 255;
        }
    }
}

/// Darken `r` with black at `alpha` (the scrim).
pub fn scrim(cv: &mut Canvas, r: Rect, alpha: f32) {
    let mut p = tiny_skia::Paint::default();
    p.set_color(tiny_skia::Color::from_rgba(0.0, 0.0, 0.0, alpha).unwrap_or(tiny_skia::Color::BLACK));
    if let Some(rr) = tiny_skia::Rect::from_xywh(r.x.max(0.0), r.y.max(0.0), r.w.min(cv.width() - r.x.max(0.0)), r.h.min(cv.height() - r.y.max(0.0))) {
        cv.pix.fill_rect(rr, &p, Transform::identity(), None);
    }
}

// --- what the app shows ----------------------------------------------------------------------

/// Which face of the game window is up.
#[derive(Clone, Debug, PartialEq)]
pub enum Mode {
    Playing,
    Paused,
    /// The Palette panel: `preview` is drawn, `before` comes back on Cancel.
    Palette { preview: Shades, before: Shades, every: bool },
    /// Resume where the last session quit, or start over.
    Resume,
}

/// Everything the window shows that the app owns.
pub struct View<'a> {
    /// The picture: the live frame, or the resume point's.
    pub fb: &'a [u16],
    /// The table `fb` is drawn through (the palette preview's while previewing).
    pub lut: &'a [u32],
    pub game: &'a str,
    /// Frames shown per second.
    pub fps: f64,
    /// The picture holds BGR555 colours: the palette does not apply.
    pub color_output: bool,
    /// A Color game running in Color mode.
    pub color_mode: bool,
    /// The palette the game uses.
    pub shades: Shades,
    pub slots: &'a SlotSet,
    /// The slot F5/F7 act on (1..=8).
    pub slot: u8,
    pub fast: bool,
    pub ff_label: &'static str,
    pub fit: ScreenFit,
    /// `--scale N` / Settings › Picture size; None = the largest that fits.
    pub fixed_scale: Option<u32>,
    /// When the battery save was last written (None: no battery save, or never).
    pub sav_written: Option<SystemTime>,
    /// The cartridge has a clock.
    pub rtc: bool,
    pub toast: Option<&'a str>,
    pub fullscreen: bool,
}

/// What the screen asks the app to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    None,
    /// Open the pause panel.
    Pause,
    /// Close it and play on.
    Resume,
    /// Save into the current slot.
    SaveState,
    /// Open the Save states screen.
    LoadStates,
    /// Load slot `n` (a thumbnail).
    LoadSlot(u8),
    /// Make slot `n` the current one.
    SelectSlot(u8),
    ToggleFast,
    /// Settings › Controls.
    Controls,
    SetFit(ScreenFit),
    /// Show `Shades` on the picture (Palette panel).
    Preview(Shades),
    /// Keep the previewed palette, for this game or every Game Boy game.
    KeepPalette { shades: Shades, every: bool },
    /// Back to the pause panel with the palette as it was.
    CancelPalette,
    QuitToLibrary,
    FullScreen,
    /// The resume question's answer: true = resume.
    AnswerResume(bool),
}

/// Pause panel items, in ↑↓ order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    Resume,
    SaveState,
    LoadState,
    FastForward,
    Controls,
    States,
    Screen,
    Palette,
    Quit,
}

const ITEMS: [Item; 9] = [Item::Resume, Item::SaveState, Item::LoadState, Item::FastForward, Item::Controls, Item::States, Item::Screen, Item::Palette, Item::Quit];

/// A clickable thing of the last render.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Hit {
    Library,
    HeadSave,
    HeadPause,
    HeadFull,
    Item(Item),
    Slot(u8),
    Fit(ScreenFit),
    Shade(usize),
    UseFor(bool),
    Keep,
    Cancel,
    BackToPaused,
    ResumeYes,
    ResumeNo,
}

pub struct GameScreen {
    pub mode: Mode,
    /// Pause panel focus.
    pub focus: Item,
    hits: Vec<(Rect, Hit)>,
}

impl Default for GameScreen {
    fn default() -> Self {
        Self::new()
    }
}

impl GameScreen {
    pub fn new() -> Self {
        GameScreen { mode: Mode::Playing, focus: Item::Resume, hits: Vec::new() }
    }

    /// Open the pause panel with Resume focused.
    pub fn pause(&mut self) {
        self.mode = Mode::Paused;
        self.focus = Item::Resume;
    }

    pub fn play(&mut self) {
        self.mode = Mode::Playing;
    }

    /// Open the Palette panel on the game's palette, set to keep a choice for this game.
    pub fn open_palette(&mut self, current: Shades) {
        self.mode = Mode::Palette { preview: current, before: current, every: false };
    }

    fn items(&self, v: &View) -> Vec<Item> {
        ITEMS.iter().copied().filter(|i| *i != Item::Palette || !v.color_output).collect()
    }

    fn hit_at(&self, m: (f32, f32)) -> Option<Hit> {
        self.hits.iter().rev().find(|(r, _)| r.contains(m)).map(|(_, h)| *h)
    }

    /// React to this frame's input (the app has already handled the hotkeys).
    pub fn update(&mut self, input: &UiInput, v: &View) -> Outcome {
        match self.mode.clone() {
            Mode::Playing => self.update_playing(input),
            Mode::Paused => self.update_paused(input, v),
            Mode::Palette { preview, before, every } => self.update_palette(input, preview, before, every),
            Mode::Resume => self.update_resume(input),
        }
    }

    fn update_playing(&mut self, input: &UiInput) -> Outcome {
        if !input.clicked {
            return Outcome::None;
        }
        match self.hit_at(input.mouse) {
            Some(Hit::Library) => Outcome::QuitToLibrary,
            Some(Hit::HeadSave) => Outcome::SaveState,
            Some(Hit::HeadPause) => Outcome::Pause,
            Some(Hit::HeadFull) => Outcome::FullScreen,
            _ => Outcome::None,
        }
    }

    fn activate(&mut self, item: Item, v: &View) -> Outcome {
        match item {
            Item::Resume => Outcome::Resume,
            Item::SaveState => Outcome::SaveState,
            Item::LoadState => Outcome::LoadStates,
            Item::FastForward => Outcome::ToggleFast,
            Item::Controls => Outcome::Controls,
            Item::States => {
                if v.slots.get(v.slot).is_some_and(|m| m.broken.is_none()) {
                    Outcome::LoadSlot(v.slot)
                } else {
                    Outcome::None
                }
            }
            Item::Screen => Outcome::SetFit(if v.fit == ScreenFit::Integer { ScreenFit::Fill } else { ScreenFit::Integer }),
            Item::Palette => {
                self.open_palette(v.shades);
                Outcome::None
            }
            Item::Quit => Outcome::QuitToLibrary,
        }
    }

    fn update_paused(&mut self, input: &UiInput, v: &View) -> Outcome {
        let items = self.items(v);
        if !items.contains(&self.focus) {
            self.focus = Item::Resume;
        }
        if input.clicked {
            match self.hit_at(input.mouse) {
                Some(Hit::Library) => return Outcome::QuitToLibrary,
                Some(Hit::Item(i)) => {
                    self.focus = i;
                    return self.activate(i, v);
                }
                Some(Hit::Slot(n)) => {
                    self.focus = Item::States;
                    return if v.slot == n { self.activate(Item::States, v) } else { Outcome::SelectSlot(n) };
                }
                Some(Hit::Fit(f)) => {
                    self.focus = Item::Screen;
                    return Outcome::SetFit(f);
                }
                _ => {}
            }
        }
        let pos = items.iter().position(|i| *i == self.focus).unwrap_or(0);
        for a in &input.actions {
            match a {
                Action::Up => self.focus = items[pos.saturating_sub(1)],
                Action::Down => self.focus = items[(pos + 1).min(items.len() - 1)],
                Action::Left | Action::Right => {
                    let right = *a == Action::Right;
                    match self.focus {
                        Item::SaveState if right => self.focus = Item::LoadState,
                        Item::LoadState if !right => self.focus = Item::SaveState,
                        Item::FastForward if right => self.focus = Item::Controls,
                        Item::Controls if !right => self.focus = Item::FastForward,
                        Item::States => {
                            let n = if right { (v.slot % 8) + 1 } else { (v.slot + 6) % 8 + 1 };
                            return Outcome::SelectSlot(n);
                        }
                        Item::Screen => return Outcome::SetFit(if right { ScreenFit::Fill } else { ScreenFit::Integer }),
                        _ => {}
                    }
                }
                Action::Back => return Outcome::Resume,
                _ => {}
            }
        }
        if input.pressed(Key::Enter) || input.pressed(Key::NumPadEnter) || input.action(Action::Confirm) {
            return self.activate(self.focus, v);
        }
        Outcome::None
    }

    fn update_palette(&mut self, input: &UiInput, preview: Shades, before: Shades, every: bool) -> Outcome {
        let set = |s: &mut Self, preview: Shades, every: bool| s.mode = Mode::Palette { preview, before, every };
        if input.clicked {
            match self.hit_at(input.mouse) {
                Some(Hit::Shade(i)) => {
                    set(self, Shades::ALL[i], every);
                    return Outcome::Preview(Shades::ALL[i]);
                }
                Some(Hit::UseFor(e)) => set(self, preview, e),
                Some(Hit::Keep) => return self.keep(preview, every),
                Some(Hit::Cancel) | Some(Hit::BackToPaused) => return self.cancel(),
                Some(Hit::Library) => return Outcome::QuitToLibrary,
                _ => {}
            }
        }
        if input.pressed(Key::Escape) {
            return self.cancel();
        }
        for a in &input.actions {
            match a {
                Action::Up | Action::Down => {
                    let p = preview.step(if *a == Action::Up { -1 } else { 1 });
                    // no wrap: the list has ends
                    let p = if (*a == Action::Up && preview == Shades::ALL[0]) || (*a == Action::Down && preview == Shades::ALL[3]) { preview } else { p };
                    set(self, p, every);
                    return Outcome::Preview(p);
                }
                Action::Left => set(self, preview, false),
                Action::Right => set(self, preview, true),
                Action::Back => return self.cancel(),
                _ => {}
            }
        }
        if input.pressed(Key::Enter) || input.pressed(Key::NumPadEnter) || input.action(Action::Confirm) {
            return self.keep(preview, every);
        }
        Outcome::None
    }

    fn keep(&mut self, shades: Shades, every: bool) -> Outcome {
        self.mode = Mode::Paused;
        self.focus = Item::Palette;
        Outcome::KeepPalette { shades, every }
    }

    fn cancel(&mut self) -> Outcome {
        self.mode = Mode::Paused;
        self.focus = Item::Palette;
        Outcome::CancelPalette
    }

    fn update_resume(&mut self, input: &UiInput) -> Outcome {
        if input.clicked {
            match self.hit_at(input.mouse) {
                Some(Hit::ResumeYes) => return Outcome::AnswerResume(true),
                Some(Hit::ResumeNo) => return Outcome::AnswerResume(false),
                _ => {}
            }
        }
        if input.pressed(Key::Enter) || input.pressed(Key::NumPadEnter) || input.action(Action::Confirm) || input.action(Action::Start) {
            return Outcome::AnswerResume(true);
        }
        if input.pressed(Key::Escape) || input.action(Action::Back) {
            return Outcome::AnswerResume(false);
        }
        Outcome::None
    }

    // --- render ------------------------------------------------------------------------------

    pub fn render(&mut self, cv: &mut Canvas, v: &View) {
        self.hits.clear();
        let (w, h) = (cv.width(), cv.height());
        cv.clear(BG);
        let side = !matches!(self.mode, Mode::Playing);
        let main = Rect::new(0.0, HEAD_H, if side { (w - PANEL_W).max(160.0) } else { w }, (h - HEAD_H - FOOT_H).max(1.0));
        let (pic, scale_text) = picture_rect(main, v.fit, v.fixed_scale);
        cv.set_clip(Some(crate::ui::canvas::Clip { x: main.x as i32, y: main.y as i32, w: main.w as i32, h: main.h as i32 }));
        blit_fit(cv, v.fb, crate::config::SCREEN_W, crate::config::SCREEN_H, v.lut, pic);
        cv.set_clip(None);
        if matches!(self.mode, Mode::Paused | Mode::Resume) {
            scrim(cv, main, SCRIM_ALPHA);
        }
        self.head(cv, v, &scale_text);
        let panel = Rect::new(w - PANEL_W, HEAD_H, PANEL_W, h - HEAD_H - FOOT_H);
        match self.mode.clone() {
            Mode::Playing => {}
            Mode::Paused => self.paused_panel(cv, v, panel, &scale_text),
            Mode::Palette { preview, every, .. } => self.palette_panel(cv, panel, preview, every),
            Mode::Resume => self.resume_panel(cv, v, panel),
        }
        self.foot(cv, v);
    }

    fn head(&mut self, cv: &mut Canvas, v: &View, scale_text: &str) {
        let w = cv.width();
        cv.fill_rect(0.0, 0.0, w, HEAD_H, BG);
        cv.fill_rect(0.0, HEAD_H - 1.0, w, 1.0, RULE);
        let cy = (HEAD_H - 1.0) / 2.0;
        // ‹ Library
        let link = Style::interface(15.0).color(MUTED);
        chevron(cv, PAD_X, cy, 18.0, MUTED);
        let lw = text_mid(cv, PAD_X + 24.0, cy, "Library", &link);
        self.hits.push((Rect::new(PAD_X - 4.0, cy - 22.0, lw + 32.0, 44.0), Hit::Library));
        let mut right = w - PAD_X;
        if self.mode == Mode::Playing {
            // Full screen, Pause, Save state (right to left)
            // pressed (ink) while the window is full screen
            let full = Rect::new(right - 44.0, cy - 22.0, 44.0, 44.0);
            frame(cv, full, 1.5, if v.fullscreen { INK } else { RULE });
            fullscreen_icon(cv, full.x + 12.0, full.y + 12.0, 20.0, if v.fullscreen { INK } else { MUTED });
            self.hits.push((full, Hit::HeadFull));
            right = full.x - 16.0;
            let pause = Rect::new(right - 44.0, cy - 22.0, 44.0, 44.0);
            frame(cv, pause, 1.5, INK);
            pause_icon(cv, pause.x + 13.0, pause.y + 13.0, 18.0, INK);
            self.hits.push((pause, Hit::HeadPause));
            right = pause.x - 16.0;
            let st = Style::interface(14.0).color(INK);
            let bw = cv.measure("Save state", &st) + 28.0;
            let save = Rect::new(right - bw, cy - 20.0, bw, 40.0);
            frame(cv, save, 1.5, INK);
            text_mid(cv, save.x + 14.0, save.cy(), "Save state", &st);
            self.hits.push((save, Hit::HeadSave));
            right = save.x - 16.0;
        }
        // the status, centred in the space between
        let left = PAD_X + 24.0 + lw + 16.0;
        let status = match (&self.mode, v.toast) {
            (Mode::Playing, Some(t)) => t.to_string(),
            (Mode::Playing, None) => {
                let mut s = format!("{} · {:.1} fps · {}", v.game, v.fps, scale_text);
                if v.fast {
                    s.push_str(&format!(" · fast forward {}", v.ff_label));
                }
                if !v.color_output {
                    s.push_str(" · ");
                    s.push_str(v.shades.name());
                }
                s
            }
            (Mode::Paused, Some(t)) => format!("{} · {t}", v.game),
            (Mode::Paused, None) | (Mode::Resume, _) => format!("{} · paused", v.game),
            (Mode::Palette { preview, .. }, _) => format!("{} · paused · previewing {}", v.game, preview.name()),
        };
        let st = Style::data(12.0).color(if v.toast.is_some() && matches!(self.mode, Mode::Playing | Mode::Paused) { INK } else { MUTED });
        let max = (right - left).max(40.0);
        let status = cv.fonts.ellipsize(&st, &status, max);
        let sw = cv.measure(&status, &st);
        // centred on the window when there is room, else in the free span
        let x = ((w - sw) / 2.0).clamp(left, (right - sw).max(left));
        text_mid(cv, x, cy, &status, &st);
    }

    fn foot(&mut self, cv: &mut Canvas, v: &View) {
        let (w, h) = (cv.width(), cv.height());
        let y0 = h - FOOT_H;
        cv.fill_rect(0.0, y0, w, FOOT_H, BG);
        cv.fill_rect(0.0, y0, w, 1.0, RULE);
        let cy = y0 + (FOOT_H + 1.0) / 2.0;
        let hints: Vec<(&str, &str)> = match &self.mode {
            Mode::Playing => {
                let mut v2 = vec![("Esc", "Pause"), ("F5", "Save state"), ("F7", "Load state"), ("Tab", "Fast forward")];
                if !v.color_output {
                    v2.push(("P", "Next palette"));
                }
                v2
            }
            Mode::Paused => vec![("Esc", "Resume"), ("↑↓", "Move"), ("Enter", "Choose")],
            Mode::Palette { .. } => vec![("↑↓", "Preview"), ("Enter", "Keep"), ("Esc", "Cancel")],
            Mode::Resume => vec![("Enter", "Resume"), ("Esc", "Start over")],
        };
        let verb = Style::interface(13.0).color(MUTED);
        let mut x = PAD_X;
        for (k, label) in hints {
            x += kcap(cv, x, cy, k, MUTED) + 8.0;
            x += text_mid(cv, x, cy, label, &verb) + 20.0;
        }
        let mut right = format!("olive {}", env!("CARGO_PKG_VERSION"));
        if self.mode == Mode::Playing
            && let Some(t) = v.sav_written
        {
            right.push_str(&format!(" · .sav written {}", when(t)));
        }
        let st = Style::data(11.0).color(FADED);
        let rw = cv.measure(&right, &st);
        if w - PAD_X - rw > x {
            text_mid(cv, w - PAD_X - rw, cy, &right, &st);
        }
    }

    /// The side panel's frame: panel colour and the 2 px ink rule on its left.
    fn panel_frame(cv: &mut Canvas, p: Rect) {
        cv.fill_rect(p.x, p.y, p.w, p.h, PANEL);
        cv.fill_rect(p.x, p.y, 2.0, p.h, INK);
    }

    /// OLIVE No.9 in the pixel face, and the mono line under it. Returns the y below.
    fn panel_head(cv: &mut Canvas, x: f32, y: f32, w: f32, sub: &str) -> f32 {
        // Silkscreen 24 px (bold) for the name, 16 px for the number: caps 15 and 10 px tall
        let (s1, s2) = (3.0, 2.0);
        let base = y + 4.0 + pixel_height(s1);
        pixel_text(cv, x, base - pixel_height(s1), crate::brand::WORDMARK, s1, INK);
        // bold: the name drawn twice, a dot apart
        pixel_text(cv, x + 1.0, base - pixel_height(s1), crate::brand::WORDMARK, s1, INK);
        let nw = pixel_width(crate::brand::NUMBER, s2);
        pixel_text(cv, x + w - nw, base - pixel_height(s2), crate::brand::NUMBER, s2, SEED);
        let st = Style::data(12.0).color(MUTED);
        let sub = cv.fonts.ellipsize(&st, sub, w);
        cv.text(x, base + 10.0, &sub, &st);
        base + 10.0 + 16.0
    }

    fn focus_ring(&self, cv: &mut Canvas, item: Item, r: Rect) {
        if self.focus == item {
            ring(cv, r);
        }
    }

    fn paused_panel(&mut self, cv: &mut Canvas, v: &View, p: Rect, scale_text: &str) {
        Self::panel_frame(cv, p);
        let (x, w) = (p.x + 2.0 + PAD_X, p.w - 2.0 - 2.0 * PAD_X);
        let mode = if v.color_mode { "game boy color mode" } else { "game boy mode" };
        // the mock's spacing from 800 px windows up; closer rows on short ones (640 at least)
        let tight = p.h < 640.0;
        let (gap, row_h, clock_h) = if tight { (8.0, 44.0, 40.0) } else { (16.0, 56.0, 48.0) };
        let mut y = Self::panel_head(cv, x, p.y + PAD_X, w, &format!("paused · {} · {mode}", v.game)) + gap;

        // Resume
        let r = Rect::new(x, y, w, 52.0);
        cv.fill_rect(r.x, r.y, r.w, r.h, INK);
        let st = Style::interface_bold(18.0).color(BG);
        let tw = cv.measure("Resume", &st);
        let kw = kcap_width(cv, "Esc");
        let x0 = r.x + (r.w - tw - 12.0 - kw) / 2.0;
        text_mid(cv, x0, r.cy(), "Resume", &st);
        kcap(cv, x0 + tw + 12.0, r.cy(), "Esc", BG);
        self.hits.push((r, Hit::Item(Item::Resume)));
        self.focus_ring(cv, Item::Resume, r);
        y += 52.0 + gap;

        // the 2x2 grid
        let gw = ((w - 8.0) / 2.0).floor();
        let ff = format!("Fast forward {}", v.ff_label);
        let cells: [(Item, &str, Option<&str>); 4] =
            [(Item::SaveState, "Save state", Some("F5")), (Item::LoadState, "Load state…", Some("F7")), (Item::FastForward, ff.as_str(), Some("Tab")), (Item::Controls, "Controls…", None)];
        for (i, (item, label, key)) in cells.iter().enumerate() {
            let r = Rect::new(x + (i % 2) as f32 * (gw + 8.0), y + (i / 2) as f32 * 52.0, gw, 44.0);
            let on = *item == Item::FastForward && v.fast;
            if on {
                cv.fill_rect(r.x, r.y, r.w, r.h, INK);
            } else {
                frame(cv, r, 1.5, INK);
            }
            let st = Style::interface(14.0).color(if on { BG } else { INK });
            text_mid(cv, r.x + 12.0, r.cy(), label, &st);
            if let Some(k) = key {
                let kw = kcap_width(cv, k);
                kcap(cv, r.x + r.w - 12.0 - kw, r.cy(), k, if on { BG } else { MUTED });
            }
            self.hits.push((r, Hit::Item(*item)));
            self.focus_ring(cv, *item, r);
        }
        y += 44.0 + 8.0 + 44.0 + gap;

        // States: the page of four holding the current slot
        let label = Style::label().size(11.0).color(MUTED);
        cv.text(x, y, "States", &label);
        y += 14.0 + 8.0;
        let cw = ((w - 3.0 * 8.0) / 4.0).floor();
        let th = (cw * 9.0 / 10.0).round();
        let first = (v.slot.max(1) - 1) / 4 * 4 + 1;
        let states_top = y;
        for i in 0..4u8 {
            let n = first + i;
            let r = Rect::new(x + i as f32 * (cw + 8.0), y, cw, th);
            let sel = n == v.slot;
            let (caption, cap_color) = match v.slots.get(n) {
                Some(m) => {
                    let lut = crate::pixels::color_lut();
                    if m.broken.is_some() {
                        let grey: Vec<u16> = m.frame_full.iter().map(|&c| crate::pixels::grey555(c)).collect();
                        blit_fit(cv, &grey, crate::config::SCREEN_W, crate::config::SCREEN_H, lut, r);
                    } else {
                        blit_fit(cv, &m.frame_full, crate::config::SCREEN_W, crate::config::SCREEN_H, lut, r);
                    }
                    if sel {
                        frame(cv, Rect::new(r.x - 2.0, r.y - 2.0, r.w + 4.0, r.h + 4.0), 2.0, INK);
                    } else {
                        frame(cv, Rect::new(r.x - 1.0, r.y - 1.0, r.w + 2.0, r.h + 2.0), 1.0, RULE);
                    }
                    (format!("{n} · {}", when(m.saved_at)), if sel { INK } else { MUTED })
                }
                None => {
                    cv.dashed_rect(r.x, r.y, r.w, r.h, 1.5, 4.0, if sel { INK } else { RULE });
                    (format!("{n} · empty"), if sel { INK } else { FADED })
                }
            };
            cv.text(r.x, r.y + th + 6.0, &caption, &Style::data(10.0).color(cap_color));
            self.hits.push((Rect::new(r.x, r.y, r.w, th + 20.0), Hit::Slot(n)));
        }
        self.focus_ring(cv, Item::States, Rect::new(x, states_top, w, th + 20.0));
        y += th + 6.0 + 14.0 + gap;

        // Screen, Palette, Clock
        cv.fill_rect(x, y, w, 1.0, RULE);
        let lab = Style::label().size(11.0).color(MUTED);
        // Screen: Integer · N× | Fill
        let row = Rect::new(x, y, w, row_h);
        text_mid(cv, x, row.cy(), "Screen", &lab);
        let int_label = if v.fit == ScreenFit::Integer { format!("Integer · {}", scale_text.trim_end_matches(" integer")) } else { "Integer".to_string() };
        let segs = segmented(cv, x + w, row.cy(), &[int_label.as_str(), "Fill"], if v.fit == ScreenFit::Integer { 0 } else { 1 });
        self.hits.push((segs[0], Hit::Fit(ScreenFit::Integer)));
        self.hits.push((segs[1], Hit::Fit(ScreenFit::Fill)));
        self.focus_ring(cv, Item::Screen, Rect::new(segs[0].x, segs[0].y, segs[1].x + segs[1].w - segs[0].x, segs[0].h));
        y += row_h;
        cv.fill_rect(x, y - 1.0, w, 1.0, RULE);
        if !v.color_output {
            let row = Rect::new(x, y, w, row_h);
            text_mid(cv, x, row.cy(), "Palette", &lab);
            let st = Style::interface(14.0).color(INK);
            let name = format!("{}…", v.shades.name());
            let nw = cv.measure(&name, &st);
            text_mid(cv, x + w - nw, row.cy(), &name, &st);
            swatches(cv, x + w - nw - 10.0 - 58.0, row.cy() - 11.0, v.shades, 14.0, 20.0, true);
            self.hits.push((row, Hit::Item(Item::Palette)));
            self.focus_ring(cv, Item::Palette, Rect::new(x + w - nw - 68.0, row.cy() - 16.0, nw + 68.0, 32.0));
            y += row_h;
            cv.fill_rect(x, y - 1.0, w, 1.0, RULE);
        }
        let row = Rect::new(x, y, w, clock_h);
        text_mid(cv, x, row.cy(), "Clock", &lab);
        let clock = if v.rtc { "follows this computer" } else { "none in this cartridge" };
        let st = Style::data(12.0).color(INK);
        let cw2 = cv.measure(clock, &st);
        text_mid(cv, x + w - cw2, row.cy(), clock, &st);
        y += clock_h;
        cv.fill_rect(x, y - 1.0, w, 1.0, RULE);

        // Quit to library · .sav written
        let by = (p.y + p.h - if tight { 22.0 } else { PAD_X + 22.0 }).max(y + 22.0);
        let st = Style::interface(15.0).color(MUTED);
        let qw = text_mid(cv, x, by, "Quit to library", &st);
        cv.fill_rect(x, by + 9.0, qw, 1.0, MUTED);
        let q = Rect::new(x, by - 22.0, qw, 44.0);
        self.hits.push((q, Hit::Item(Item::Quit)));
        self.focus_ring(cv, Item::Quit, Rect::new(x - 4.0, by - 14.0, qw + 8.0, 28.0));
        if let Some(t) = v.sav_written {
            let s = format!(".sav written {}", when(t));
            let st = Style::data(11.0).color(FADED);
            let sw = cv.measure(&s, &st);
            text_mid(cv, x + w - sw, by, &s, &st);
        }
    }

    fn palette_panel(&mut self, cv: &mut Canvas, p: Rect, preview: Shades, every: bool) {
        Self::panel_frame(cv, p);
        let (x, w) = (p.x + 2.0 + PAD_X, p.w - 2.0 - 2.0 * PAD_X);
        let tight = p.h < 600.0;
        let (row_h, row_gap) = if tight { (48.0, 6.0) } else { (56.0, 8.0) };
        let mut y = p.y + 16.0;
        // ‹ Paused
        let link = Style::interface(14.0).color(MUTED);
        chevron(cv, x - 2.0, y + 16.0, 16.0, MUTED);
        let lw = text_mid(cv, x + 18.0, y + 16.0, "Paused", &link);
        self.hits.push((Rect::new(x - 4.0, y, lw + 26.0, 32.0), Hit::BackToPaused));
        y += 32.0 + 14.0;
        // PALETTE
        let title = Style::display(34.0).color(INK);
        cv.text(x, y - 4.0, "Palette", &title);
        y += 34.0 + 14.0;
        let reading = Style::reading(15.0).color(MUTED);
        y += cv.paragraph(x, y, w, "Four shades for Game Boy games. Game Boy Color games keep their own colours.", &reading, 1.45, 3) + 14.0;
        cv.text(x, y, "Shades", &Style::label().size(11.0).color(MUTED));
        y += 14.0 + 8.0;
        for (i, s) in Shades::ALL.iter().enumerate() {
            let r = Rect::new(x, y, w, row_h);
            let on = *s == preview;
            if on {
                cv.fill_rect(r.x, r.y, r.w, r.h, BG);
                frame(cv, r, 2.0, INK);
                ring(cv, r);
            } else {
                frame(cv, r, 1.0, RULE);
            }
            radio(cv, r.x + 12.0 + 9.0, r.cy(), on);
            let top = r.cy() - 18.0;
            cv.text(r.x + 12.0 + 18.0 + 12.0, top, s.name(), &Style::interface(15.0).color(INK));
            cv.text(r.x + 12.0 + 18.0 + 12.0, top + 21.0, s.subtitle(), &Style::data(11.0).color(MUTED));
            swatches(cv, r.x + r.w - 12.0 - 72.0, r.cy() - 14.0, *s, 18.0, 28.0, false);
            self.hits.push((r, Hit::Shade(i)));
            y += row_h + row_gap;
        }
        y += 6.0;
        cv.fill_rect(x, y, w, 1.0, RULE);
        y += 12.0;
        let row = Rect::new(x, y, w, 39.0);
        text_mid(cv, x, row.cy(), "Use for", &Style::label().size(11.0).color(MUTED));
        let segs = segmented(cv, x + w, row.cy(), &["This game", "Every GB game"], every as usize);
        self.hits.push((segs[0], Hit::UseFor(false)));
        self.hits.push((segs[1], Hit::UseFor(true)));
        // Keep <name> · Cancel at the bottom
        let by = p.y + p.h - 20.0 - 48.0;
        let st = Style::interface(15.0).color(INK);
        let cw = cv.measure("Cancel", &st) + 36.0;
        let keep = Rect::new(x, by, w - 8.0 - cw, 48.0);
        cv.fill_rect(keep.x, keep.y, keep.w, keep.h, INK);
        let kst = Style::interface_bold(16.0).color(BG);
        let label = format!("Keep {}", preview.name());
        let tw = cv.measure(&label, &kst);
        text_mid(cv, keep.x + (keep.w - tw) / 2.0, keep.cy(), &label, &kst);
        self.hits.push((keep, Hit::Keep));
        let cancel = Rect::new(keep.x + keep.w + 8.0, by, cw, 48.0);
        frame(cv, cancel, 1.5, INK);
        text_mid(cv, cancel.x + 18.0, cancel.cy(), "Cancel", &st);
        self.hits.push((cancel, Hit::Cancel));
    }

    fn resume_panel(&mut self, cv: &mut Canvas, v: &View, p: Rect) {
        Self::panel_frame(cv, p);
        let (x, w) = (p.x + 2.0 + PAD_X, p.w - 2.0 - 2.0 * PAD_X);
        let mut y = Self::panel_head(cv, x, p.y + PAD_X, w, &format!("{} · where you left off", v.game)) + 16.0;
        let title = Style::display(34.0).color(INK);
        cv.text(x, y - 4.0, "Resume?", &title);
        y += 34.0 + 14.0;
        let reading = Style::reading(15.0).color(MUTED);
        y += cv.paragraph(x, y, w, "The picture is where you quit last time. Resume from there, or start the game from the beginning.", &reading, 1.45, 4) + 16.0;
        let r = Rect::new(x, y, w, 52.0);
        cv.fill_rect(r.x, r.y, r.w, r.h, INK);
        let st = Style::interface_bold(18.0).color(BG);
        let tw = cv.measure("Resume", &st);
        let kw = kcap_width(cv, "Enter");
        let x0 = r.x + (r.w - tw - 12.0 - kw) / 2.0;
        text_mid(cv, x0, r.cy(), "Resume", &st);
        kcap(cv, x0 + tw + 12.0, r.cy(), "Enter", BG);
        self.hits.push((r, Hit::ResumeYes));
        y += 52.0 + 8.0;
        let r = Rect::new(x, y, w, 44.0);
        frame(cv, r, 1.5, INK);
        let st = Style::interface(14.0).color(INK);
        text_mid(cv, r.x + 12.0, r.cy(), "Start over", &st);
        let kw = kcap_width(cv, "Esc");
        kcap(cv, r.x + r.w - 12.0 - kw, r.cy(), "Esc", MUTED);
        self.hits.push((r, Hit::ResumeNo));
    }
}

// --- small parts ---------------------------------------------------------------------------------

/// `HH:MM` today, else the day (`Oct 3`).
pub fn when(t: SystemTime) -> String {
    let local: chrono::DateTime<chrono::Local> = t.into();
    when_at(local, chrono::Local::now())
}

pub fn when_at<Tz: chrono::TimeZone>(t: chrono::DateTime<Tz>, now: chrono::DateTime<Tz>) -> String
where
    Tz::Offset: std::fmt::Display,
{
    if t.date_naive() == now.date_naive() { t.format("%H:%M").to_string() } else { t.format("%b %-d").to_string() }
}

/// Text vertically centred on `cy`. Returns its width.
fn text_mid(cv: &mut Canvas, x: f32, cy: f32, text: &str, st: &Style) -> f32 {
    let (asc, desc, _) = cv.fonts.line_metrics(st.face, st.size);
    cv.text_baseline(x, (cy + (asc - desc) / 2.0).round(), text, st)
}

/// A rectangle outline `t` px thick, inside `r`.
fn frame(cv: &mut Canvas, r: Rect, t: f32, c: Rgb) {
    cv.fill_rect(r.x, r.y, r.w, t, c);
    cv.fill_rect(r.x, r.y + r.h - t, r.w, t, c);
    cv.fill_rect(r.x, r.y, t, r.h, c);
    cv.fill_rect(r.x + r.w - t, r.y, t, r.h, c);
}

/// The focus mark: a 3 px ink outline 3 px outside `r`.
fn ring(cv: &mut Canvas, r: Rect) {
    frame(cv, Rect::new(r.x - 6.0, r.y - 6.0, r.w + 12.0, r.h + 12.0), 3.0, INK);
}

fn kcap_width(cv: &mut Canvas, label: &str) -> f32 {
    (cv.measure(label, &Style::data(12.0)) + 12.0).max(26.0).round()
}

/// The mocks' keycap: mono 12, at least 26×24, a 1.5 px border in the text colour. Centred on
/// `cy`; returns its width.
fn kcap(cv: &mut Canvas, x: f32, cy: f32, label: &str, c: Rgb) -> f32 {
    let w = kcap_width(cv, label);
    let r = Rect::new(x, (cy - 12.0).round(), w, 24.0);
    frame(cv, r, 1.5, c);
    let st = Style::data(12.0).color(c);
    let tw = cv.measure(label, &st);
    text_mid(cv, x + (w - tw) / 2.0, r.cy(), label, &st);
    w
}

/// A segmented control ending at `right`, centred on `cy`: 36 px buttons in a 1.5 px ink frame,
/// the chosen one ink with dark text. Returns the buttons' rectangles.
fn segmented(cv: &mut Canvas, right: f32, cy: f32, labels: &[&str], chosen: usize) -> Vec<Rect> {
    let st = Style::interface(13.0);
    let widths: Vec<f32> = labels.iter().map(|l| cv.measure(l, &st) + 24.0).collect();
    let total: f32 = widths.iter().sum::<f32>() + 3.0;
    let outer = Rect::new((right - total).round(), (cy - 19.5).round(), total, 39.0);
    frame(cv, outer, 1.5, INK);
    let mut x = outer.x + 1.5;
    let mut out = Vec::new();
    for (i, (l, bw)) in labels.iter().zip(&widths).enumerate() {
        let r = Rect::new(x, outer.y + 1.5, *bw, 36.0);
        if i == chosen {
            cv.fill_rect(r.x, r.y, r.w, r.h, INK);
        }
        text_mid(cv, r.x + 12.0, r.cy(), l, &st.color(if i == chosen { BG } else { INK }));
        out.push(r);
        x += bw;
    }
    out
}

/// The four shades of `s` side by side, `w` x `h` each, from (x, y); `framed` adds the 1 px rule.
fn swatches(cv: &mut Canvas, x: f32, y: f32, s: Shades, w: f32, h: f32, framed: bool) {
    if framed {
        frame(cv, Rect::new(x - 1.0, y - 1.0, 4.0 * w + 2.0, h + 2.0), 1.0, RULE);
    }
    for (i, c) in s.colors().iter().enumerate() {
        cv.fill_rect(x + i as f32 * w, y, w, h, *c);
    }
}

fn radio(cv: &mut Canvas, cx: f32, cy: f32, on: bool) {
    cv.stroke_circle(cx, cy, 8.0, 1.5, if on { INK } else { MUTED });
    if on {
        cv.circle(cx, cy, 4.5, INK);
    }
}

/// `‹` (the mocks' 24-unit chevron) in a `size` box whose left edge is `x`, centred on `cy`.
fn chevron(cv: &mut Canvas, x: f32, cy: f32, size: f32, c: Rgb) {
    let k = size / 24.0;
    let (ox, oy) = (x, cy - size / 2.0);
    let mut pb = PathBuilder::new();
    pb.move_to(ox + 15.0 * k, oy + 5.0 * k);
    pb.line_to(ox + 8.0 * k, oy + 12.0 * k);
    pb.line_to(ox + 15.0 * k, oy + 19.0 * k);
    if let Some(p) = pb.finish() {
        cv.stroke_path(&p, 1.8, c, true, Transform::identity());
    }
}

fn pause_icon(cv: &mut Canvas, x: f32, y: f32, size: f32, c: Rgb) {
    let k = size / 24.0;
    cv.fill_rect(x + 6.0 * k, y + 5.0 * k, 4.0 * k, 14.0 * k, c);
    cv.fill_rect(x + 14.0 * k, y + 5.0 * k, 4.0 * k, 14.0 * k, c);
}

fn fullscreen_icon(cv: &mut Canvas, x: f32, y: f32, size: f32, c: Rgb) {
    let k = size / 24.0;
    let mut pb = PathBuilder::new();
    let pt = |a: f32, b: f32| (x + a * k, y + b * k);
    for corner in [[(4.0, 9.0), (4.0, 4.0), (9.0, 4.0)], [(20.0, 9.0), (20.0, 4.0), (15.0, 4.0)], [(4.0, 15.0), (4.0, 20.0), (9.0, 20.0)], [(20.0, 15.0), (20.0, 20.0), (15.0, 20.0)]] {
        let (a, b, d) = (pt(corner[0].0, corner[0].1), pt(corner[1].0, corner[1].1), pt(corner[2].0, corner[2].1));
        pb.move_to(a.0, a.1);
        pb.line_to(b.0, b.1);
        pb.line_to(d.0, d.1);
    }
    if let Some(p) = pb.finish() {
        cv.stroke_path(&p, 1.8, c, true, Transform::identity());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::slots::SlotSet;
    use crate::ui::text::Fonts;

    fn frame_of(seed: u16) -> Vec<u16> {
        (0..160 * 144).map(|i| ((i % 160 / 40) as u16 + seed) & 3).collect()
    }

    pub fn view<'a>(fb: &'a [u16], lut: &'a [u32], slots: &'a SlotSet) -> View<'a> {
        View {
            fb,
            lut,
            game: "Tetris",
            fps: 59.73,
            color_output: false,
            color_mode: false,
            shades: Shades::PeaSoup,
            slots,
            slot: 1,
            fast: false,
            ff_label: "2×",
            fit: ScreenFit::Integer,
            fixed_scale: None,
            sav_written: None,
            rtc: false,
            toast: None,
            fullscreen: false,
        }
    }

    #[test]
    fn the_picture_is_4x_and_centred_at_the_design_size() {
        let main = Rect::new(0.0, HEAD_H, 1280.0, 800.0 - HEAD_H - FOOT_H);
        let (r, t) = picture_rect(main, ScreenFit::Integer, None);
        assert_eq!((r.x, r.y, r.w, r.h), (320.0, 118.0, 640.0, 576.0));
        assert_eq!(t, "4× integer");
        // paused: the main area is 880 wide, the picture stays 4× in its middle
        let (r, _) = picture_rect(Rect::new(0.0, HEAD_H, 880.0, 700.0), ScreenFit::Integer, None);
        assert_eq!((r.x, r.w), (120.0, 640.0));
        let (r, t) = picture_rect(main, ScreenFit::Integer, Some(2));
        assert_eq!((r.w, r.h, t.as_str()), (320.0, 288.0, "2× integer"));
        let (r, t) = picture_rect(main, ScreenFit::Fill, None);
        assert_eq!((r.h, t.as_str()), (700.0, "fill"));
        assert!((r.w - 777.0).abs() < 1.0, "{}", r.w);
    }

    #[test]
    fn blit_fit_samples_nearest() {
        let mut cv = Canvas::new(400, 300, Fonts::new());
        cv.clear(BG);
        let lut = crate::pixels::dmg_lut(Shades::Paper);
        let fb = frame_of(0);
        blit_fit(&mut cv, &fb, 160, 144, &lut, Rect::new(10.0, 10.0, 240.0, 216.0));
        assert_eq!(cv.pixel(10, 10), Shades::Paper.colors()[0]);
        assert_eq!(cv.pixel(10 + 60, 20), Shades::Paper.colors()[1], "column 40 at 1.5×");
        assert_eq!(cv.pixel(9, 10), BG);
        assert_eq!(cv.pixel(250, 10), BG);
        // whole-number sizes take the exact path
        blit_fit(&mut cv, &fb, 160, 144, &lut, Rect::new(0.0, 0.0, 160.0, 144.0));
        assert_eq!(cv.pixel(159, 0), Shades::Paper.colors()[3]);
    }

    #[test]
    fn pause_navigation_and_activation() {
        let fb = frame_of(0);
        let lut = crate::pixels::dmg_lut(Shades::PeaSoup);
        let slots = SlotSet::default();
        let v = view(&fb, &lut, &slots);
        let mut s = GameScreen::new();
        s.pause();
        let act = |a: Action| UiInput { actions: vec![a], ..UiInput::default() };
        let enter = UiInput { pressed: vec![Key::Enter], ..UiInput::default() };
        assert_eq!(s.update(&enter, &v), Outcome::Resume, "Resume is focused first");
        s.update(&act(Action::Down), &v);
        assert_eq!((s.focus, s.update(&enter, &v)), (Item::SaveState, Outcome::SaveState));
        s.update(&act(Action::Right), &v);
        assert_eq!((s.focus, s.update(&enter, &v)), (Item::LoadState, Outcome::LoadStates));
        s.update(&act(Action::Down), &v);
        assert_eq!((s.focus, s.update(&enter, &v)), (Item::FastForward, Outcome::ToggleFast));
        s.update(&act(Action::Down), &v);
        s.update(&act(Action::Down), &v);
        assert_eq!(s.focus, Item::States);
        assert_eq!(s.update(&act(Action::Right), &v), Outcome::SelectSlot(2));
        assert_eq!(s.update(&act(Action::Left), &v), Outcome::SelectSlot(8), "wraps");
        assert_eq!(s.update(&enter, &v), Outcome::None, "an empty slot does not load");
        s.update(&act(Action::Down), &v);
        assert_eq!(s.update(&enter, &v), Outcome::SetFit(ScreenFit::Fill));
        assert_eq!(s.update(&act(Action::Left), &v), Outcome::SetFit(ScreenFit::Integer));
        s.update(&act(Action::Down), &v);
        assert_eq!(s.focus, Item::Palette);
        assert_eq!(s.update(&enter, &v), Outcome::None);
        assert_eq!(s.mode, Mode::Palette { preview: Shades::PeaSoup, before: Shades::PeaSoup, every: false }, "This game first");
        // the palette panel: ↑↓ preview, ←→ use for, Enter keeps, Esc cancels
        assert_eq!(s.update(&act(Action::Down), &v), Outcome::Preview(Shades::Pocket));
        assert_eq!(s.update(&act(Action::Down), &v), Outcome::Preview(Shades::Backlight));
        s.update(&act(Action::Left), &v);
        assert_eq!(s.update(&enter, &v), Outcome::KeepPalette { shades: Shades::Backlight, every: false });
        assert_eq!((s.mode.clone(), s.focus), (Mode::Paused, Item::Palette));
        s.update(&enter, &v);
        let esc = UiInput { pressed: vec![Key::Escape], ..UiInput::default() };
        assert_eq!(s.update(&esc, &v), Outcome::CancelPalette);
        assert_eq!(s.mode, Mode::Paused);
        s.update(&act(Action::Down), &v);
        assert_eq!((s.focus, s.update(&enter, &v)), (Item::Quit, Outcome::QuitToLibrary));
        // a Color game has no Palette row
        let mut cv = v;
        cv.color_output = true;
        let mut s = GameScreen::new();
        s.pause();
        s.focus = Item::Screen;
        s.update(&act(Action::Down), &cv);
        assert_eq!(s.focus, Item::Quit);
    }

    #[test]
    fn the_resume_question() {
        let fb = frame_of(0);
        let lut = crate::pixels::dmg_lut(Shades::PeaSoup);
        let slots = SlotSet::default();
        let v = view(&fb, &lut, &slots);
        let mut s = GameScreen::new();
        s.mode = Mode::Resume;
        assert_eq!(s.update(&UiInput { pressed: vec![Key::Enter], ..UiInput::default() }, &v), Outcome::AnswerResume(true));
        assert_eq!(s.update(&UiInput { pressed: vec![Key::Escape], ..UiInput::default() }, &v), Outcome::AnswerResume(false));
    }

    #[test]
    fn renders_each_face_and_the_mouse_follows_the_layout() {
        let fb = frame_of(1);
        let lut = crate::pixels::dmg_lut(Shades::PeaSoup);
        let slots = SlotSet::default();
        let v = view(&fb, &lut, &slots);
        let mut cv = Canvas::new(1280, 800, Fonts::new());
        let mut s = GameScreen::new();
        s.render(&mut cv, &v);
        // the picture at 4×, the head's rule, nothing over the picture
        assert_eq!(cv.pixel(330, 130), Shades::PeaSoup.colors()[1]);
        assert_eq!(cv.pixel(640, 55), RULE);
        assert_eq!(cv.pixel(640, 800 - 44), RULE);
        assert_eq!(cv.pixel(5, 400), BG);
        let (pause, _) = *s.hits.iter().find(|(_, h)| *h == Hit::HeadPause).unwrap();
        let click = UiInput { mouse: (pause.x + 5.0, pause.y + 5.0), clicked: true, ..UiInput::default() };
        assert_eq!(s.update(&click, &v), Outcome::Pause);
        let (lib, _) = *s.hits.iter().find(|(_, h)| *h == Hit::Library).unwrap();
        assert_eq!(s.update(&UiInput { mouse: (lib.x + 5.0, lib.y + 20.0), clicked: true, ..UiInput::default() }, &v), Outcome::QuitToLibrary);
        // paused: the scrim darkens the picture, the panel has its ink rule
        s.pause();
        s.render(&mut cv, &v);
        let c = cv.pixel(200, 400);
        let want = Shades::PeaSoup.colors()[1].map(|v| (v as f32 * (1.0 - SCRIM_ALPHA)).round() as u8);
        for i in 0..3 {
            assert!((c[i] as i32 - want[i] as i32).abs() <= 2, "{c:?} vs {want:?}");
        }
        assert_eq!(cv.pixel(880, 400), INK, "the panel's left rule");
        assert_eq!(cv.pixel(1000, 780), BG, "the foot");
        // palette: no scrim
        s.open_palette(Shades::Pocket);
        s.render(&mut cv, &v);
        assert_eq!(cv.pixel(130, 130), Shades::PeaSoup.colors()[1], "the picture is drawn clear (the app passes the preview's table)");
    }

    #[test]
    fn times_read_as_the_clock_or_the_day() {
        use chrono::TimeZone;
        let now = chrono::Utc.with_ymd_and_hms(2026, 10, 5, 14, 3, 0).unwrap();
        assert_eq!(when_at(chrono::Utc.with_ymd_and_hms(2026, 10, 5, 9, 7, 0).unwrap(), now), "09:07");
        assert_eq!(when_at(chrono::Utc.with_ymd_and_hms(2026, 10, 3, 9, 7, 0).unwrap(), now), "Oct 3");
    }
}
