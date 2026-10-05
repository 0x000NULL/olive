//! Save states: `b"GBCS"`, [`STATE_VERSION`] (u32 LE), the ROM's CRC32 (u32 LE), a CRC32 of the
//! body (u32 LE), then the body: bincode 1.x of the CPU and bus. The ROM, the frame buffer and
//! pending audio are not saved. A state from another game, another version or with a bad body
//! CRC is refused, not migrated.

#[cfg(feature = "savestate")]
use crate::{bus::Bus, cpu::Cpu, Gb};

pub const STATE_MAGIC: &[u8; 4] = b"GBCS";
pub const STATE_VERSION: u32 = 1;
const HEADER_LEN: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StateError {
    BadMagic,
    Version(u32),
    WrongGame,
    Corrupt(String),
}

impl std::fmt::Display for StateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StateError::BadMagic => write!(f, "not an Olive save state"),
            StateError::Version(v) => write!(f, "save state version {v}; this build reads version {STATE_VERSION}"),
            StateError::WrongGame => write!(f, "save state is from another game"),
            StateError::Corrupt(e) => write!(f, "save state is damaged: {e}"),
        }
    }
}

impl std::error::Error for StateError {}

#[cfg(feature = "savestate")]
#[derive(serde::Serialize)]
struct StateRef<'a> {
    cpu: &'a Cpu,
    bus: &'a Bus,
}

#[cfg(feature = "savestate")]
#[derive(serde::Deserialize)]
struct State {
    cpu: Cpu,
    bus: Bus,
}

#[cfg(feature = "savestate")]
impl Gb {
    pub fn save_state(&self) -> Vec<u8> {
        let body = bincode::serialize(&StateRef { cpu: &self.cpu, bus: &self.bus }).expect("state serialises");
        let mut out = Vec::with_capacity(HEADER_LEN + body.len());
        out.extend_from_slice(STATE_MAGIC);
        out.extend_from_slice(&STATE_VERSION.to_le_bytes());
        out.extend_from_slice(&self.rom_crc32().to_le_bytes());
        out.extend_from_slice(&crate::cart::crc32(&body).to_le_bytes());
        out.extend_from_slice(&body);
        out
    }

    pub fn load_state(&mut self, data: &[u8]) -> Result<(), StateError> {
        if data.len() < HEADER_LEN || &data[0..4] != STATE_MAGIC {
            return Err(StateError::BadMagic);
        }
        let word = |i: usize| u32::from_le_bytes(data[i..i + 4].try_into().unwrap());
        if word(4) != STATE_VERSION {
            return Err(StateError::Version(word(4)));
        }
        if word(8) != self.rom_crc32() {
            return Err(StateError::WrongGame);
        }
        let body = &data[HEADER_LEN..];
        if crate::cart::crc32(body) != word(12) {
            return Err(StateError::Corrupt("checksum mismatch".into()));
        }
        let s: State = bincode::deserialize(body).map_err(|e| StateError::Corrupt(e.to_string()))?;
        let mut bus = s.bus;
        bus.cart.adopt_rom(&self.bus.cart);
        // Keep the live picture and serial log; the state has neither.
        bus.ppu.fb = std::mem::take(&mut self.bus.ppu.fb);
        bus.serial.out = std::mem::take(&mut self.bus.serial.out);
        bus.ly_stub = self.bus.ly_stub;
        self.cpu = s.cpu;
        self.bus = bus;
        Ok(())
    }
}
