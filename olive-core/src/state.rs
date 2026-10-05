//! Save states: `b"GBCS"`, [`STATE_VERSION`] (u32 LE), the ROM's CRC32 (u32 LE), a CRC32 of the
//! body (u32 LE), then the body: bincode 1.x of the CPU and bus. The ROM, the frame buffer and
//! pending audio are not saved. A state from another game, another version or with a bad body
//! CRC is refused, not migrated.

#[cfg(feature = "savestate")]
use crate::{bus::Bus, cpu::Cpu, Gb};

pub const STATE_MAGIC: &[u8; 4] = b"GBCS";
/// Bump on any change to what the state serialises (the fingerprint test below catches it).
/// v1: Olive 0.1.0. v2: Olive 0.2.0 (PPU line-start and FIFO timing, APU grid, new mappers).
pub const STATE_VERSION: u32 = 2;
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
        // Same encoding as bincode::serialize, but a body that does not end exactly where the
        // layout does is refused: layout drift becomes an error, never a garbled machine.
        use bincode::Options;
        let s: State = bincode::DefaultOptions::new()
            .with_fixint_encoding()
            .reject_trailing_bytes()
            .deserialize(body)
            .map_err(|e| StateError::Corrupt(e.to_string()))?;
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

#[cfg(all(test, feature = "savestate"))]
mod tests {
    use crate::cart::header::{header_checksum, NINTENDO_LOGO};
    use crate::{Gb, Options, StateError, STATE_VERSION};

    fn rom(cart_type: u8, cgb: u8) -> Vec<u8> {
        let mut r = vec![0u8; 0x8000];
        r[0x100..0x104].copy_from_slice(&[0x00, 0xC3, 0x50, 0x01]);
        r[0x104..0x134].copy_from_slice(&NINTENDO_LOGO);
        r[0x143] = cgb;
        r[0x147] = cart_type;
        r[0x149] = if cart_type == 0 { 0 } else { 2 };
        r[0x14D] = header_checksum(&r);
        r[0x150..0x152].copy_from_slice(&[0x18, 0xFE]);
        r
    }

    /// The serialised layout's fingerprint: the body length of fresh machines, one per model and
    /// a few mappers. If this changes, bump STATE_VERSION (old states would no longer load), then
    /// update the numbers here.
    #[test]
    fn layout_fingerprint_matches_the_state_version() {
        let lens: Vec<usize> = [(0x00, 0x00), (0x13, 0x00), (0x10, 0x80), (0x1B, 0xC0), (0x22, 0x00), (0xFC, 0x00)]
            .iter()
            .map(|&(t, c)| Gb::new(&rom(t, c), Options::default()).unwrap().save_state().len())
            .collect();
        assert_eq!((STATE_VERSION, lens), (2, vec![49974, 58169, 58195, 58170, 50247, 58231]));
    }

    #[test]
    fn a_state_from_another_version_is_refused() {
        let mut gb = Gb::new(&rom(0x00, 0x00), Options::default()).unwrap();
        let mut s = gb.save_state();
        s[4..8].copy_from_slice(&(STATE_VERSION - 1).to_le_bytes());
        assert_eq!(gb.load_state(&s), Err(StateError::Version(STATE_VERSION - 1)));
    }

    #[test]
    fn trailing_bytes_are_refused() {
        let mut gb = Gb::new(&rom(0x00, 0x00), Options::default()).unwrap();
        let mut s = gb.save_state();
        s.push(0);
        // The body CRC covers the extra byte too, so fix it up to reach the decoder.
        let crc = crate::cart::crc32(&s[16..]);
        s[12..16].copy_from_slice(&crc.to_le_bytes());
        assert!(matches!(gb.load_state(&s), Err(StateError::Corrupt(_))));
    }
}
