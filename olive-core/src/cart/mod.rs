//! Cartridges: ROM, external RAM and the memory bank controllers (Pan Docs "MBCs").

pub mod header;
pub mod eeprom;
pub mod rtc;

pub use header::{CgbFlag, Header, HeaderError, MapperKind};
use eeprom::Eeprom;
use rtc::Rtc;

#[cfg(feature = "savestate")]
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadError {
    Header(HeaderError),
    UnsupportedMapper(MapperKind),
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LoadError::Header(e) => write!(f, "{e}"),
            LoadError::UnsupportedMapper(m) => write!(f, "unsupported cartridge mapper {m:?}"),
        }
    }
}

impl std::error::Error for LoadError {}

impl From<HeaderError> for LoadError {
    fn from(e: HeaderError) -> Self {
        LoadError::Header(e)
    }
}

/// Bank-controller registers.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "savestate", derive(Serialize, Deserialize))]
pub enum Mbc {
    RomOnly,
    Mbc1 { ram_on: bool, bank1: u8, bank2: u8, mode: bool, multi: bool },
    Mbc2 { ram_on: bool, bank: u8 },
    Mbc3 { ram_on: bool, bank: u8, sel: u8 },
    Mbc5 { ram_on: bool, bank: u16, ram_bank: u8 },
    /// HuC1: A000-BFFF is RAM, or the IR port after a 0x0E write to 0000-1FFF.
    HuC1 { ir_mode: bool, bank: u8, ram_bank: u8 },
    /// MBC7: accelerometer and a 93LC56 EEPROM behind registers in A000-AFFF.
    Mbc7 { en1: bool, en2: bool, bank: u8, x: u16, y: u16, latch_ready: bool, eeprom: Eeprom },
    /// Pocket Camera (stub): MBC3-like banking; RAM bank 0x10+ selects the camera registers. A
    /// capture finishes at once with a blank picture.
    Camera { ram_on: bool, bank: u8, ram_bank: u8, regs: Vec<u8> },
}

#[derive(Debug, Clone)]
#[cfg_attr(feature = "savestate", derive(Serialize, Deserialize))]
pub struct Cart {
    #[cfg_attr(feature = "savestate", serde(skip))]
    rom: Vec<u8>,
    pub ram: Vec<u8>,
    pub mbc: Mbc,
    pub rtc: Option<Rtc>,
    /// Rumble motor state (MBC5 rumble carts: RAM bank bit 3).
    pub rumble_on: bool,
    /// The motor was switched on since the last `Gb::take_rumble` (games pulse it within a
    /// frame). Not part of a save state.
    #[cfg_attr(feature = "savestate", serde(skip))]
    pub rumble_seen: bool,
    #[cfg_attr(feature = "savestate", serde(skip))]
    rom_banks: usize,
    #[cfg_attr(feature = "savestate", serde(skip))]
    battery: bool,
    #[cfg_attr(feature = "savestate", serde(skip))]
    rumble: bool,
    /// External RAM or the clock was written since the last `take_dirty`.
    pub dirty: bool,
    /// MBC7 tilt, -1.0..1.0 on each axis (right and down positive); the front end sets it.
    pub tilt: (f32, f32),
    /// CRC32 of the ROM (save states check it).
    #[cfg_attr(feature = "savestate", serde(skip))]
    pub crc32: u32,
}

impl Cart {
    pub fn new(rom: &[u8]) -> Result<(Cart, Header), LoadError> {
        let header = Header::parse(rom)?;
        if rom.len() < 0x8000 {
            return Err(LoadError::Header(HeaderError::TooSmall(rom.len())));
        }
        let mbc = match header.mapper {
            MapperKind::RomOnly => Mbc::RomOnly,
            MapperKind::Mbc1 | MapperKind::Mbc1Multi => {
                Mbc::Mbc1 { ram_on: false, bank1: 1, bank2: 0, mode: false, multi: header.mapper == MapperKind::Mbc1Multi }
            }
            MapperKind::Mbc2 => Mbc::Mbc2 { ram_on: false, bank: 1 },
            MapperKind::Mbc3 => Mbc::Mbc3 { ram_on: false, bank: 1, sel: 0 },
            MapperKind::Mbc5 => Mbc::Mbc5 { ram_on: false, bank: 1, ram_bank: 0 },
            MapperKind::HuC1 => Mbc::HuC1 { ir_mode: false, bank: 1, ram_bank: 0 },
            MapperKind::Mbc7 => Mbc::Mbc7 { en1: false, en2: false, bank: 1, x: 0x8000, y: 0x8000, latch_ready: false, eeprom: Eeprom::default() },
            MapperKind::PocketCamera => Mbc::Camera { ram_on: false, bank: 1, ram_bank: 0, regs: vec![0; 0x36] },
            m => return Err(LoadError::UnsupportedMapper(m)),
        };
        // Pad the ROM to a power-of-two bank count so bank masking is a modulo.
        let banks = (rom.len().div_ceil(0x4000)).next_power_of_two().max(2);
        let mut r = rom.to_vec();
        r.resize(banks * 0x4000, 0xFF);
        let cart = Cart {
            rom: r,
            ram: vec![0; header.ram_bytes],
            mbc,
            rtc: if header.rtc { Some(Rtc::default()) } else { None },
            rumble_on: false,
            rumble_seen: false,
            rom_banks: banks,
            battery: header.battery,
            rumble: header.rumble,
            dirty: false,
            tilt: (0.0, 0.0),
            crc32: crc32(rom),
        };
        Ok((cart, header))
    }

    pub fn rom(&self) -> &[u8] {
        &self.rom
    }

    /// Put back what a save state leaves out.
    pub fn adopt_rom(&mut self, from: &Cart) {
        self.rom = from.rom.clone();
        self.rom_banks = from.rom_banks;
        self.battery = from.battery;
        self.rumble = from.rumble;
        self.crc32 = from.crc32;
    }

    pub fn has_battery(&self) -> bool {
        self.battery
    }

    fn rom_at(&self, bank: usize, addr: u16) -> u8 {
        self.rom[(bank % self.rom_banks) * 0x4000 + (addr as usize & 0x3FFF)]
    }

    pub fn read_rom(&self, addr: u16) -> u8 {
        match &self.mbc {
            Mbc::RomOnly => self.rom[addr as usize],
            &Mbc::Mbc1 { bank1, bank2, mode, multi, .. } => {
                let (shift, b1) = if multi { (4, bank1 & 0x0F) } else { (5, bank1) };
                if addr < 0x4000 {
                    let bank = if mode { (bank2 as usize) << shift } else { 0 };
                    self.rom_at(bank, addr)
                } else {
                    self.rom_at((bank2 as usize) << shift | b1 as usize, addr)
                }
            }
            &Mbc::Mbc2 { bank, .. } => {
                if addr < 0x4000 { self.rom_at(0, addr) } else { self.rom_at(bank as usize, addr) }
            }
            &Mbc::Mbc3 { bank, .. } => {
                if addr < 0x4000 { self.rom_at(0, addr) } else { self.rom_at(bank as usize, addr) }
            }
            &Mbc::Mbc5 { bank, .. } => {
                if addr < 0x4000 { self.rom_at(0, addr) } else { self.rom_at(bank as usize, addr) }
            }
            &Mbc::HuC1 { bank, .. } | &Mbc::Mbc7 { bank, .. } | &Mbc::Camera { bank, .. } => {
                if addr < 0x4000 { self.rom_at(0, addr) } else { self.rom_at(bank as usize, addr) }
            }
        }
    }

    pub fn write_rom(&mut self, addr: u16, v: u8) {
        let rumble = self.rumble;
        match &mut self.mbc {
            Mbc::RomOnly => {}
            Mbc::Mbc1 { ram_on, bank1, bank2, mode, .. } => match addr {
                0x0000..=0x1FFF => *ram_on = v & 0x0F == 0x0A,
                0x2000..=0x3FFF => *bank1 = if v & 0x1F == 0 { 1 } else { v & 0x1F },
                0x4000..=0x5FFF => *bank2 = v & 3,
                _ => *mode = v & 1 != 0,
            },
            Mbc::Mbc2 { ram_on, bank } => {
                if addr < 0x4000 {
                    if addr & 0x100 == 0 {
                        *ram_on = v & 0x0F == 0x0A;
                    } else {
                        *bank = if v & 0x0F == 0 { 1 } else { v & 0x0F };
                    }
                }
            }
            Mbc::Mbc3 { ram_on, bank, sel } => match addr {
                0x0000..=0x1FFF => *ram_on = v & 0x0F == 0x0A,
                0x2000..=0x3FFF => *bank = if v & 0x7F == 0 { 1 } else { v & 0x7F },
                0x4000..=0x5FFF => *sel = v & 0x0F,
                _ => {
                    if let Some(rtc) = self.rtc.as_mut() {
                        rtc.latch_write(v);
                    }
                }
            },
            Mbc::Mbc5 { ram_on, bank, ram_bank } => match addr {
                0x0000..=0x1FFF => *ram_on = v == 0x0A,
                0x2000..=0x2FFF => *bank = (*bank & 0x100) | v as u16,
                0x3000..=0x3FFF => *bank = (*bank & 0xFF) | ((v as u16 & 1) << 8),
                0x4000..=0x5FFF => {
                    if rumble {
                        self.rumble_on = v & 0x08 != 0;
                        self.rumble_seen |= self.rumble_on;
                        *ram_bank = v & 0x07;
                    } else {
                        *ram_bank = v & 0x0F;
                    }
                }
                _ => {}
            },
            Mbc::HuC1 { ir_mode, bank, ram_bank } => match addr {
                0x0000..=0x1FFF => *ir_mode = v == 0x0E,
                0x2000..=0x3FFF => *bank = v & 0x3F,
                0x4000..=0x5FFF => *ram_bank = v & 0x03,
                _ => {}
            },
            Mbc::Mbc7 { en1, en2, bank, .. } => match addr {
                0x0000..=0x1FFF => *en1 = v == 0x0A,
                0x2000..=0x3FFF => *bank = v & 0x7F,
                0x4000..=0x5FFF => *en2 = v == 0x40,
                _ => {}
            },
            Mbc::Camera { ram_on, bank, ram_bank, .. } => match addr {
                0x0000..=0x1FFF => *ram_on = v & 0x0F == 0x0A,
                0x2000..=0x3FFF => *bank = v & 0x3F,
                0x4000..=0x5FFF => *ram_bank = v & 0x1F,
                _ => {}
            },
        }
    }

    fn ram_index(&self, bank: usize, addr: u16) -> Option<usize> {
        if self.ram.is_empty() {
            return None;
        }
        Some((bank * 0x2000 + (addr as usize & 0x1FFF)) % self.ram.len())
    }

    /// 0xA000-0xBFFF.
    pub fn read_ram(&self, addr: u16) -> u8 {
        match &self.mbc {
            Mbc::RomOnly => self.ram_index(0, addr).map_or(0xFF, |i| self.ram[i]),
            &Mbc::Mbc1 { ram_on, bank2, mode, .. } => {
                if !ram_on {
                    return 0xFF;
                }
                let bank = if mode { bank2 as usize } else { 0 };
                self.ram_index(bank, addr).map_or(0xFF, |i| self.ram[i])
            }
            &Mbc::Mbc2 { ram_on, .. } => {
                if !ram_on {
                    return 0xFF;
                }
                0xF0 | self.ram[addr as usize & 0x1FF] & 0x0F
            }
            &Mbc::Mbc3 { ram_on, sel, .. } => {
                if !ram_on {
                    return 0xFF;
                }
                match sel {
                    0x00..=0x07 => self.ram_index(sel as usize, addr).map_or(0xFF, |i| self.ram[i]),
                    0x08..=0x0C => self.rtc.as_ref().map_or(0xFF, |r| r.read(sel)),
                    _ => 0xFF,
                }
            }
            &Mbc::Mbc5 { ram_on, ram_bank, .. } => {
                if !ram_on {
                    return 0xFF;
                }
                self.ram_index(ram_bank as usize, addr).map_or(0xFF, |i| self.ram[i])
            }
            &Mbc::HuC1 { ir_mode, ram_bank, .. } => {
                // IR mode: 0xC0 = no light seen (nothing is ever there to send it).
                if ir_mode { 0xC0 } else { self.ram_index(ram_bank as usize, addr).map_or(0xFF, |i| self.ram[i]) }
            }
            Mbc::Mbc7 { en1, en2, x, y, eeprom, .. } => {
                if !(*en1 && *en2) || addr >= 0xB000 {
                    return 0xFF;
                }
                match (addr >> 4) & 0xF {
                    0x2 => *x as u8,
                    0x3 => (*x >> 8) as u8,
                    0x4 => *y as u8,
                    0x5 => (*y >> 8) as u8,
                    0x6 => 0x00,
                    0x8 => eeprom.read(),
                    _ => 0xFF,
                }
            }
            Mbc::Camera { ram_bank, regs, .. } => {
                if *ram_bank & 0x10 != 0 {
                    // Only A000 reads back (bits 1-2; bit 0, busy, is never set here).
                    if addr & 0x7F == 0 { regs[0] & 0x06 } else { 0x00 }
                } else {
                    self.ram_index(*ram_bank as usize & 0x0F, addr).map_or(0xFF, |i| self.ram[i])
                }
            }
        }
    }

    pub fn write_ram(&mut self, addr: u16, v: u8) {
        let idx = match &self.mbc {
            Mbc::RomOnly => self.ram_index(0, addr),
            &Mbc::Mbc1 { ram_on, bank2, mode, .. } => {
                if !ram_on {
                    None
                } else {
                    self.ram_index(if mode { bank2 as usize } else { 0 }, addr)
                }
            }
            &Mbc::Mbc2 { ram_on, .. } => {
                if ram_on {
                    self.ram[addr as usize & 0x1FF] = v & 0x0F;
                    self.dirty = true;
                }
                None
            }
            &Mbc::Mbc3 { ram_on, sel, .. } => {
                if !ram_on {
                    None
                } else if sel <= 7 {
                    self.ram_index(sel as usize, addr)
                } else {
                    if let (0x08..=0x0C, Some(rtc)) = (sel, self.rtc.as_mut()) {
                        rtc.write(sel, v);
                        self.dirty = true;
                    }
                    None
                }
            }
            &Mbc::Mbc5 { ram_on, ram_bank, .. } => {
                if ram_on {
                    self.ram_index(ram_bank as usize, addr)
                } else {
                    None
                }
            }
            &Mbc::HuC1 { ir_mode, ram_bank, .. } => {
                // IR mode: 0x01 lights the LED; nothing receives it.
                if ir_mode { None } else { self.ram_index(ram_bank as usize, addr) }
            }
            Mbc::Mbc7 { .. } => {
                self.write_mbc7(addr, v);
                None
            }
            &Mbc::Camera { ram_on, ram_bank, .. } => {
                if ram_bank & 0x10 != 0 {
                    self.write_camera_reg(addr, v);
                    None
                } else if ram_on {
                    self.ram_index(ram_bank as usize & 0x0F, addr)
                } else {
                    None
                }
            }
        };
        if let Some(i) = idx
            && self.ram[i] != v {
                self.ram[i] = v;
                self.dirty = true;
            }
    }

    fn write_mbc7(&mut self, addr: u16, v: u8) {
        let (tx, ty) = self.tilt;
        let Mbc::Mbc7 { en1, en2, x, y, latch_ready, eeprom, .. } = &mut self.mbc else { return };
        if !(*en1 && *en2) || addr >= 0xB000 {
            return;
        }
        match (addr >> 4) & 0xF {
            0x0 => {
                if v == 0x55 {
                    *x = 0x8000;
                    *y = 0x8000;
                    *latch_ready = true;
                }
            }
            0x1 => {
                if v == 0xAA && *latch_ready {
                    // Centred at 0x81D0; gravity moves it by about 0x70. Lower X is right and
                    // higher Y is up (Pan Docs "MBC7").
                    *x = (0x81D0 as f32 - tx.clamp(-1.0, 1.0) * 0x70 as f32) as u16;
                    *y = (0x81D0 as f32 - ty.clamp(-1.0, 1.0) * 0x70 as f32) as u16;
                    *latch_ready = false;
                }
            }
            0x8
                if eeprom.write(v, &mut self.ram) => {
                    self.dirty = true;
                }
            _ => {}
        }
    }

    fn write_camera_reg(&mut self, addr: u16, v: u8) {
        let Mbc::Camera { regs, .. } = &mut self.mbc else { return };
        let r = (addr & 0x7F) as usize;
        if r == 0 {
            // Bit 0 starts a capture. The stub has no sensor, so the capture completes at once
            // with a blank (white) picture in RAM bank 0 at A100.
            regs[0] = v & 0x06;
            if v & 1 != 0 && self.ram.len() >= 0x100 + 0xE00 {
                self.ram[0x100..0x100 + 0xE00].fill(0);
                self.dirty = true;
            }
        } else if r < regs.len() {
            regs[r] = v;
        }
    }

    /// Advance cartridge time (the MBC3 clock) by `dots` at the 4.194304 MHz rate.
    pub fn advance(&mut self, dots: u32) {
        if let Some(r) = self.rtc.as_mut() {
            r.advance(dots);
        }
    }

    /// The host's local Unix time, for the clock.
    pub fn sync_host_time(&mut self, now: i64) {
        if let Some(r) = self.rtc.as_mut() {
            r.sync_host(now);
        }
    }

    /// The battery save: the external RAM, plus the clock footer for MBC3 clock carts.
    pub fn save_data(&self) -> Option<Vec<u8>> {
        if !self.battery {
            return None;
        }
        let mut out = self.ram.clone();
        if let Some(r) = &self.rtc {
            out.extend_from_slice(&r.footer());
        }
        Some(out)
    }

    pub fn save_len(&self) -> usize {
        if !self.battery {
            return 0;
        }
        self.ram.len() + if self.rtc.is_some() { rtc::FOOTER_LEN } else { 0 }
    }

    /// Load a battery save. Accepts the RAM alone, or RAM plus a 44/48-byte clock footer.
    pub fn load_save(&mut self, data: &[u8]) -> bool {
        let n = self.ram.len();
        if data.len() < n {
            return false;
        }
        self.ram.copy_from_slice(&data[..n]);
        let rest = &data[n..];
        if let Some(r) = self.rtc.as_mut()
            && !rest.is_empty() {
                r.load_footer(rest);
            }
        true
    }

    pub fn take_dirty(&mut self) -> bool {
        std::mem::take(&mut self.dirty)
    }
}

/// CRC-32 (IEEE), used to tie save states to a ROM.
pub fn crc32(data: &[u8]) -> u32 {
    let mut table = [0u32; 256];
    for (i, t) in table.iter_mut().enumerate() {
        let mut c = i as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
        }
        *t = c;
    }
    let mut crc = !0u32;
    for &b in data {
        crc = table[((crc ^ b as u32) & 0xFF) as usize] ^ (crc >> 8);
    }
    !crc
}

#[cfg(test)]
mod tests {
    use super::header::{header_checksum, NINTENDO_LOGO};
    use super::*;

    fn rom(cart_type: u8, banks_log2: u8, ram: u8) -> Vec<u8> {
        let banks = 2usize << banks_log2;
        let mut r = vec![0u8; banks * 0x4000];
        for b in 0..banks {
            r[b * 0x4000 + 0x100] = b as u8; // a bank marker away from the header
            r[b * 0x4000 + 0x2000] = (b >> 8) as u8;
        }
        r[0x104..0x134].copy_from_slice(&NINTENDO_LOGO);
        r[0x147] = cart_type;
        r[0x148] = banks_log2;
        r[0x149] = ram;
        r[0x14D] = header_checksum(&r);
        r
    }

    fn bank_at_4000(c: &Cart) -> usize {
        c.read_rom(0x4100) as usize | (c.read_rom(0x6000) as usize) << 8
    }

    #[test]
    fn mbc5_rumble_latches_a_pulse() {
        let (mut c, h) = Cart::new(&rom(0x1E, 2, 3)).unwrap(); // MBC5 + rumble + RAM + battery
        assert!(h.rumble);
        c.write_rom(0x4000, 0x0B);
        assert!(c.rumble_on && c.rumble_seen);
        c.write_rom(0x4000, 0x03);
        assert!(!c.rumble_on && c.rumble_seen, "a pulse within the frame is remembered");
        // Other MBC5 carts have no motor: bit 3 selects a RAM bank.
        let (mut plain, _) = Cart::new(&rom(0x1B, 2, 4)).unwrap();
        plain.write_rom(0x4000, 0x08);
        assert!(!plain.rumble_on && !plain.rumble_seen);
    }

    #[test]
    fn crc32_matches_reference() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn mbc1_banking_and_mode() {
        let (mut c, _) = Cart::new(&rom(0x03, 6, 3)).unwrap(); // 2 MiB, 32 KiB RAM
        c.write_rom(0x2000, 0x00);
        assert_eq!(bank_at_4000(&c), 1, "bank 0 maps to 1");
        c.write_rom(0x2000, 0x12);
        c.write_rom(0x4000, 0x02);
        assert_eq!(bank_at_4000(&c), 0x52);
        assert_eq!(c.read_rom(0x0100), 0, "mode 0: bank 0 at 0000");
        c.write_rom(0x6000, 1);
        assert_eq!(c.read_rom(0x0100), 0x40, "mode 1: bank2 << 5 at 0000");
        // RAM banking in mode 1, disabled RAM reads FF.
        assert_eq!(c.read_ram(0xA000), 0xFF);
        c.write_rom(0x0000, 0x0A);
        c.write_ram(0xA000, 0x77);
        c.write_rom(0x4000, 0x01);
        assert_ne!(c.read_ram(0xA000), 0x77);
        c.write_rom(0x4000, 0x02);
        assert_eq!(c.read_ram(0xA000), 0x77);
    }

    #[test]
    fn mbc2_nibble_ram_and_a8_select() {
        let (mut c, _) = Cart::new(&rom(0x06, 3, 0)).unwrap();
        c.write_rom(0x2100, 0x05);
        assert_eq!(bank_at_4000(&c), 5);
        c.write_rom(0x0000, 0x0A);
        c.write_ram(0xA000, 0xAB);
        assert_eq!(c.read_ram(0xA000), 0xFB);
        assert_eq!(c.read_ram(0xA200), 0xFB, "mirrored every 512 bytes");
    }

    #[test]
    fn mbc3_rtc_registers_and_save_footer() {
        let (mut c, h) = Cart::new(&rom(0x10, 6, 3)).unwrap();
        assert!(h.rtc);
        c.write_rom(0x2000, 0x7F);
        assert_eq!(bank_at_4000(&c), 0x7F);
        c.write_rom(0x0000, 0x0A);
        c.write_rom(0x4000, 0x08);
        c.write_ram(0xA000, 30);
        c.advance(rtc::DOTS_PER_SECOND * 5);
        c.write_rom(0x6000, 0);
        c.write_rom(0x6000, 1);
        assert_eq!(c.read_ram(0xA000) & 0x3F, 35);
        let save = c.save_data().unwrap();
        assert_eq!(save.len(), 0x8000 + 48);
        let (mut d, _) = Cart::new(&rom(0x10, 6, 3)).unwrap();
        assert!(d.load_save(&save));
        assert_eq!(d.rtc.as_ref().unwrap().secs, 35);
    }

    #[test]
    fn mbc5_nine_bit_bank_and_bank_zero() {
        let (mut c, _) = Cart::new(&rom(0x1B, 8, 4)).unwrap(); // 8 MiB
        c.write_rom(0x2000, 0x00);
        assert_eq!(bank_at_4000(&c), 0, "MBC5 can map bank 0 at 4000");
        c.write_rom(0x2000, 0x23);
        c.write_rom(0x3000, 0x01);
        assert_eq!(bank_at_4000(&c), 0x123);
        c.write_rom(0x0000, 0x0A);
        c.write_rom(0x4000, 0x0F);
        c.write_ram(0xA000, 0x5A);
        assert_eq!(c.ram[15 * 0x2000], 0x5A);
    }

    #[test]
    fn unsupported_mapper_is_refused() {
        assert_eq!(Cart::new(&rom(0xFE, 1, 0)).err(), Some(LoadError::UnsupportedMapper(MapperKind::HuC3)));
    }

    #[test]
    fn huc1_banks_and_ir_mode() {
        let (mut c, h) = Cart::new(&rom(0xFF, 6, 3)).unwrap();
        assert_eq!(h.mapper, MapperKind::HuC1);
        c.write_rom(0x2000, 0x2A);
        assert_eq!(bank_at_4000(&c), 0x2A);
        // RAM needs no enable on HuC1.
        c.write_rom(0x4000, 2);
        c.write_ram(0xA000, 0x5C);
        assert_eq!(c.read_ram(0xA000), 0x5C);
        assert_eq!(c.ram[2 * 0x2000], 0x5C);
        c.write_rom(0x0000, 0x0E);
        assert_eq!(c.read_ram(0xA000), 0xC0, "IR mode: no light");
        c.write_ram(0xA000, 0x01);
        assert_eq!(c.ram[2 * 0x2000], 0x5C, "IR writes do not touch RAM");
        c.write_rom(0x0000, 0x0A);
        assert_eq!(c.read_ram(0xA000), 0x5C);
    }

    #[test]
    fn mbc7_needs_both_enables_and_latches_the_accelerometer() {
        let (mut c, h) = Cart::new(&rom(0x22, 6, 0)).unwrap();
        assert_eq!((h.mapper, h.ram_bytes), (MapperKind::Mbc7, 256));
        assert_eq!(c.read_ram(0xA020), 0xFF, "disabled");
        c.write_rom(0x0000, 0x0A);
        assert_eq!(c.read_ram(0xA020), 0xFF, "only the first enable");
        c.write_rom(0x4000, 0x40);
        assert_eq!((c.read_ram(0xA020), c.read_ram(0xA030)), (0x00, 0x80), "0x8000 before a latch");
        c.tilt = (0.0, 0.0);
        c.write_ram(0xA000, 0x55);
        c.write_ram(0xA010, 0xAA);
        assert_eq!((c.read_ram(0xA020), c.read_ram(0xA030)), (0xD0, 0x81), "level: 0x81D0");
        // A second latch without erasing changes nothing.
        c.tilt = (1.0, -1.0);
        c.write_ram(0xA010, 0xAA);
        assert_eq!(c.read_ram(0xA020), 0xD0);
        c.write_ram(0xA000, 0x55);
        c.write_ram(0xA010, 0xAA);
        let x = u16::from_le_bytes([c.read_ram(0xA020), c.read_ram(0xA030)]);
        let y = u16::from_le_bytes([c.read_ram(0xA040), c.read_ram(0xA050)]);
        assert_eq!((x, y), (0x81D0 - 0x70, 0x81D0 + 0x70), "tilted right and down");
        assert_eq!((c.read_ram(0xA060), c.read_ram(0xA070), c.read_ram(0xB000)), (0x00, 0xFF, 0xFF));
        c.write_rom(0x2000, 0x45);
        assert_eq!(bank_at_4000(&c), 0x45);
    }

    #[test]
    fn camera_stub_banks_and_capture() {
        let (mut c, h) = Cart::new(&rom(0xFC, 6, 4)).unwrap();
        assert_eq!(h.mapper, MapperKind::PocketCamera);
        c.write_rom(0x0000, 0x0A);
        c.write_rom(0x4000, 0x03);
        c.write_ram(0xA000, 0x77);
        assert_eq!(c.read_ram(0xA000), 0x77);
        c.write_rom(0x4000, 0x00);
        c.write_ram(0xA100, 0x99);
        c.write_rom(0x4000, 0x10);
        c.write_ram(0xA000, 0x07);
        assert_eq!(c.read_ram(0xA000), 0x06, "capture done at once; bits 1-2 kept");
        assert_eq!(c.read_ram(0xA001), 0x00, "the other registers are write-only");
        c.write_rom(0x4000, 0x00);
        assert_eq!(c.read_ram(0xA100), 0x00, "a blank picture");
    }
}
