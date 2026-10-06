//! Olive's emulation core: a Game Boy (DMG) and Game Boy Color (CGB) without a boot ROM.
//!
//! Zero dependencies by default; the `savestate` feature adds serde + bincode 1.x for
//! [`state`].

pub mod apu;
pub mod boot;
pub mod bus;
pub mod cart;
pub mod compat_palettes;
pub mod cpu;
pub mod joypad;
pub mod ppu;
pub mod serial;
pub mod state;
pub mod timer;

pub use cart::{CgbFlag, Header, LoadError, MapperKind};
pub use joypad::button;
pub use ppu::{SCREEN_H, SCREEN_W};
pub use state::{StateError, STATE_VERSION};

use bus::Bus;
use std::io::Write as _;
use cpu::{Cpu, RunState};

#[cfg(feature = "savestate")]
use serde::{Deserialize, Serialize};

/// 4.194304 MHz.
pub const CLOCK_HZ: u32 = 4_194_304;
/// Dots per frame: 456 x 154.
pub const DOTS_PER_FRAME: u32 = ppu::DOTS_PER_FRAME;
/// Exact refresh rate as a fraction: 4194304 / 70224 (about 59.7275 Hz).
pub const FPS_NUM: u32 = CLOCK_HZ;
pub const FPS_DEN: u32 = DOTS_PER_FRAME;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "savestate", derive(Serialize, Deserialize))]
pub enum Model {
    #[default]
    Dmg,
    Cgb,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Options {
    /// Force a model. Default: CGB for Color-capable carts, DMG otherwise.
    pub model: Option<Model>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopReason {
    /// V-Blank started.
    Frame,
    /// The LCD is off and a frame's worth of time passed.
    Timeout,
    /// An illegal opcode locked the CPU.
    Locked,
}

pub struct Gb {
    pub cpu: Cpu,
    pub bus: Bus,
    pub header: Header,
    rom_crc: u32,
    /// A copy of the cart ROM for reset.
    rom: Vec<u8>,
    options: Options,
    /// A trace line per instruction goes here when set (Gameboy Doctor format).
    pub trace: Option<Box<dyn std::io::Write>>,
    /// The last step was an interrupt dispatch (no trace line before the handler's first opcode).
    trace_skip: bool,
}

impl Gb {
    pub fn new(rom: &[u8], options: Options) -> Result<Gb, LoadError> {
        let (cart, header) = cart::Cart::new(rom)?;
        let model = options.model.unwrap_or(if header.cgb == CgbFlag::DmgOnly { Model::Dmg } else { Model::Cgb });
        let cgb_game = model == Model::Cgb && header.cgb != CgbFlag::DmgOnly;
        let rom_crc = cart.crc32;
        let mut bus = Bus::new(cart, model, cgb_game);
        boot::io(&mut bus, &header);
        let cpu = boot::cpu(model, cgb_game, &header, header.header_checksum == 0);
        Ok(Gb { cpu, bus, header, rom_crc, rom: rom.to_vec(), options, trace: None, trace_skip: false })
    }

    /// Power-cycle, keeping the battery RAM and the clock.
    pub fn reset(&mut self) {
        let ram = self.bus.cart.ram.clone();
        let rtc = self.bus.cart.rtc.clone();
        let trace = self.trace.take();
        let ly_stub = self.bus.ly_stub;
        if let Ok(mut g) = Gb::new(&self.rom, self.options) {
            g.bus.cart.ram = ram;
            g.bus.cart.rtc = rtc;
            g.trace = trace;
            g.bus.ly_stub = ly_stub;
            *self = g;
        }
    }

    pub fn model(&self) -> Model {
        self.bus.model
    }

    /// A Color game running with CGB features.
    pub fn is_color(&self) -> bool {
        self.bus.cgb
    }

    /// The picture holds BGR555 colours (true) or DMG shades 0-3 (false).
    pub fn color_output(&self) -> bool {
        self.bus.ppu.color_output()
    }

    pub fn rom_crc32(&self) -> u32 {
        self.rom_crc
    }

    /// Run one instruction (or interrupt dispatch, or one halted M-cycle).
    pub fn step(&mut self) {
        // Trace lines follow Gameboy Doctor's convention: one line before each executed opcode,
        // none while halted, and an interrupt dispatch merged with the first instruction of the
        // handler (no line for the state at the vector).
        if self.trace.is_none() {
            self.cpu.step(&mut self.bus);
            return;
        }
        let halted = self.cpu.state == RunState::Halted;
        // A halted CPU can wake and run an opcode within one step; registers do not change while
        // halted, so the line is taken before the step and written if an opcode ran.
        let line = (self.cpu.state == RunState::Running && !self.trace_skip || halted).then(|| self.trace_line());
        let instrs = self.cpu.instrs;
        let was_running = self.cpu.state == RunState::Running;
        self.cpu.step(&mut self.bus);
        let ran = self.cpu.instrs != instrs;
        if let Some(l) = line
            && (ran || !halted)
            && let Some(t) = self.trace.as_mut()
        {
            let _ = writeln!(t, "{l}");
        }
        self.trace_skip = (was_running || halted) && !ran && self.cpu.state == RunState::Running;
    }

    fn trace_line(&self) -> String {
        let c = &self.cpu;
        let pc = c.pc;
        let m = |o: u16| self.bus.peek(pc.wrapping_add(o));
        format!(
            "A:{:02X} F:{:02X} B:{:02X} C:{:02X} D:{:02X} E:{:02X} H:{:02X} L:{:02X} SP:{:04X} PC:{:04X} PCMEM:{:02X},{:02X},{:02X},{:02X}",
            c.a,
            c.f,
            c.b,
            c.c,
            c.d,
            c.e,
            c.h,
            c.l,
            c.sp,
            pc,
            m(0),
            m(1),
            m(2),
            m(3)
        )
    }

    /// Run until the next V-Blank (or a frame's worth of time with the LCD off).
    pub fn run_frame(&mut self) -> StopReason {
        let start = self.bus.dots;
        self.bus.ppu.frame_done = false;
        loop {
            self.step();
            if self.bus.ppu.frame_done {
                return StopReason::Frame;
            }
            if self.cpu.state == RunState::Locked {
                // Keep time moving so the frame cadence holds.
                while self.bus.dots - start < DOTS_PER_FRAME as u64 {
                    self.bus.tick();
                }
                return StopReason::Locked;
            }
            if self.bus.dots - start >= DOTS_PER_FRAME as u64 && !self.bus.ppu.lcd_on() {
                return StopReason::Timeout;
            }
            if self.bus.dots - start >= 2 * DOTS_PER_FRAME as u64 {
                return StopReason::Timeout;
            }
        }
    }

    /// 160x144 pixels: shades 0-3 (DMG) or BGR555 colours (see [`Gb::color_output`]).
    pub fn framebuffer(&self) -> &[u16] {
        &self.bus.ppu.fb
    }

    pub fn frame_count(&self) -> u64 {
        self.bus.ppu.frame
    }

    /// Stereo samples at [`apu::SAMPLE_RATE`] produced since the last drain.
    pub fn drain_audio(&mut self, out: &mut Vec<[i16; 2]>) {
        out.append(&mut self.bus.apu.samples);
    }

    /// Held buttons, CORE-ABI bit order (A B Select Start Right Left Up Down).
    pub fn set_buttons(&mut self, held: u8) {
        self.bus.set_buttons(held);
    }

    pub fn peek(&self, addr: u16) -> u8 {
        self.bus.peek(addr)
    }

    /// Bytes written to the serial port so far.
    pub fn serial_out(&self) -> &[u8] {
        &self.bus.serial.out
    }

    /// The battery save (RAM plus the clock footer), if the cartridge has a battery.
    pub fn save_data(&self) -> Option<Vec<u8>> {
        self.bus.cart.save_data()
    }

    pub fn load_save(&mut self, data: &[u8]) -> bool {
        self.bus.cart.load_save(data)
    }

    pub fn save_dirty(&mut self) -> bool {
        self.bus.cart.take_dirty()
    }

    /// MBC7 tilt (Kirby Tilt 'n' Tumble and friends), -1.0..1.0 per axis, right and down positive.
    pub fn set_tilt(&mut self, x: f32, y: f32) {
        self.bus.cart.tilt = (x, y);
    }

    /// Whether the rumble motor ran during the frames since the last call (MBC5 rumble carts;
    /// always false for other carts). Call once per emulated frame and pass it to the pads.
    pub fn take_rumble(&mut self) -> bool {
        let cart = &mut self.bus.cart;
        let on = cart.rumble_on || cart.rumble_seen;
        cart.rumble_seen = false;
        on
    }

    /// The host's local Unix time for the cartridge clock.
    pub fn set_host_time(&mut self, now: i64) {
        self.bus.cart.sync_host_time(now);
    }
}
