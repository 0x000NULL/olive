//! Olive's C ABI for the Fruit Basket iOS app: `fb_gb_*`, as specified by fruit-basket-ios
//! `docs/CORE-ABI.md` (v1.1: all of v1.0 plus the Game Boy extras). This crate is an rlib; the
//! app's one staticlib (`fbcore`) links it next to the other cores and re-exports the symbols.
//!
//! Every function accepts a NULL core and returns an error or zero. No panic crosses the
//! boundary: each body runs under `catch_unwind`, and a panic poisons the core, so every later
//! call returns `FB_ERR_PANIC` or zero until `fb_gb_destroy`.
//!
//! The picture is converted to RGBA8888 here, once per frame: Game Boy (DMG) games through the
//! four shades `fb_gb_set_dmg_palette` sets (Pea soup by default), Game Boy Color games from
//! their own BGR555 colours.
//!
//! # Safety
//!
//! The functions are `unsafe` because they take raw pointers. Every pointer must be NULL or valid
//! for the documented length for the duration of the call; a core must come from
//! `fb_gb_create`, not yet destroyed, and be used from one thread at a time. A state buffer
//! goes back through `fb_gb_buffer_free` with the length it was returned with.

#![allow(clippy::missing_safety_doc)] // the shared contract above covers every function

use std::cell::Cell;
use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};

use olive_core::{Gb, Options, SCREEN_H, SCREEN_W};

pub const ABI_VERSION: u32 = 1;
pub const ABI_MINOR: u32 = 1;
pub const SAMPLE_RATE: u32 = olive_core::apu::SAMPLE_RATE;
/// The audio ring keeps at most this many stereo frames (200 ms); older ones are dropped.
pub const AUDIO_CAP: usize = SAMPLE_RATE as usize / 5;

/// "Pea soup", the default four shades, lightest first (docs/mocks: Olive-Desk-Palette).
pub const PEA_SOUP: [u8; 12] = [0x9B, 0xBC, 0x0F, 0x8B, 0xAC, 0x0F, 0x30, 0x62, 0x30, 0x0F, 0x38, 0x0F];

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FbStatus {
    Ok = 0,
    ErrArg = 1,
    ErrRom = 2,
    ErrBios = 3,
    ErrState = 4,
    ErrSave = 5,
    ErrPanic = 6,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FbInfo {
    pub width: u32,
    pub height: u32,
    pub fps_num: u32,
    pub fps_den: u32,
    pub sample_rate: u32,
    pub ports: u32,
}

/// CORE-ABI v1.1 `FbDisplayFlags`. cbindgen's ScreamingSnakeCase plus gen-header's `FB_` prefix
/// spell it `FB_DISPLAY_VARIABLE_SIZE`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FbDisplayFlags {
    /// The frame size can change between frames (SNES). Never set for Game Boy.
    DisplayVariableSize = 1 << 0,
}

/// CORE-ABI v1.1 `FbDisplay`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FbDisplay {
    pub base_width: u32,
    pub base_height: u32,
    pub max_width: u32,
    pub max_height: u32,
    pub tv_par_num: u32,
    pub tv_par_den: u32,
    pub flags: u32,
}

/// One emulated Game Boy behind an opaque `FbCore*`.
pub struct FbCore {
    gb: Gb,
    poisoned: Cell<bool>,
    /// The four DMG shades as RGBA8888, lightest first.
    shades: [[u8; 4]; 4],
    /// The last finished frame, RGBA8888.
    rgba: Vec<[u8; 4]>,
    audio: VecDeque<[i16; 2]>,
    drained: Vec<[i16; 2]>,
    /// Battery RAM changed since the last `sram_read`.
    sram_dirty: Cell<bool>,
}

/// BGR555 to RGBA8888 by bit replication.
pub fn rgba555(c: u16) -> [u8; 4] {
    let e = |v: u16| -> u8 {
        let v = (v & 0x1F) as u8;
        v << 3 | v >> 2
    };
    [e(c), e(c >> 5), e(c >> 10), 255]
}

fn shades_from(rgb: &[u8]) -> [[u8; 4]; 4] {
    let mut s = [[0, 0, 0, 255]; 4];
    for (i, px) in s.iter_mut().enumerate() {
        px[..3].copy_from_slice(&rgb[i * 3..i * 3 + 3]);
    }
    s
}

impl FbCore {
    fn new(gb: Gb) -> FbCore {
        let mut core = FbCore {
            gb,
            poisoned: Cell::new(false),
            shades: shades_from(&PEA_SOUP),
            rgba: vec![[0, 0, 0, 255]; SCREEN_W * SCREEN_H],
            audio: VecDeque::with_capacity(AUDIO_CAP),
            drained: Vec::with_capacity(1024),
            sram_dirty: Cell::new(false),
        };
        core.convert_frame();
        core
    }

    fn convert_frame(&mut self) {
        if self.gb.color_output() {
            for (dst, &p) in self.rgba.iter_mut().zip(self.gb.framebuffer()) {
                *dst = rgba555(p);
            }
        } else {
            for (dst, &p) in self.rgba.iter_mut().zip(self.gb.framebuffer()) {
                *dst = self.shades[(p & 3) as usize];
            }
        }
    }

    fn run_frame(&mut self) {
        // A locked CPU still finishes the frame's time: FB_OK either way.
        self.gb.run_frame();
        self.gb.drain_audio(&mut self.drained);
        self.audio.extend(self.drained.drain(..));
        let excess = self.audio.len().saturating_sub(AUDIO_CAP);
        self.audio.drain(..excess);
        if self.gb.save_dirty() {
            self.sram_dirty.set(true);
        }
        self.convert_frame();
    }

    fn info(&self) -> FbInfo {
        // 4194304 Hz / 70224 dots per frame, reduced.
        FbInfo {
            width: SCREEN_W as u32,
            height: SCREEN_H as u32,
            fps_num: 262_144,
            fps_den: 4_389,
            sample_rate: SAMPLE_RATE,
            ports: 1,
        }
    }
}

/// CORE-ABI's mask bits 0-7 (A B Select Start Right Left Up Down) are the core's own order;
/// bits 8-11 (R L X Y) do not exist on a Game Boy and are ignored.
pub fn buttons_from_mask(mask: u32) -> u8 {
    (mask & 0xFF) as u8
}

/// Run `f` on a live core: `dead` for NULL or a poisoned core, and on a panic (which poisons it).
unsafe fn with_ref<T>(core: *const FbCore, dead: T, f: impl FnOnce(&FbCore) -> T) -> T {
    let Some(c) = (unsafe { core.as_ref() }) else { return dead };
    if c.poisoned.get() {
        return dead;
    }
    match catch_unwind(AssertUnwindSafe(|| f(c))) {
        Ok(v) => v,
        Err(_) => {
            c.poisoned.set(true);
            dead
        }
    }
}

unsafe fn with_mut<T>(core: *mut FbCore, dead: T, f: impl FnOnce(&mut FbCore) -> T) -> T {
    let Some(c) = (unsafe { core.as_mut() }) else { return dead };
    if c.poisoned.get() {
        return dead;
    }
    match catch_unwind(AssertUnwindSafe(|| f(&mut *c))) {
        Ok(v) => v,
        Err(_) => {
            c.poisoned.set(true);
            dead
        }
    }
}

/// The status for a call on `core` that cannot run: NULL is a bad argument, poisoned a panic.
unsafe fn dead_status(core: *const FbCore) -> FbStatus {
    if core.is_null() { FbStatus::ErrArg } else { FbStatus::ErrPanic }
}

/// The status for a bad argument: `FB_ERR_ARG`, or `FB_ERR_PANIC` if the core is poisoned.
unsafe fn bad_arg(core: *const FbCore) -> FbStatus {
    match unsafe { core.as_ref() } {
        Some(c) if c.poisoned.get() => FbStatus::ErrPanic,
        _ => FbStatus::ErrArg,
    }
}

unsafe fn bytes<'a>(ptr: *const u8, len: usize) -> Option<&'a [u8]> {
    if ptr.is_null() || len == 0 { None } else { Some(unsafe { std::slice::from_raw_parts(ptr, len) }) }
}

#[unsafe(no_mangle)]
pub extern "C" fn fb_gb_abi_version() -> u32 {
    ABI_VERSION
}

/// v1.1.
#[unsafe(no_mangle)]
pub extern "C" fn fb_gb_abi_minor() -> u32 {
    ABI_MINOR
}

/// Create a core from a .gb/.gbc image. `bios` is ignored (no boot ROM is used). Color games
/// run on a CGB, the rest on a DMG.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_gb_create(
    rom: *const u8,
    rom_len: usize,
    _bios: *const u8,
    _bios_len: usize,
    out: *mut FbStatus,
) -> *mut FbCore {
    let (core, status) = match unsafe { bytes(rom, rom_len) } {
        None => (std::ptr::null_mut(), FbStatus::ErrArg),
        Some(rom) => match catch_unwind(|| Gb::new(rom, Options::default()).map(FbCore::new)) {
            Ok(Ok(core)) => (Box::into_raw(Box::new(core)), FbStatus::Ok),
            Ok(Err(_)) => (std::ptr::null_mut(), FbStatus::ErrRom),
            Err(_) => (std::ptr::null_mut(), FbStatus::ErrPanic),
        },
    };
    if let Some(out) = unsafe { out.as_mut() } {
        *out = status;
    }
    core
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_gb_destroy(core: *mut FbCore) {
    if !core.is_null() {
        // Dropping only frees memory; a panic here would be a bug in std.
        let _ = catch_unwind(AssertUnwindSafe(|| drop(unsafe { Box::from_raw(core) })));
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_gb_info(core: *const FbCore) -> FbInfo {
    unsafe { with_ref(core, FbInfo::default(), FbCore::info) }
}

/// v1.1. Constant for the core's lifetime: 160x144 base and max, square pixels, fixed size.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_gb_display(core: *const FbCore) -> FbDisplay {
    unsafe {
        with_ref(core, FbDisplay::default(), |_| FbDisplay {
            base_width: SCREEN_W as u32,
            base_height: SCREEN_H as u32,
            max_width: SCREEN_W as u32,
            max_height: SCREEN_H as u32,
            tv_par_num: 1,
            tv_par_den: 1,
            flags: 0,
        })
    }
}

/// v1.1. Always 160x144. NULL pointers are skipped; a NULL or poisoned core writes 0x0.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_gb_frame_size(core: *const FbCore, width: *mut u32, height: *mut u32) {
    let (w, h) = unsafe { with_ref(core, (0, 0), |_| (SCREEN_W as u32, SCREEN_H as u32)) };
    if let Some(p) = unsafe { width.as_mut() } {
        *p = w;
    }
    if let Some(p) = unsafe { height.as_mut() } {
        *p = h;
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_gb_reset(core: *mut FbCore) -> FbStatus {
    let dead = unsafe { dead_status(core) };
    unsafe {
        with_mut(core, dead, |c| {
            c.gb.reset();
            c.convert_frame();
            FbStatus::Ok
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_gb_run_frame(core: *mut FbCore) -> FbStatus {
    let dead = unsafe { dead_status(core) };
    unsafe {
        with_mut(core, dead, |c| {
            c.run_frame();
            FbStatus::Ok
        })
    }
}

/// 160x144 RGBA8888, row stride 640 bytes, A = 255.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_gb_framebuffer(core: *const FbCore) -> *const u8 {
    unsafe { with_ref(core, std::ptr::null(), |c| c.rgba.as_ptr().cast::<u8>()) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_gb_audio_read(core: *mut FbCore, out: *mut i16, max_frames: usize) -> usize {
    if out.is_null() || max_frames == 0 {
        return 0;
    }
    unsafe {
        with_mut(core, 0, |c| {
            let n = max_frames.min(c.audio.len());
            let dst = std::slice::from_raw_parts_mut(out.cast::<[i16; 2]>(), n);
            for (d, s) in dst.iter_mut().zip(c.audio.drain(..n)) {
                *d = s;
            }
            n
        })
    }
}

/// Port 0 only; other ports are ignored. Bits 8-11 are ignored.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_gb_set_input(core: *mut FbCore, port: u32, mask: u32) {
    if port != 0 {
        return;
    }
    unsafe { with_mut(core, (), |c| c.gb.set_buttons(buttons_from_mask(mask))) }
}

/// The battery save's size: the external RAM, plus the 48-byte clock footer on MBC3 clock carts.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_gb_sram_size(core: *const FbCore) -> usize {
    unsafe { with_ref(core, 0, |c| c.gb.save_data().map_or(0, |d| d.len())) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_gb_sram_read(core: *const FbCore, out: *mut u8, cap: usize) -> usize {
    if out.is_null() || cap == 0 {
        return 0;
    }
    unsafe {
        with_ref(core, 0, |c| {
            let Some(data) = c.gb.save_data() else { return 0 };
            let n = cap.min(data.len());
            std::slice::from_raw_parts_mut(out, n).copy_from_slice(&data[..n]);
            c.sram_dirty.set(false);
            n
        })
    }
}

/// `len` must be the cartridge's save size exactly (`fb_gb_sram_size`).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_gb_sram_write(core: *mut FbCore, data: *const u8, len: usize) -> FbStatus {
    let dead = unsafe { dead_status(core) };
    let Some(data) = (unsafe { bytes(data, len) }) else {
        return unsafe { bad_arg(core) };
    };
    unsafe {
        with_mut(core, dead, |c| match c.gb.save_data() {
            Some(cur) if cur.len() == data.len() => {
                c.gb.load_save(data);
                c.sram_dirty.set(false);
                FbStatus::Ok
            }
            _ => FbStatus::ErrSave,
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_gb_sram_dirty(core: *const FbCore) -> bool {
    unsafe { with_ref(core, false, |c| c.sram_dirty.get()) }
}

/// Olive's own versioned state (`GBCS`, CRC-checked, bincode), without the ROM. Free it with
/// `fb_gb_buffer_free`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_gb_state_save(core: *mut FbCore, out: *mut *mut u8, out_len: *mut usize) -> FbStatus {
    let dead = unsafe { dead_status(core) };
    if out.is_null() || out_len.is_null() {
        return unsafe { bad_arg(core) };
    }
    unsafe {
        with_mut(core, dead, |c| {
            let buf = c.gb.save_state().into_boxed_slice();
            *out_len = buf.len();
            *out = Box::into_raw(buf).cast::<u8>();
            FbStatus::Ok
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_gb_state_load(core: *mut FbCore, data: *const u8, len: usize) -> FbStatus {
    let dead = unsafe { dead_status(core) };
    let Some(data) = (unsafe { bytes(data, len) }) else {
        return unsafe { bad_arg(core) };
    };
    unsafe {
        with_mut(core, dead, |c| match c.gb.load_state(data) {
            Ok(()) => {
                c.convert_frame();
                FbStatus::Ok
            }
            Err(_) => FbStatus::ErrState,
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_gb_buffer_free(ptr: *mut u8, len: usize) {
    if !ptr.is_null() {
        drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(ptr, len)) });
    }
}

/// v1.1. The host's local time for the MBC3 clock. Call after create and after every
/// state_load; the first call after loading a save adds the time since the save was written.
/// No effect on carts without a clock.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_gb_set_rtc(core: *mut FbCore, local_unix_secs: i64) {
    unsafe { with_mut(core, (), |c| c.gb.set_host_time(local_unix_secs)) }
}

/// v1.1. Four shades for Game Boy (DMG) games, lightest first, 4 x RGB. Applied from the next
/// run_frame (and to the current frame at once); ignored for Game Boy Color games.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_gb_set_dmg_palette(core: *mut FbCore, rgb: *const u8) -> FbStatus {
    let dead = unsafe { dead_status(core) };
    let Some(rgb) = (unsafe { bytes(rgb, 12) }) else {
        return unsafe { bad_arg(core) };
    };
    unsafe {
        with_mut(core, dead, |c| {
            c.shades = shades_from(rgb);
            c.convert_frame();
            FbStatus::Ok
        })
    }
}

/// v1.1. The cartridge runs with Game Boy Color features (CGB mode).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_gb_is_color(core: *const FbCore) -> bool {
    unsafe { with_ref(core, false, |c| c.gb.is_color()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 32 KiB ROM-only image that spins at 0x0150.
    pub(crate) fn tiny_rom(cgb: u8) -> Vec<u8> {
        use olive_core::cart::header::{NINTENDO_LOGO, header_checksum};
        let mut r = vec![0u8; 0x8000];
        r[0x100..0x104].copy_from_slice(&[0x00, 0xC3, 0x50, 0x01]);
        r[0x104..0x134].copy_from_slice(&NINTENDO_LOGO);
        r[0x143] = cgb;
        r[0x14D] = header_checksum(&r);
        r[0x150..0x152].copy_from_slice(&[0x18, 0xFE]);
        r
    }

    #[test]
    fn mask_keeps_bits_0_to_7() {
        assert_eq!(buttons_from_mask(0xFFF), 0xFF);
        assert_eq!(buttons_from_mask(0xC00), 0, "X and Y do not exist on a Game Boy");
    }

    #[test]
    fn a_poisoned_core_answers_panic_or_zero() {
        let rom = tiny_rom(0);
        unsafe {
            let c = fb_gb_create(rom.as_ptr(), rom.len(), std::ptr::null(), 0, std::ptr::null_mut());
            assert!(!c.is_null());
            assert_eq!(fb_gb_run_frame(c), FbStatus::Ok);
            // A panic inside a body poisons the core.
            assert_eq!(with_mut(c, 0, |_| -> i32 { panic!("test panic") }), 0);
            assert_eq!(fb_gb_run_frame(c), FbStatus::ErrPanic);
            assert_eq!(fb_gb_reset(c), FbStatus::ErrPanic);
            assert_eq!(fb_gb_state_load(c, std::ptr::null(), 0), FbStatus::ErrPanic);
            assert_eq!(fb_gb_set_dmg_palette(c, PEA_SOUP.as_ptr()), FbStatus::ErrPanic);
            assert!(fb_gb_framebuffer(c).is_null());
            assert_eq!(fb_gb_info(c), FbInfo::default());
            assert_eq!(fb_gb_display(c), FbDisplay::default());
            assert!(!fb_gb_is_color(c));
            fb_gb_destroy(c);
        }
    }

    #[test]
    fn fps_rational_is_the_reduced_clock_over_dots() {
        assert_eq!(262_144u64 * olive_core::FPS_DEN as u64, 4_389u64 * olive_core::FPS_NUM as u64);
        assert!((262_144.0 / 4_389.0 - 59.7275f64).abs() < 1e-3);
    }

    #[test]
    fn layouts_match_core_abi() {
        assert_eq!(std::mem::size_of::<FbInfo>(), 24);
        assert_eq!(std::mem::size_of::<FbDisplay>(), 28);
        assert_eq!(std::mem::size_of::<FbStatus>(), 4);
        assert_eq!(FbDisplayFlags::DisplayVariableSize as u32, 1);
    }
}
