//! Application state machine: which screen is up, the running game session, and the per-frame
//! update/render split that `main.rs` drives.
//!
//! Screens: Library (01), the game window with its pause and palette panels (`screens::game`),
//! Save states (03), Settings (04). Only the game window, playing, advances the emulator.

use crate::audio::AudioOut;
use crate::config::{self, Cli, AUDIO_PACE_MAX_ADJUST, FAST_FORWARD_PRESENT, TITLE_REFRESH};
use crate::debug_ui::{self, Hotkey, HotkeyMap, TitleInfo};
use crate::glue::{local_now, Machine, GB_SLOTS};
use crate::library::Library;
use crate::pacing::{paced_period, FpsCounter, Pacer};
use crate::pixels::Shades;
use crate::rewind::Rewind;
use crate::saves::SaveManager;
use crate::screens::game::{GameScreen, Mode, Outcome, View};
use crate::screens::library::{LibraryOutcome, LibraryScreen};
use crate::screens::settings::{SettingsCtx, SettingsOutcome, SettingsScreen};
use crate::screens::states::{StatesCtx, StatesOutcome, StatesScreen};
use crate::settings::{AudioMode, PictureSize, ResumeMode, Settings};
use crate::slots::{self, SlotSet};
use crate::ui::fmt::frames_to_secs;
use crate::ui::input::{KeyMap, PadMap, UiInput};
use crate::ui::{self, Canvas, Fonts};
use crate::window::Video;
use anyhow::Result;
use olive_core::{Gb, Model, StopReason};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Back {
    Library,
    Game,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Library,
    Game,
    SaveStates { back: Back },
    Settings { back: Back },
}

pub const TOAST_TIME: Duration = Duration::from_millis(1500);
/// Frames between rewind states (rewinding plays back at this many times real speed).
pub const REWIND_EVERY: u64 = 2;

/// The title a ROM file gives the game: the library's display name of its file name, else the
/// file stem.
/// A slot error or `broken` reason that means "written by another state version": basket-app
/// words it "state format N, this build reads M", olive-core "save state version N; this build
/// reads version M".
fn old_version(why: &str) -> bool {
    why.contains("state format") || why.contains("save state version")
}

/// The pads' rumble strength for a frame whose motor state was `motor`, with the Rumble setting
/// `enabled`.
pub fn rumble_strength(motor: bool, enabled: bool) -> f32 {
    if motor && enabled { 1.0 } else { 0.0 }
}

/// How far the MBC7 tilt moves per frame toward the held direction (full tilt in 10 frames).
const TILT_STEP: f32 = 0.1;

pub fn game_title(rom: &Path) -> String {
    let file = rom.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    match crate::library::names::from_file_name(&file) {
        Some(n) => n.title,
        None => rom.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "Game Boy".into()),
    }
}

/// A loaded game and everything that runs it.
pub struct Session {
    pub gb: Gb,
    /// MBC7 tilt from the D-pad, eased per frame (see `set_buttons`).
    tilt: (f32, f32),
    /// The rumble motor over the real frames since [`Session::take_rumble`]: `None` when no
    /// frame ran, else whether the motor ran.
    rumble: Option<bool>,
    pub rom: PathBuf,
    pub game: String,
    pub saves: SaveManager,
    pub slots: SlotSet,
    pub audio: Option<AudioOut>,
    pub pacer: Pacer,
    pub fps: FpsCounter,
    pub paused: bool,
    /// Fast-forward is switched on (Tab); it runs only while not paused.
    pub ff_on: bool,
    pub fast: bool,
    was_fast: bool,
    /// Frames emulated in this session (also the autosave clock).
    pub frames: u64,
    samples: Vec<[i16; 2]>,
    last_present: Instant,
    last_title: Instant,
    pub started: Instant,
    pub toast: Option<(String, Instant)>,
    /// Host time of the last `step()` and the wall time between the last two steps.
    pub host_ms: f64,
    pub paced_ms: f64,
    last_step: Option<Instant>,
    /// Frames between `.sav` writes (Settings › Saves).
    pub autosave_frames: u64,
    /// The CPU locked up on an illegal opcode (reported once).
    pub locked: bool,
    /// The last seconds of play (Settings › Rewind), and whether the last frame went backwards.
    pub rewind: Rewind,
    rewinding: bool,
    /// The buttons held, re-applied after every state load.
    input: u8,
    /// Frames run ahead of the real one and shown in its place (Settings › Run-ahead, 0-2).
    pub run_ahead: u8,
    /// The resume question is up, over this picture (BGR555: the place the last session quit).
    pub resume_prompt: Option<Vec<u16>>,
    /// The palette of this Game Boy game.
    pub shades: Shades,
    /// When the battery save was last written (the file's time at start).
    pub sav_written: Option<SystemTime>,
}

impl Session {
    pub fn new(rom: &Path, model: Option<Model>, audio_mode: AudioMode, device: Option<&str>, volume: u8) -> Result<Self> {
        let mut gb = olive_test::build_gb(rom, model)?;
        let game = match game_title(rom) {
            t if t.is_empty() => gb.header.title.clone(),
            t => t,
        };
        let code = crate::glue::code_of(gb.rom_crc32());
        let h = &gb.header;
        let save = crate::glue::save_kind(h.battery, h.rtc);
        println!("rom: {game} [{code}] {:?} {:?}, {}", gb.model(), h.mapper, crate::glue::save_name(&save));
        let saves = SaveManager::new(olive_test::save_path_for(rom));
        match saves.load(&mut Machine::new(&mut gb, Shades::PeaSoup)) {
            Ok(true) => println!("loaded save {}", saves.path().display()),
            Ok(false) => {}
            Err(e) => eprintln!("warning: {e:#}"),
        }
        // the cartridge clock follows this computer: catch up on the time since the save
        gb.set_host_time(local_now());
        let sav_written = gb.save_data().and_then(|_| std::fs::metadata(saves.path()).and_then(|m| m.modified()).ok());
        let slots = crate::glue::scan_slots(rom);
        let audio = if audio_mode == AudioMode::Off {
            None
        } else {
            match AudioOut::open_on(olive_core::apu::SAMPLE_RATE as f64, audio_mode == AudioMode::Muted, device, config::AUDIO_BUFFERING) {
                Ok(a) => {
                    a.set_gain(crate::audio::volume_gain(volume));
                    Some(a)
                }
                Err(e) => {
                    eprintln!("warning: audio unavailable ({e:#}); running without sound");
                    None
                }
            }
        };
        let now = Instant::now();
        Ok(Session {
            gb,
            rom: rom.to_path_buf(),
            game,
            saves,
            slots,
            audio,
            pacer: Pacer::new(),
            fps: FpsCounter::new(),
            paused: false,
            ff_on: false,
            fast: false,
            was_fast: false,
            frames: 0,
            samples: Vec::with_capacity(4096),
            last_present: now,
            last_title: now,
            started: now,
            toast: None,
            host_ms: 0.0,
            paced_ms: 0.0,
            last_step: None,
            autosave_frames: 60,
            locked: false,
            rewind: Rewind::new(0),
            rewinding: false,
            input: 0,
            run_ahead: 0,
            resume_prompt: None,
            tilt: (0.0, 0.0),
            rumble: None,
            shades: Shades::PeaSoup,
            sav_written,
        })
    }


    /// Run one emulated frame and feed audio/saves; fast-forward drops audio.
    pub fn step(&mut self) {
        let t0 = Instant::now();
        if let Some(last) = self.last_step {
            self.paced_ms = t0.duration_since(last).as_secs_f64() * 1000.0;
        }
        self.last_step = Some(t0);
        if self.rewinding {
            self.rewinding = false;
            self.resync();
        }
        let stop = self.gb.run_frame();
        // before run-ahead, whose frames are thrown away
        let motor = self.gb.take_rumble();
        self.rumble = Some(self.rumble.unwrap_or(false) | motor);
        if self.rewind.enabled() && self.frames.is_multiple_of(REWIND_EVERY) {
            self.rewind.push(self.gb.save_state());
        }
        self.host_ms = t0.elapsed().as_secs_f64() * 1000.0;
        self.frames += 1;
        if stop == StopReason::Locked && !self.locked {
            self.locked = true;
            self.show_toast("The game stopped (illegal instruction)");
        }
        self.gb.drain_audio(&mut self.samples);
        if let Some(a) = &mut self.audio
            && !self.fast
        {
            a.push(&self.samples);
        }
        self.samples.clear();
        self.saves.poll(&mut Machine::new(&mut self.gb, self.shades));
        if self.frames.is_multiple_of(self.autosave_frames.max(1)) {
            self.flush_save();
        }
        self.run_ahead_frames();
        self.fps.tick();
    }

    /// Run-ahead: from the real frame just played, run `run_ahead` more with the same input,
    /// keep their picture and throw away their sound, then load the real frame back. The game
    /// reacts to a press `run_ahead` frames sooner on screen; rewind and saves only ever see
    /// real frames. `load_state` keeps the live frame buffer.
    fn run_ahead_frames(&mut self) {
        if self.run_ahead == 0 || self.fast || self.locked {
            return;
        }
        let real = self.gb.save_state();
        for _ in 0..self.run_ahead {
            self.gb.run_frame();
        }
        self.gb.drain_audio(&mut self.samples);
        self.samples.clear();
        if self.gb.load_state(&real).is_ok() {
            self.gb.set_buttons(self.input);
        }
    }

    pub fn flush_save(&mut self) {
        match self.saves.flush(&mut Machine::new(&mut self.gb, self.shades)) {
            Ok(true) => {
                self.sav_written = Some(SystemTime::now());
                println!("save written: {}", self.saves.path().display());
            }
            Ok(false) => {}
            Err(e) => eprintln!("save failed: {e:#}"),
        }
    }

    /// Write the battery save now (F6). Returns whether the cartridge has one.
    pub fn write_save_now(&mut self) -> Result<bool> {
        let r = self.saves.force_write(&mut Machine::new(&mut self.gb, self.shades));
        if matches!(r, Ok(true)) {
            self.sav_written = Some(SystemTime::now());
        }
        r
    }

    /// Audio queue reset after a state load or a fast-forward edge.
    pub fn resync(&mut self) {
        if let Some(a) = &mut self.audio {
            a.flush();
        }
        self.pacer.reset();
        self.fps.reset();
    }

    /// Apply the fast-forward switch: it runs while switched on and not paused.
    pub fn update_fast(&mut self) {
        self.fast = self.ff_on && !self.paused;
        if self.fast != self.was_fast {
            self.resync();
            self.was_fast = self.fast;
        }
    }

    pub fn set_paused(&mut self, paused: bool) {
        if self.paused != paused {
            self.paused = paused;
            if !paused {
                // play goes on: the cartridge clock catches up on the pause
                self.gb.set_host_time(local_now());
                self.pacer.reset();
                self.fps.reset();
            }
        }
        self.update_fast();
    }

    /// Play one frame backwards: load the newest rewind state and run a frame from it (the
    /// picture is not part of a state), without sound. False when there is nothing left.
    pub fn rewind_step(&mut self) -> bool {
        if !self.rewinding {
            // the newest state is this frame (or the one before): start one further back
            self.rewind.pop();
        }
        let Some(state) = self.rewind.pop() else { return false };
        if self.gb.load_state(&state).is_err() {
            self.rewind.clear();
            return false;
        }
        self.rewinding = true;
        self.locked = false;
        self.gb.set_buttons(self.input);
        self.gb.run_frame();
        self.gb.take_rumble();
        self.rumble = Some(false);
        self.gb.drain_audio(&mut self.samples);
        self.samples.clear();
        self.fps.tick();
        true
    }

    /// Whether the rumble motor ran during the frames played since the last call; `None` when
    /// no frame was played (paused), so the pads' own timeout stops the motors.
    pub fn take_rumble(&mut self) -> Option<bool> {
        self.rumble.take()
    }

    /// Seconds of rewind to keep (0 = off).
    pub fn set_rewind_seconds(&mut self, secs: u32) {
        self.rewind.set_capacity((secs as f64 * config::fps() / REWIND_EVERY as f64).round() as usize);
    }

    /// The buttons held (the core's bit order). On an MBC7 cart (Kirby Tilt 'n' Tumble) the
    /// D-pad also tilts the cart: each call eases the tilt a step toward the held direction, so a
    /// tap nudges and a hold leans all the way. The game still sees the D-pad for its menus.
    pub fn set_buttons(&mut self, mask: u16) {
        self.input = mask as u8;
        self.gb.set_buttons(self.input);
        if self.gb.header.mapper == olive_core::MapperKind::Mbc7 {
            use olive_core::button::{DOWN, LEFT, RIGHT, UP};
            let held = self.input;
            let target = |pos: u8, neg: u8| (held & pos != 0) as i8 as f32 - (held & neg != 0) as i8 as f32;
            let ease = |cur: f32, to: f32| cur + (to - cur).clamp(-TILT_STEP, TILT_STEP);
            self.tilt = (ease(self.tilt.0, target(RIGHT, LEFT)), ease(self.tilt.1, target(DOWN, UP)));
            self.gb.set_tilt(self.tilt.0, self.tilt.1);
        }
    }

    /// Power-cycle (the battery save and the clock stay).
    pub fn reset(&mut self) {
        self.flush_save();
        self.gb.reset();
        self.gb.set_host_time(local_now());
        self.locked = false;
        self.resync();
    }

    /// Play time as the design counts it: frames rendered by the machine.
    pub fn play_secs(&self) -> u64 {
        frames_to_secs(self.gb.frame_count(), config::fps())
    }

    pub fn show_toast(&mut self, text: impl Into<String>) {
        let text = text.into();
        println!("{text}");
        self.toast = Some((text, Instant::now()));
    }

    /// The toast still showing at `now`.
    pub fn toast_at(&mut self, now: Instant) -> Option<&str> {
        if let Some((_, t)) = &self.toast
            && now.duration_since(*t) >= TOAST_TIME
        {
            self.toast = None;
        }
        self.toast.as_ref().map(|(s, _)| s.as_str())
    }

    /// Save the machine into `slot`.
    pub fn save_slot(&mut self, slot: u8) -> Result<()> {
        let play = self.play_secs();
        let meta = GB_SLOTS.save(&Machine::new(&mut self.gb, self.shades), &self.rom, slot, play)?;
        self.slots.set(meta);
        Ok(())
    }

    /// `--slot N`: load `slot` into the freshly booted machine. A failed load leaves the boot
    /// untouched (the core swaps in the decoded state only on success), so play goes on from it.
    pub fn load_start_slot(&mut self, slot: u8) -> bool {
        match self.load_slot(slot) {
            Ok(()) => {
                println!("loaded slot {slot}");
                true
            }
            Err(e) => {
                eprintln!("error: slot {slot}: {e}; starting from a fresh boot");
                // Not blocking: the game boots fresh and says why in the status line.
                let why = match &e {
                    slots::SlotError::Missing => format!("Slot {slot} is empty"),
                    _ if old_version(&e.to_string()) => format!("Slot {slot} is from an older version of Olive; started fresh"),
                    _ => format!("Couldn't load slot {slot}; started fresh"),
                };
                self.show_toast(why);
                false
            }
        }
    }

    pub fn load_slot(&mut self, slot: u8) -> Result<(), slots::SlotError> {
        let meta = GB_SLOTS.load(&mut Machine::new(&mut self.gb, self.shades), &self.rom, slot)?;
        self.slots.set(meta);
        self.state_loaded();
        Ok(())
    }

    fn state_loaded(&mut self) {
        self.locked = false;
        self.gb.set_buttons(self.input);
        // the clock follows this computer, not the state's moment
        self.gb.set_host_time(local_now());
        self.resync();
    }

    /// Keep the place on quitting (`RESUME_SLOT`, never one of the eight).
    pub fn save_resume(&mut self) -> Result<()> {
        let play = self.play_secs();
        GB_SLOTS.save(&Machine::new(&mut self.gb, self.shades), &self.rom, crate::glue::RESUME_SLOT, play)?;
        Ok(())
    }

    /// The picture of a loadable resume state, if there is one.
    pub fn resume_picture(&self) -> Option<Vec<u16>> {
        match GB_SLOTS.read_meta(&self.rom, crate::glue::RESUME_SLOT) {
            Ok(m) if m.broken.is_none() => Some(m.frame_full),
            Ok(m) => {
                let why = m.broken.unwrap_or_default();
                eprintln!("resume: {why}");
                None
            }
            Err(_) => None,
        }
    }

    /// Go back to where the last session quit.
    pub fn load_resume(&mut self) -> Result<(), slots::SlotError> {
        GB_SLOTS.load(&mut Machine::new(&mut self.gb, self.shades), &self.rom, crate::glue::RESUME_SLOT)?;
        self.state_loaded();
        Ok(())
    }

    /// At the start of a game: resume straight away, or ask, when there is a place to resume.
    pub fn offer_resume(&mut self, mode: ResumeMode) {
        if mode == ResumeMode::Off {
            return;
        }
        let Some(picture) = self.resume_picture() else {
            // A resume point this build cannot load (an older state format, or damaged): the
            // game starts fresh and says so, without asking or stopping.
            if let Ok(m) = GB_SLOTS.read_meta(&self.rom, crate::glue::RESUME_SLOT)
                && let Some(why) = m.broken
            {
                self.show_toast(if old_version(&why) {
                    "Couldn't resume: the save state is from an older version of Olive"
                } else {
                    "Couldn't resume: the save state is damaged"
                });
            }
            return;
        };
        if mode == ResumeMode::Always {
            self.answer_resume(true);
        } else {
            self.set_paused(true);
            self.resume_prompt = Some(picture);
        }
    }

    /// The answer: resume (true) or start over; play starts either way.
    pub fn answer_resume(&mut self, resume: bool) {
        self.resume_prompt = None;
        self.set_paused(false);
        if resume {
            match self.load_resume() {
                Ok(()) => self.show_toast("Resumed where you left off"),
                Err(e) => {
                    eprintln!("resume: {e}");
                    self.show_toast("Couldn't resume");
                }
            }
        }
    }

    pub fn title(&self) -> String {
        debug_ui::format_title(&TitleInfo { game: &self.game, fps: self.fps.fps, paused: self.paused, fast_forward: self.fast })
    }
}

/// Run-time options: the command line plus what the settings file resolved to.
#[derive(Clone, Debug)]
pub struct RunOptions {
    pub fullspeed: bool,
    pub exit_after: Option<u64>,
    /// Fixed picture scale (`--scale N` or Settings › Picture size); None = largest that fits.
    pub scale: Option<u32>,
    /// `--scale N` was given: the window opens at exactly the picture's size (plus the chrome).
    pub exact_window: bool,
    /// `--fullscreen`: borderless at the display size for this run (the window size isn't saved).
    pub fullscreen: bool,
    /// `--exit-on-quit`: Quit to library ends the program instead of opening the library.
    pub exit_on_quit: bool,
    /// `--model`.
    pub model: Option<Model>,
}

pub struct App {
    pub screen: Screen,
    pub session: Option<Session>,
    pub keymap: KeyMap,
    pub padmap: PadMap,
    pub hotkeys: HotkeyMap,
    pub opts: RunOptions,
    pub canvas: Canvas,
    pub quit: bool,
    /// Current slot (1..=8): what in-game F5/F7 act on; the last slot used in any menu.
    pub slot_cursor: u8,
    pub library: Library,
    library_screen: LibraryScreen,
    pub game_screen: GameScreen,
    /// The window title names the game; in the library it is set once.
    title_is_library: bool,
    pub settings: Settings,
    settings_path: Option<PathBuf>,
    settings_screen: SettingsScreen,
    audio_devices: Vec<String>,
    /// A connected gamepad has motors (the main loop keeps it current; Settings greys Rumble
    /// out without one).
    pub rumble_supported: bool,
    /// Settings changed: re-apply to the video/audio/session on the next loop iteration.
    pub settings_dirty: bool,
    /// Fast-forward speed limit as a multiple of real time (None = as fast as the host allows).
    pub ff_limit: Option<u32>,
    /// The save-states screen while it is open, and (without a session) the game it shows.
    states: Option<StatesScreen>,
    states_rom: Option<(PathBuf, String, SlotSet)>,
    /// Frame step requested while paused (N).
    step: bool,
    pad_pause: crate::input::PadPause,
    /// Full screen on/off was asked for (F11, the head's button); `main` reopens the window.
    pub fullscreen_request: bool,
}

/// The folder name under the user's config and cache dirs.
pub const APP_DIR: &str = "olive";

impl App {
    pub fn new(cli: &Cli) -> Result<Self> {
        let settings_path = Settings::default_path();
        let settings = settings_path.as_deref().map(Settings::load).unwrap_or_default();
        Self::with_settings(cli, settings, settings_path)
    }

    /// An app over `settings` (`settings_path` None: nothing is written, for tests).
    pub fn with_settings(cli: &Cli, mut settings: Settings, settings_path: Option<PathBuf>) -> Result<Self> {
        settings.apply_cli(cli);
        let scale = match (cli.scale, settings.picture) {
            (Some(n), _) => Some(n),
            (None, PictureSize::Fixed(n)) => Some(n),
            (None, PictureSize::Largest) => None,
        };
        let model = cli.model.as_deref().map(olive_test::parse_model).transpose()?;
        let opts = RunOptions { fullspeed: cli.fullspeed, exit_after: cli.exit_after, scale, exact_window: cli.scale.is_some(), fullscreen: cli.fullscreen, exit_on_quit: cli.exit_on_quit, model };
        let keymap = settings.to_keymap();
        let padmap = settings.to_padmap();
        let hotkeys = settings.to_hotkeys();
        let ff_limit = settings.ff_limit.factor();
        let folders = Self::library_folders(&settings, cli.rom.as_deref());
        let cache = if settings_path.is_some() { Self::cache_dir() } else { None };
        let library = Library::new(folders, cache, std::sync::Arc::new(crate::glue::GbPlatform { shades: settings.palette }));
        let mut app = App {
            screen: Screen::Library,
            session: None,
            keymap,
            padmap,
            hotkeys,
            opts,
            canvas: Canvas::new(ui::tokens::layout::DESIGN_W, ui::tokens::layout::DESIGN_H, Fonts::new()),
            quit: false,
            slot_cursor: 1,
            library,
            library_screen: LibraryScreen::new(),
            game_screen: GameScreen::new(),
            title_is_library: false,
            settings,
            settings_path,
            settings_screen: SettingsScreen::new(),
            audio_devices: AudioOut::list_devices(),
            rumble_supported: false,
            settings_dirty: false,
            ff_limit,
            states: None,
            states_rom: None,
            step: false,
            pad_pause: crate::input::PadPause::default(),
            fullscreen_request: false,
        };
        app.library_screen.set_tab(app.settings.library_tab);
        if let Some(rom) = &cli.rom {
            app.start_game(rom, cli.offers_resume())?;
            app.library_screen.select(rom);
            if let Some(n) = cli.slot {
                app.slot_cursor = n;
                if let Some(s) = app.session.as_mut() {
                    s.load_start_slot(n);
                }
            }
        }
        Ok(app)
    }

    /// `<cache dir>/olive`: the library index, title captures, covers and the window icon.
    pub fn cache_dir() -> Option<PathBuf> {
        dirs::cache_dir().map(|d| d.join(APP_DIR))
    }

    /// Settings folders, then the command-line ROM's folder, else `./Games` when it exists.
    fn library_folders(settings: &Settings, rom: Option<&Path>) -> Vec<PathBuf> {
        let mut folders: Vec<PathBuf> = settings.library_folders.clone();
        if let Some(parent) = rom.and_then(|r| r.parent()) {
            let p = if parent.as_os_str().is_empty() { PathBuf::from(".") } else { parent.to_path_buf() };
            if !folders.contains(&p) {
                folders.push(p);
            }
        }
        if folders.is_empty() {
            let games = PathBuf::from("Games");
            if games.is_dir() {
                folders.push(games);
            }
        }
        folders
    }

    fn update_library(&mut self, input: &UiInput) -> Result<()> {
        self.library.poll();
        match self.library_screen.update(input, &self.library) {
            LibraryOutcome::None => {}
            LibraryOutcome::Quit => self.quit = true,
            LibraryOutcome::Play(p) => {
                if let Err(e) = self.start_game(&p, true) {
                    eprintln!("cannot start {}: {e:#}", p.display());
                }
            }
            LibraryOutcome::ResumeLatest(p) => match self.start_game(&p, false) {
                Ok(()) => {
                    let latest = self.session.as_ref().and_then(|s| s.slots.latest().map(|m| m.slot));
                    if let (Some(n), Some(s)) = (latest, self.session.as_mut()) {
                        self.slot_cursor = n;
                        match s.load_slot(n) {
                            Ok(()) => println!("resumed slot {n}"),
                            Err(e) => eprintln!("state load failed: {e}"),
                        }
                    }
                }
                Err(e) => eprintln!("cannot start {}: {e:#}", p.display()),
            },
            LibraryOutcome::OpenStates(p) => self.open_states(Back::Library, Some(&p)),
            LibraryOutcome::TabChanged(t) => {
                self.settings.library_tab = t;
                self.save_settings();
            }
            LibraryOutcome::OpenFolder(p) => Self::open_folder(&p),
            LibraryOutcome::OpenSettings => {
                self.open_settings(Back::Library);
                // folders are added on the System spread
                self.settings_screen.show_spread(1);
            }
        }
        Ok(())
    }

    /// Show a folder in the desktop's file manager (explorer / open / xdg-open).
    fn open_folder(p: &Path) {
        if !p.is_dir() {
            eprintln!("open folder: {} does not exist", p.display());
            return;
        }
        let program = if cfg!(windows) {
            "explorer"
        } else if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        if let Err(e) = std::process::Command::new(program).arg(p).spawn() {
            eprintln!("open folder: {e}");
        }
    }

    /// Boot `rom` and switch to the game window. `offer_resume`: a plain start (not one that
    /// loads a slot straight away) picks up where the last session quit, per Settings › Resume.
    pub fn start_game(&mut self, rom: &Path, offer_resume: bool) -> Result<()> {
        let mut s = Session::new(rom, self.opts.model, self.settings.audio, self.settings.audio_device.as_deref(), self.settings.volume)?;
        s.autosave_frames = self.settings.autosave_frames;
        s.run_ahead = self.settings.run_ahead;
        s.shades = self.settings.palette_for(s.gb.rom_crc32());
        s.set_rewind_seconds(self.settings.rewind_seconds);
        self.game_screen = GameScreen::new();
        if offer_resume {
            s.offer_resume(self.settings.resume);
            if s.resume_prompt.is_some() {
                self.game_screen.mode = Mode::Resume;
            }
        }
        self.title_is_library = false;
        self.slot_cursor = s.slots.latest().map(|m| m.slot).unwrap_or(1);
        self.session = Some(s);
        self.screen = Screen::Game;
        Ok(())
    }

    /// Flush saves and drop the session (Quit to library); back to the library.
    pub fn end_game(&mut self) {
        if let Some(mut s) = self.session.take() {
            self.finish_session(&mut s);
            self.library_screen.select(&s.rom);
            self.library_screen.refresh_slots();
        }
        self.title_is_library = false;
        self.screen = Screen::Library;
    }

    /// A session ends (Quit, or the window closing): keep the place for Resume, write the
    /// battery save, count the play time.
    fn finish_session(&mut self, s: &mut Session) {
        // a session still at the question has not played: keep the place it would resume
        if self.settings.resume != ResumeMode::Off && s.frames > 0 && s.resume_prompt.is_none()
            && let Err(e) = s.save_resume()
        {
            eprintln!("resume state: {e:#}");
        }
        s.flush_save();
        self.library.record_played(&s.rom, frames_to_secs(s.frames, config::fps()));
    }

    /// Initial window size: `--scale N` means the picture at N plus the head and the foot, else
    /// the remembered size, else the 1280x800 design size.
    pub fn initial_window_size(&self) -> (usize, usize) {
        use crate::screens::game::{FOOT_H, HEAD_H};
        match (self.opts.exact_window, self.opts.scale, self.settings.window) {
            (true, Some(s), _) => {
                let (w, h) = (config::SCREEN_W as u32 * s, config::SCREEN_H as u32 * s);
                (w.max(640) as usize, (h + (HEAD_H + FOOT_H) as u32) as usize)
            }
            (_, _, Some((w, h))) if w >= 480 && h >= 400 => (w as usize, h as usize),
            _ => (ui::tokens::layout::DESIGN_W as usize, ui::tokens::layout::DESIGN_H as usize),
        }
    }

    /// Push the current settings into the audio and the session; persist them.
    pub fn apply_settings(&mut self) {
        self.settings_dirty = false;
        self.opts.scale = match self.settings.picture {
            PictureSize::Fixed(n) => Some(n),
            PictureSize::Largest => None,
        };
        self.ff_limit = self.settings.ff_limit.factor();
        if let Some(s) = self.session.as_mut() {
            s.autosave_frames = self.settings.autosave_frames;
            s.run_ahead = self.settings.run_ahead;
            s.set_rewind_seconds(self.settings.rewind_seconds);
            s.shades = self.settings.palette_for(s.gb.rom_crc32());
            let gain = crate::audio::volume_gain(self.settings.volume);
            match self.settings.audio {
                AudioMode::Off => {
                    s.audio = None;
                }
                mode => {
                    let want_device = self.settings.audio_device.clone();
                    let reopen = s.audio.is_none() || s.audio.as_ref().map(|a| a.device_name() != want_device.as_deref().unwrap_or("")).unwrap_or(false) && want_device.is_some();
                    if reopen {
                        match AudioOut::open_on(olive_core::apu::SAMPLE_RATE as f64, mode == AudioMode::Muted, want_device.as_deref(), config::AUDIO_BUFFERING) {
                            Ok(a) => s.audio = Some(a),
                            Err(e) => eprintln!("warning: audio unavailable ({e:#})"),
                        }
                        s.resync();
                    }
                    if let Some(a) = s.audio.as_mut() {
                        a.set_muted(mode == AudioMode::Muted);
                        a.set_gain(gain);
                    }
                }
            }
        }
        self.keymap = self.settings.to_keymap();
        self.padmap = self.settings.to_padmap();
        self.hotkeys = self.settings.to_hotkeys();
        let rom = self.session.as_ref().map(|s| s.rom.clone());
        let folders = Self::library_folders(&self.settings, rom.as_deref());
        if folders != self.library.folders() {
            self.library = Library::new(folders, Self::cache_dir(), std::sync::Arc::new(crate::glue::GbPlatform { shades: self.settings.palette }));
            self.library_screen = LibraryScreen::new();
        }
        self.save_settings();
    }

    fn save_settings(&self) {
        if let Some(p) = &self.settings_path
            && let Err(e) = self.settings.save(p)
        {
            eprintln!("warning: settings not saved: {e:#}");
        }
    }

    /// Open the settings manual from the game or the library.
    pub fn open_settings(&mut self, back: Back) {
        if let Some(s) = self.session.as_mut() {
            s.set_paused(true);
        }
        self.settings_screen.reset();
        let dir = self.session.as_ref().and_then(|s| s.rom.parent().map(|p| p.to_path_buf()));
        self.settings_screen.set_game_dir(dir);
        self.screen = Screen::Settings { back };
    }

    fn update_settings(&mut self, input: &UiInput, back: Back) {
        let outcome = {
            let mut ctx = SettingsCtx {
                settings: &mut self.settings,
                keymap: &mut self.keymap,
                padmap: &mut self.padmap,
                hotkeys: &mut self.hotkeys,
                audio_devices: &self.audio_devices,
                rumble_supported: self.rumble_supported,
                rebinding: false,
            };
            self.settings_screen.update(input, &mut ctx)
        };
        match outcome {
            SettingsOutcome::None => {}
            SettingsOutcome::Changed => {
                self.settings.from_keymap(&self.keymap);
                self.settings.from_padmap(&self.padmap);
                self.settings.from_hotkeys(&self.hotkeys);
                self.settings_dirty = true;
            }
            SettingsOutcome::Back => {
                self.settings_screen.reset();
                self.go_back(back);
            }
            SettingsOutcome::OpenFolder(p) => Self::open_folder(&p),
        }
    }

    /// One iteration: react to input, advance the emulator if it is running.
    /// The rumble strength for the pads after the frames just played (`Gamepads::set_rumble`):
    /// full while the cart's motor ran, 0 when it did not or Rumble is off in the settings.
    /// `None` when no frame was played, so a paused game's pads stop by themselves.
    pub fn take_rumble(&mut self) -> Option<f32> {
        let on = self.session.as_mut()?.take_rumble()?;
        Some(rumble_strength(on, self.settings.rumble))
    }

    pub fn update(&mut self, input: &UiInput, video: &Video) -> Result<()> {
        self.step = false;
        // full screen works on every screen but Settings (where keys may be being rebound);
        // the game window handles its own
        if matches!(self.screen, Screen::Library | Screen::SaveStates { .. }) && self.hotkeys.pressed(input).contains(&Hotkey::FullScreen) {
            self.fullscreen_request = true;
        }
        match self.screen {
            Screen::Game => self.update_game(input, video)?,
            Screen::Library => self.update_library(input)?,
            Screen::SaveStates { back } => self.update_states(input, back)?,
            Screen::Settings { back } => self.update_settings(input, back),
        }
        Ok(())
    }

    /// Open the save-states screen for the running game (or for `rom` from the library).
    pub fn open_states(&mut self, back: Back, rom: Option<&Path>) {
        if let Some(s) = self.session.as_mut() {
            s.set_paused(true);
            self.states_rom = None;
        } else if let Some(rom) = rom {
            self.states_rom = Some((rom.to_path_buf(), game_title(rom), GB_SLOTS.scan(rom)));
        } else {
            return;
        }
        self.states = Some(StatesScreen::new(self.slot_cursor));
        self.screen = Screen::SaveStates { back };
    }

    fn update_states(&mut self, input: &UiInput, back: Back) -> Result<()> {
        let Some(mut screen) = self.states.take() else {
            self.go_back(back);
            return Ok(());
        };
        let outcome = {
            let (slots, game, running) = match (&self.session, &self.states_rom) {
                (Some(s), _) => (&s.slots, s.game.as_str(), true),
                (None, Some((_, name, slots))) => (slots, name.as_str(), false),
                (None, None) => {
                    self.go_back(back);
                    return Ok(());
                }
            };
            let ctx = StatesCtx { slots, game, running };
            let mut o = screen.update(input, &ctx);
            if o == StatesOutcome::None && !screen.dialog_open() && input.pressed(minifb::Key::Escape) {
                o = StatesOutcome::Back;
            }
            o
        };
        self.slot_cursor = screen.selected().clamp(1, 8);
        let mut keep = true;
        match outcome {
            StatesOutcome::None => {}
            StatesOutcome::Back => {
                keep = false;
                self.go_back(back);
            }
            StatesOutcome::Load(n) => {
                self.slot_cursor = n;
                if self.session.is_none()
                    && let Some((rom, _, _)) = self.states_rom.take()
                {
                    self.start_game(&rom, false)?;
                }
                if let Some(s) = self.session.as_mut() {
                    match s.load_slot(n) {
                        Ok(()) => {
                            println!("state loaded from slot {n}");
                            s.set_paused(false);
                            self.game_screen.play();
                            keep = false;
                            self.screen = Screen::Game;
                        }
                        Err(e) => eprintln!("state load failed: {e}"),
                    }
                }
            }
            StatesOutcome::SaveOver(n) => {
                self.slot_cursor = n;
                if let Some(s) = self.session.as_mut() {
                    match s.save_slot(n) {
                        Ok(()) => println!("state saved to slot {n}"),
                        Err(e) => eprintln!("state save failed: {e:#}"),
                    }
                }
            }
            StatesOutcome::Delete(n) => {
                let rom = self.session.as_ref().map(|s| s.rom.clone()).or_else(|| self.states_rom.as_ref().map(|(r, _, _)| r.clone()));
                if let Some(rom) = rom {
                    match slots::delete(&rom, n) {
                        Ok(()) => {
                            println!("deleted slot {n}");
                            if let Some(s) = self.session.as_mut() {
                                s.slots.clear(n);
                            }
                            if let Some((_, _, set)) = self.states_rom.as_mut() {
                                set.clear(n);
                            }
                        }
                        Err(e) => eprintln!("{e:#}"),
                    }
                }
            }
        }
        self.states = if keep { Some(screen) } else { None };
        Ok(())
    }

    /// Back to where a screen was opened from: the game (paused if its pause panel is up) or
    /// the library.
    fn go_back(&mut self, back: Back) {
        self.screen = match back {
            Back::Game if self.session.is_some() => {
                let playing = self.game_screen.mode == Mode::Playing;
                if let Some(s) = self.session.as_mut() {
                    s.set_paused(!playing);
                }
                Screen::Game
            }
            _ => Screen::Library,
        };
    }

    /// Quit to library (or out of the program with `--exit-on-quit`).
    fn quit_to_library(&mut self) {
        self.end_game();
        if self.opts.exit_on_quit {
            self.quit = true;
        }
    }

    fn update_game(&mut self, input: &UiInput, video: &Video) -> Result<()> {
        let mut hotkeys: Vec<Hotkey> = self.hotkeys.pressed(input);
        let now = Instant::now();
        // the controller route to the pause panel: Guide, or SELECT+START held 1 s
        if self.pad_pause.update(&input.pad_buttons, input.game_mask as u8, now) && !hotkeys.contains(&Hotkey::Pause) {
            hotkeys.push(Hotkey::Pause);
        }
        let ff_pressed = input.pressed(self.hotkeys.fast_forward);
        let slot = self.slot_cursor;
        if self.session.is_none() {
            return Ok(());
        }
        let mode = self.game_screen.mode.clone();

        // --- what the panels and the head's buttons ask for ----------------------------------
        let outcome = {
            let s = self.session.as_mut().expect("session");
            let toast = s.toast_at(now).map(str::to_string);
            let view = View {
                fb: s.gb.framebuffer(),
                lut: &[],
                game: &s.game,
                fps: s.fps.fps,
                color_output: s.gb.color_output(),
                color_mode: s.gb.is_color(),
                shades: s.shades,
                slots: &s.slots,
                slot,
                fast: s.fast,
                ff_label: self.settings.ff_limit.label(),
                fit: self.settings.screen,
                fixed_scale: self.opts.scale,
                sav_written: s.sav_written,
                rtc: s.gb.header.rtc,
                toast: toast.as_deref(),
                fullscreen: video.is_fullscreen(),
            };
            self.game_screen.update(input, &view)
        };
        let mut outcomes = vec![outcome];

        // --- hotkeys --------------------------------------------------------------------------
        match mode {
            Mode::Playing => {
                for hk in &hotkeys {
                    outcomes.push(match hk {
                        Hotkey::Pause => Outcome::Pause,
                        Hotkey::SaveState => Outcome::SaveState,
                        Hotkey::FullScreen => Outcome::FullScreen,
                        _ => Outcome::None,
                    });
                }
                if ff_pressed {
                    outcomes.push(Outcome::ToggleFast);
                }
            }
            Mode::Paused => {
                for hk in &hotkeys {
                    outcomes.push(match hk {
                        Hotkey::Pause => Outcome::Resume,
                        Hotkey::SaveState => Outcome::SaveState,
                        Hotkey::LoadState => Outcome::LoadStates,
                        Hotkey::SaveStates => Outcome::LoadStates,
                        Hotkey::FullScreen => Outcome::FullScreen,
                        Hotkey::FrameStep => {
                            self.step = true;
                            Outcome::None
                        }
                        _ => Outcome::None,
                    });
                }
                if ff_pressed {
                    outcomes.push(Outcome::ToggleFast);
                }
            }
            Mode::Palette { .. } | Mode::Resume => {}
        }
        for o in outcomes {
            if self.handle_outcome(o, now) {
                return Ok(());
            }
        }

        // --- the hotkeys that act on the running game -------------------------------------------
        let crc = self.session.as_ref().map(|s| s.gb.rom_crc32()).unwrap_or(0);
        let (mut settings_changed, mut states) = (false, false);
        let Some(s) = self.session.as_mut() else { return Ok(()) };
        if self.game_screen.mode == Mode::Playing {
            for hk in &hotkeys {
                match hk {
                    Hotkey::DumpIo => debug_ui::dump_io(&s.gb),
                    Hotkey::Screenshot => match debug_ui::screenshot(&s.gb, &s.rom, s.shades) {
                        Ok(p) => {
                            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                            s.show_toast(format!("Screenshot {name}"));
                        }
                        Err(e) => eprintln!("screenshot failed: {e:#}"),
                    },
                    Hotkey::SaveNow => match s.write_save_now() {
                        Ok(true) => s.show_toast(".sav written"),
                        Ok(false) => s.show_toast("No battery save in this cartridge"),
                        Err(e) => eprintln!("save failed: {e:#}"),
                    },
                    Hotkey::LoadState => match s.load_slot(slot) {
                        Ok(()) => s.show_toast(format!("Loaded slot {slot}")),
                        Err(e) => {
                            eprintln!("state load failed: {e}");
                            s.show_toast(format!("Slot {slot}: {e}"));
                        }
                    },
                    Hotkey::Reset => {
                        s.reset();
                        s.show_toast("Reset");
                    }
                    Hotkey::NextPalette => {
                        if s.gb.color_output() {
                            s.show_toast("Color games keep their own colours");
                        } else {
                            s.shades = self.settings.next_palette(crc);
                            let name = s.shades.name();
                            s.show_toast(format!("Palette · {name}"));
                            settings_changed = true;
                        }
                    }
                    Hotkey::SaveStates => states = true,
                    _ => {}
                }
            }
        }
        if settings_changed {
            self.save_settings();
        }
        if states {
            self.open_states(Back::Game, None);
            return Ok(());
        }
        let Some(s) = self.session.as_mut() else { return Ok(()) };
        let playing = self.game_screen.mode == Mode::Playing;
        let rewinding = playing && !s.paused && self.hotkeys.key_for(Hotkey::Rewind).is_some_and(|k| video.is_key_down(k));
        s.set_paused(!playing);
        s.set_buttons(if playing { input.game_mask } else { 0 });
        if rewinding {
            s.rewind_step();
        } else if !s.paused || self.step {
            s.step();
            if self.opts.exit_after.is_some_and(|n| s.frames >= n) {
                self.quit = true;
            }
        }
        Ok(())
    }

    /// Act on what the game window asked for. True when the screen changed (stop this frame).
    fn handle_outcome(&mut self, o: Outcome, now: Instant) -> bool {
        let crc = self.session.as_ref().map(|s| s.gb.rom_crc32()).unwrap_or(0);
        let slot = self.slot_cursor;
        let Some(s) = self.session.as_mut() else { return true };
        match o {
            Outcome::None | Outcome::Preview(_) | Outcome::CancelPalette => {}
            Outcome::Pause => {
                s.set_paused(true);
                self.game_screen.pause();
            }
            Outcome::Resume => {
                s.set_paused(false);
                self.game_screen.play();
            }
            Outcome::SaveState => match s.save_slot(slot) {
                Ok(()) => s.show_toast(format!("Saved to slot {slot}")),
                Err(e) => {
                    eprintln!("state save failed: {e:#}");
                    s.show_toast(format!("Save failed: {e}"));
                }
            },
            Outcome::LoadStates => {
                self.open_states(Back::Game, None);
                return true;
            }
            Outcome::LoadSlot(n) => {
                self.slot_cursor = n;
                match s.load_slot(n) {
                    Ok(()) => {
                        s.show_toast(format!("Loaded slot {n}"));
                        s.set_paused(false);
                        self.game_screen.play();
                    }
                    Err(e) => s.show_toast(format!("Slot {n}: {e}")),
                }
            }
            Outcome::SelectSlot(n) => self.slot_cursor = n.clamp(1, 8),
            Outcome::ToggleFast => {
                s.ff_on = !s.ff_on;
                s.update_fast();
                let label = self.settings.ff_limit.label();
                s.show_toast(if s.ff_on { format!("Fast forward {label} on") } else { "Fast forward off".to_string() });
            }
            Outcome::Controls => {
                self.open_settings(Back::Game);
                self.settings_screen.show_spread(0);
                return true;
            }
            Outcome::SetFit(f) => {
                if self.settings.screen != f {
                    self.settings.screen = f;
                    self.save_settings();
                }
            }
            Outcome::KeepPalette { shades, every } => {
                self.settings.set_palette(crc, shades, every);
                s.shades = self.settings.palette_for(crc);
                self.save_settings();
            }
            Outcome::QuitToLibrary => {
                self.quit_to_library();
                return true;
            }
            Outcome::FullScreen => self.fullscreen_request = true,
            Outcome::AnswerResume(yes) => {
                s.answer_resume(yes);
                self.game_screen.play();
            }
        }
        let _ = now;
        false
    }

    /// The picture's table: the palette being previewed, the game's, or every BGR555 colour.
    fn game_lut(&self, s: &Session) -> crate::pixels::FrameLut {
        if s.resume_prompt.is_some() || s.gb.color_output() {
            return crate::pixels::FrameLut::Color;
        }
        match self.game_screen.mode {
            Mode::Palette { preview, .. } => crate::pixels::FrameLut::Dmg(crate::pixels::dmg_lut(preview)),
            _ => crate::pixels::frame_lut(false, s.shades),
        }
    }

    /// Draw the game window into the canvas (also used by the render tests).
    pub fn render_game(&mut self, w: u32, h: u32, fullscreen: bool) {
        self.canvas.resize(w, h);
        let Some(s) = self.session.as_mut() else { return };
        let now = Instant::now();
        let toast = s.toast_at(now).map(str::to_string);
        let s = self.session.as_ref().expect("session");
        let lut = self.game_lut(s);
        let view = View {
            fb: s.resume_prompt.as_deref().unwrap_or(s.gb.framebuffer()),
            lut: lut.table(),
            game: &s.game,
            fps: s.fps.fps,
            color_output: s.gb.color_output(),
            color_mode: s.gb.is_color(),
            shades: s.shades,
            slots: &s.slots,
            slot: self.slot_cursor,
            fast: s.fast,
            ff_label: self.settings.ff_limit.label(),
            fit: self.settings.screen,
            fixed_scale: self.opts.scale,
            sav_written: s.sav_written,
            rtc: s.gb.header.rtc,
            toast: toast.as_deref(),
            fullscreen,
        };
        self.game_screen.render(&mut self.canvas, &view);
    }

    /// Draw the current screen and present it.
    pub fn render(&mut self, video: &mut Video) -> Result<()> {
        let (w, h) = video.size();
        match self.screen {
            Screen::Game => {
                let Some(s) = self.session.as_mut() else { return Ok(()) };
                if !s.fast || s.last_present.elapsed() >= FAST_FORWARD_PRESENT {
                    self.render_game(w as u32, h as u32, video.is_fullscreen());
                    video.present_canvas(&self.canvas)?;
                    if let Some(s) = self.session.as_mut() {
                        s.last_present = Instant::now();
                    }
                } else {
                    video.poll();
                }
                if let Some(s) = self.session.as_mut()
                    && s.last_title.elapsed() >= TITLE_REFRESH
                {
                    video.set_title(&s.title());
                    s.last_title = Instant::now();
                }
            }
            Screen::SaveStates { .. } => {
                self.canvas.resize(w as u32, h as u32);
                let (slots, game, running) = match (&self.session, &self.states_rom) {
                    (Some(s), _) => (&s.slots, s.game.as_str(), true),
                    (None, Some((_, name, slots))) => (slots, name.as_str(), false),
                    (None, None) => return Ok(()),
                };
                let ctx = StatesCtx { slots, game, running };
                if let Some(screen) = self.states.as_mut() {
                    screen.render(&mut self.canvas, &ctx);
                }
                video.present_canvas(&self.canvas)?;
            }
            Screen::Settings { .. } => {
                self.canvas.resize(w as u32, h as u32);
                let ctx = SettingsCtx {
                    settings: &mut self.settings,
                    keymap: &mut self.keymap,
                    padmap: &mut self.padmap,
                    hotkeys: &mut self.hotkeys,
                    audio_devices: &self.audio_devices,
                    rumble_supported: self.rumble_supported,
                    rebinding: false,
                };
                self.settings_screen.render(&mut self.canvas, &ctx);
                video.present_canvas(&self.canvas)?;
            }
            Screen::Library => {
                self.canvas.resize(w as u32, h as u32);
                self.library.poll();
                self.library_screen.render(&mut self.canvas, &self.library);
                video.present_canvas(&self.canvas)?;
                if !self.title_is_library {
                    video.set_title(config::APP_NAME);
                    self.title_is_library = true;
                }
            }
        }
        Ok(())
    }

    /// Sleep until the next frame is due.
    pub fn pace(&mut self) {
        match (self.screen, self.session.as_mut()) {
            (Screen::Game, Some(s)) if !s.paused => {
                if self.opts.fullspeed {
                    return;
                }
                let base_period = config::frame_period();
                if s.fast {
                    if let Some(n) = self.ff_limit.filter(|n| *n > 1) {
                        s.pacer.wait(base_period / n);
                    }
                    return;
                }
                let period = match (&s.audio, self.settings.pacing) {
                    (Some(a), crate::settings::Pacing::AudioClocked) => paced_period(base_period, a.fill(), a.target_fill(), AUDIO_PACE_MAX_ADJUST),
                    _ => base_period,
                };
                s.pacer.wait(period);
            }
            (_, s) => {
                if let Some(s) = s {
                    s.pacer.reset();
                }
                std::thread::sleep(Duration::from_millis(8));
            }
        }
    }

    /// Final save flush, remembered window size and the exit statistics line.
    pub fn shutdown(&mut self, window: (usize, usize)) {
        if !self.opts.exact_window && !self.opts.fullscreen {
            self.settings.window = Some((window.0 as u32, window.1 as u32));
            self.save_settings();
        }
        if let Some(mut s) = self.session.take() {
            self.finish_session(&mut s);
            let audio_stats = match &s.audio {
                Some(a) => format!("audio underruns {}, dropped frames {}", a.underruns(), a.dropped()),
                None => "no audio".to_string(),
            };
            let wall = s.started.elapsed().as_secs_f64();
            println!(
                "exit after {} frames in {wall:.2}s (avg {:.2} fps); late frames {}; sleep margin {:?}; {audio_stats}",
                s.frames,
                s.frames as f64 / wall.max(1e-9),
                s.pacer.late_frames,
                s.pacer.margin()
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glue::tests::test_rom;

    fn temp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("olive-app-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn session(rom: &Path) -> Session {
        Session::new(rom, None, AudioMode::Off, None, 10).unwrap()
    }

    #[test]
    fn titles_come_from_the_file_name() {
        assert_eq!(game_title(Path::new("C:/Games/Tetris (World) (Rev 1).gb")), "Tetris");
        assert_eq!(game_title(Path::new("cpu_instrs.gb")), "cpu_instrs");
    }

    #[test]
    fn start_slot_loads_a_saved_state_and_an_empty_one_keeps_the_boot() {
        let dir = temp("slot");
        let rom = dir.join("Loop (World).gb");
        std::fs::write(&rom, test_rom(0x00, 0)).unwrap();
        let mut s = session(&rom);
        assert!(!s.load_start_slot(4), "empty slot");
        assert_eq!(s.gb.frame_count(), 0, "the boot is untouched");
        for _ in 0..30 {
            s.step();
        }
        s.save_slot(4).unwrap();
        let frame = s.gb.frame_count();
        let mut fresh = session(&rom);
        assert!(fresh.load_start_slot(4));
        assert_eq!(fresh.gb.frame_count(), frame, "booted from slot 4");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_d_pad_tilts_an_mbc7_cart_gradually() {
        let dir = temp("tilt");
        let rom = dir.join("Tilt (World).gb");
        std::fs::write(&rom, test_rom(0x22, 0)).unwrap();
        let mut s = session(&rom);
        s.set_buttons(olive_core::button::RIGHT as u16);
        assert!((s.gb.bus.cart.tilt.0 - TILT_STEP).abs() < 1e-6, "one step");
        for _ in 0..20 {
            s.set_buttons((olive_core::button::RIGHT | olive_core::button::UP) as u16);
        }
        assert_eq!(s.gb.bus.cart.tilt, (1.0, -1.0), "full tilt right and up");
        for _ in 0..20 {
            s.set_buttons(0);
        }
        assert_eq!(s.gb.bus.cart.tilt, (0.0, 0.0), "back to level");
        // Other carts never tilt.
        let other = dir.join("Flat (World).gb");
        std::fs::write(&other, test_rom(0x00, 0)).unwrap();
        let mut f = session(&other);
        f.set_buttons(olive_core::button::RIGHT as u16);
        assert_eq!(f.gb.bus.cart.tilt, (0.0, 0.0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_rumble_cart_drives_the_pads_once_per_frame() {
        let dir = temp("rumble");
        // MBC5 + rumble whose loop writes $4A to $4000 (instead of $42 to $A000): bit 3, the motor
        let mut code = test_rom(0x1E, 0);
        code[0x156] = 0x4A;
        code[0x158..0x15A].copy_from_slice(&[0x00, 0x40]);
        let rom = dir.join("Shake (World).gb");
        std::fs::write(&rom, &code).unwrap();
        let mut s = session(&rom);
        s.take_rumble();
        s.step();
        assert_eq!(s.take_rumble(), Some(true), "the motor ran this frame");
        assert_eq!(s.take_rumble(), None, "no frame since: the pads time out by themselves");
        // the same cart with the motor never switched on
        let quiet = dir.join("Quiet (World).gb");
        std::fs::write(&quiet, test_rom(0x1E, 0)).unwrap();
        let mut q = session(&quiet);
        q.take_rumble();
        q.step();
        assert_eq!(q.take_rumble(), Some(false));
        // the Rumble setting
        assert_eq!((rumble_strength(true, true), rumble_strength(true, false), rumble_strength(false, true)), (1.0, 0.0, 0.0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// What a launcher user updating from v0.1.0 has: slots written with the previous state
    /// version. The resume point and `--slot N` must start fresh with a notice: no error, no
    /// question, no exit.
    #[test]
    fn states_from_an_older_version_start_fresh_with_a_notice() {
        let dir = temp("oldstates");
        let rom = dir.join("Old (World).gb");
        std::fs::write(&rom, test_rom(0x00, 0)).unwrap();
        let old = crate::slots::SlotFormat { core_version: olive_core::STATE_VERSION - 1, ..crate::glue::GB_SLOTS };
        let mut s = session(&rom);
        for _ in 0..20 {
            s.step();
        }
        let shades = s.shades;
        old.save(&Machine::new(&mut s.gb, shades), &rom, crate::glue::RESUME_SLOT, 1).unwrap();
        old.save(&Machine::new(&mut s.gb, shades), &rom, 3, 1).unwrap();
        // The core state inside carries its own version too (GBCS + u32): make it the old one,
        // as v0.1.0 wrote it.
        for slot in [crate::glue::RESUME_SLOT, 3] {
            let path = crate::slots::slot_path(&rom, slot);
            let mut bytes = std::fs::read(&path).unwrap();
            let at = bytes.windows(4).position(|w| w == b"GBCS").expect("core state in the slot");
            bytes[at + 4..at + 8].copy_from_slice(&(olive_core::STATE_VERSION - 1).to_le_bytes());
            std::fs::write(&path, bytes).unwrap();
        }

        for mode in [ResumeMode::Ask, ResumeMode::Always] {
            let mut r = session(&rom);
            r.offer_resume(mode);
            assert!(r.resume_prompt.is_none() && !r.paused, "{mode:?}: no question, play starts");
            assert_eq!(r.gb.frame_count(), 0, "{mode:?}: a fresh boot");
            let toast = r.toast.as_ref().map(|t| t.0.clone()).unwrap_or_default();
            assert!(toast.contains("older version"), "{mode:?}: {toast:?}");
        }

        let mut l = session(&rom);
        assert!(!l.load_start_slot(3));
        assert_eq!(l.gb.frame_count(), 0, "--slot 3 boots fresh");
        let toast = l.toast.as_ref().map(|t| t.0.clone()).unwrap_or_default();
        assert!(toast.contains("older version"), "{toast:?}");

        let mut e = session(&rom);
        assert!(!e.load_start_slot(5));
        assert_eq!(e.toast.as_ref().map(|t| t.0.as_str()), Some("Slot 5 is empty"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn quitting_keeps_the_place_and_the_next_start_offers_it() {
        let dir = temp("resume");
        let rom = dir.join("Count (World).gb");
        std::fs::write(&rom, test_rom(0x00, 0)).unwrap();
        let mut s = session(&rom);
        s.offer_resume(ResumeMode::Ask);
        assert!(s.resume_prompt.is_none() && !s.paused, "nothing to resume yet");
        for _ in 0..40 {
            s.step();
        }
        s.save_resume().unwrap();
        let place = s.gb.save_state();
        let picture = crate::pixels::frame_bgr555(s.gb.framebuffer(), false, s.shades);
        assert!(s.slots.slots.iter().all(|m| m.is_none()), "not one of the eight slots");
        assert_eq!(crate::glue::scan_slots(&rom).slots.iter().flatten().count(), 0);
        assert!(crate::slots::slot_path(&rom, 9).is_file(), "<rom>.s9.state");

        let mut ask = session(&rom);
        ask.offer_resume(ResumeMode::Ask);
        assert!(ask.paused, "the game waits for the answer");
        assert_eq!(ask.resume_prompt.as_deref(), Some(&picture[..]), "over the picture at quitting");
        ask.answer_resume(true);
        assert!(!ask.paused && ask.resume_prompt.is_none());
        assert_eq!(ask.gb.save_state(), place, "resumed");

        let mut fresh = session(&rom);
        fresh.offer_resume(ResumeMode::Ask);
        fresh.answer_resume(false);
        assert_eq!(fresh.gb.frame_count(), 0, "Start over boots fresh");

        let mut always = session(&rom);
        always.offer_resume(ResumeMode::Always);
        assert!(always.resume_prompt.is_none() && !always.paused);
        assert_eq!(always.gb.save_state(), place);

        let mut off = session(&rom);
        off.offer_resume(ResumeMode::Off);
        assert!(off.resume_prompt.is_none());
        assert_eq!(off.gb.frame_count(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn run_ahead_shows_a_later_frame_and_keeps_the_real_one() {
        let dir = temp("runahead");
        let rom = dir.join("Count (World).gb");
        std::fs::write(&rom, test_rom(0x00, 0)).unwrap();
        for n in 1..=2u8 {
            let mut ahead = session(&rom);
            ahead.run_ahead = n;
            let mut replay = session(&rom);
            for _ in 0..8 {
                ahead.set_buttons(0x81);
                ahead.step();
                replay.set_buttons(0x81);
                replay.step();
            }
            assert_eq!(ahead.gb.save_state(), replay.gb.save_state(), "run-ahead {n}: the real machine is untouched");
            assert_eq!(ahead.frames, 8);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rewind_steps_back_through_recent_frames() {
        let dir = temp("rewind");
        let rom = dir.join("Loop (World).gb");
        std::fs::write(&rom, test_rom(0x00, 0)).unwrap();
        let mut s = session(&rom);
        s.set_rewind_seconds(1);
        assert_eq!(s.rewind.len(), 0);
        for _ in 0..200 {
            s.step();
        }
        let cap = (config::fps() / REWIND_EVERY as f64).round() as usize;
        assert_eq!(s.rewind.len(), cap, "one second of states");
        let now = s.gb.frame_count();
        assert!(s.rewind_step());
        let back = s.gb.frame_count();
        assert!(back < now && back + 2 * REWIND_EVERY >= now, "{back} vs {now}");
        while s.rewind_step() {}
        assert!(s.gb.frame_count() + 55 < now, "about a second back");
        s.step();
        assert!(s.rewind.len() <= 1, "play resumes and records again");
        s.set_rewind_seconds(0);
        assert!(!s.rewind_step(), "off");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_session_runs_resets_and_saves_slots() {
        let dir = temp("session");
        let rom = dir.join("Loop (World).gb");
        std::fs::write(&rom, test_rom(0x03, 0)).unwrap();
        let mut s = session(&rom);
        assert_eq!(s.game, "Loop");
        assert!(s.sav_written.is_none(), "no .sav yet");
        s.set_buttons(0x01);
        for _ in 0..3 {
            s.step();
        }
        assert_eq!(s.frames, 3);
        s.save_slot(1).unwrap();
        assert!(s.slots.get(1).is_some());
        s.reset();
        assert!(s.load_slot(1).is_ok());
        s.flush_save();
        assert!(olive_test::save_path_for(&rom).is_file(), "battery RAM written beside the ROM");
        assert!(s.sav_written.is_some(), "the foot says when");
        let again = session(&rom);
        assert!(again.sav_written.is_some(), "the file's time at start");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn fast_forward_is_a_toggle_that_rests_while_paused() {
        let dir = temp("ff");
        let rom = dir.join("Loop (World).gb");
        std::fs::write(&rom, test_rom(0x00, 0)).unwrap();
        let mut s = session(&rom);
        s.ff_on = true;
        s.update_fast();
        assert!(s.fast);
        s.set_paused(true);
        assert!(!s.fast && s.ff_on, "paused: not running fast, still switched on");
        s.set_paused(false);
        assert!(s.fast);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn cli(args: &[&str]) -> Cli {
        use clap::Parser;
        Cli::parse_from(std::iter::once("olive").chain(args.iter().copied()))
    }

    #[test]
    fn the_app_routes_the_pause_panel_and_keeps_palettes() {
        let dir = temp("route");
        let rom = dir.join("Loop (World).gb");
        std::fs::write(&rom, test_rom(0x00, 0)).unwrap();
        let rom_s = rom.to_string_lossy().into_owned();
        let mut app = App::with_settings(&cli(&[&rom_s, "--no-audio"]), Settings::default(), None).unwrap();
        assert_eq!(app.screen, Screen::Game);
        let crc = app.session.as_ref().unwrap().gb.rom_crc32();
        assert!(!app.handle_outcome(Outcome::Pause, Instant::now()));
        assert!(app.session.as_ref().unwrap().paused);
        assert_eq!(app.game_screen.mode, Mode::Paused);
        app.handle_outcome(Outcome::KeepPalette { shades: Shades::Pocket, every: false }, Instant::now());
        assert_eq!(app.session.as_ref().unwrap().shades, Shades::Pocket);
        assert_eq!(app.settings.palette_for(crc), Shades::Pocket);
        assert_eq!(app.settings.palette, Shades::PeaSoup, "this game only");
        app.handle_outcome(Outcome::SaveState, Instant::now());
        assert!(app.session.as_ref().unwrap().slots.get(1).is_some());
        app.handle_outcome(Outcome::Resume, Instant::now());
        assert!(!app.session.as_ref().unwrap().paused);
        assert!(app.handle_outcome(Outcome::QuitToLibrary, Instant::now()));
        assert_eq!(app.screen, Screen::Library);
        assert!(!app.quit, "back to the library");
        // --exit-on-quit: Quit ends the program
        let mut app = App::with_settings(&cli(&[&rom_s, "--no-audio", "--exit-on-quit", "--no-resume"]), Settings::default(), None).unwrap();
        app.handle_outcome(Outcome::QuitToLibrary, Instant::now());
        assert!(app.quit);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
