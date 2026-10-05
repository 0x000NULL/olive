//! The cartridge header at 0x0100-0x014F (Pan Docs "The Cartridge Header").

#[cfg(feature = "savestate")]
use serde::{Deserialize, Serialize};

/// The Nintendo logo at 0x0104-0x0133.
pub const NINTENDO_LOGO: [u8; 48] = [
    0xCE, 0xED, 0x66, 0x66, 0xCC, 0x0D, 0x00, 0x0B, 0x03, 0x73, 0x00, 0x83, 0x00, 0x0C, 0x00, 0x0D, 0x00, 0x08, 0x11, 0x1F, 0x88, 0x89,
    0x00, 0x0E, 0xDC, 0xCC, 0x6E, 0xE6, 0xDD, 0xDD, 0xD9, 0x99, 0xBB, 0xBB, 0x67, 0x63, 0x6E, 0x0E, 0xEC, 0xCC, 0xDD, 0xDC, 0x99, 0x9F,
    0xBB, 0xB9, 0x33, 0x3E,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "savestate", derive(Serialize, Deserialize))]
pub enum MapperKind {
    RomOnly,
    Mbc1,
    /// MBC1 multicart ("MBC1M"): the bank-2 register sits at bit 4 instead of bit 5.
    Mbc1Multi,
    Mbc2,
    Mbc3,
    Mbc5,
    Mbc6,
    Mbc7,
    Mmm01,
    HuC1,
    HuC3,
    PocketCamera,
    Tama5,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "savestate", derive(Serialize, Deserialize))]
pub enum CgbFlag {
    /// 0x0143 bit 7 clear: a Game Boy (DMG) game.
    #[default]
    DmgOnly,
    /// 0x80: works on both, with Color features on a CGB.
    Enhanced,
    /// 0xC0: Game Boy Color only.
    CgbOnly,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    /// Up to 16 bytes from 0x0134 (11 when the CGB flag or manufacturer code use the tail),
    /// trimmed of NULs, as Latin-1.
    pub title: String,
    /// The raw 16 title bytes 0x0134-0x0143 (the CGB compatibility palettes hash these).
    pub title_bytes: [u8; 16],
    pub manufacturer: Option<String>,
    pub cgb: CgbFlag,
    pub sgb: bool,
    pub cart_type: u8,
    pub mapper: MapperKind,
    pub battery: bool,
    pub rtc: bool,
    pub rumble: bool,
    pub rom_banks: usize,
    pub ram_bytes: usize,
    pub old_licensee: u8,
    pub new_licensee: [u8; 2],
    pub version: u8,
    pub header_checksum: u8,
    pub header_checksum_ok: bool,
    pub logo_ok: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeaderError {
    TooSmall(usize),
    UnknownCartType(u8),
}

impl std::fmt::Display for HeaderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HeaderError::TooSmall(n) => write!(f, "ROM is {n} bytes; a Game Boy ROM is at least 32 KiB"),
            HeaderError::UnknownCartType(t) => write!(f, "unknown cartridge type ${t:02X}"),
        }
    }
}

impl std::error::Error for HeaderError {}

/// Header checksum over 0x0134-0x014C, as the boot ROM computes it.
pub fn header_checksum(rom: &[u8]) -> u8 {
    rom[0x134..=0x14C].iter().fold(0u8, |x, &b| x.wrapping_sub(b).wrapping_sub(1))
}

impl Header {
    pub fn parse(rom: &[u8]) -> Result<Header, HeaderError> {
        if rom.len() < 0x150 {
            return Err(HeaderError::TooSmall(rom.len()));
        }
        let cgb = match rom[0x143] {
            0xC0 => CgbFlag::CgbOnly,
            b if b & 0x80 != 0 => CgbFlag::Enhanced,
            _ => CgbFlag::DmgOnly,
        };
        let mut title_bytes = [0u8; 16];
        title_bytes.copy_from_slice(&rom[0x134..0x144]);
        // CGB-era headers use 0x013F-0x0142 for a manufacturer code and 0x0143 for the flag.
        let manufacturer = if cgb != CgbFlag::DmgOnly && rom[0x13F..0x143].iter().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()) {
            Some(rom[0x13F..0x143].iter().map(|&b| b as char).collect())
        } else {
            None
        };
        let title_end = if cgb != CgbFlag::DmgOnly { if manufacturer.is_some() { 11 } else { 15 } } else { 16 };
        let title: String = title_bytes[..title_end].iter().take_while(|&&b| b != 0).map(|&b| b as char).collect::<String>().trim().to_string();

        let cart_type = rom[0x147];
        use MapperKind::*;
        let (mapper, battery, rtc, rumble) = match cart_type {
            0x00 | 0x08 => (RomOnly, false, false, false),
            0x09 => (RomOnly, true, false, false),
            0x01 | 0x02 => (Mbc1, false, false, false),
            0x03 => (Mbc1, true, false, false),
            0x05 => (Mbc2, false, false, false),
            0x06 => (Mbc2, true, false, false),
            0x0B | 0x0C => (Mmm01, false, false, false),
            0x0D => (Mmm01, true, false, false),
            0x0F => (Mbc3, true, true, false),
            0x10 => (Mbc3, true, true, false),
            0x11 | 0x12 => (Mbc3, false, false, false),
            0x13 => (Mbc3, true, false, false),
            0x19 | 0x1A => (Mbc5, false, false, false),
            0x1B => (Mbc5, true, false, false),
            0x1C | 0x1D => (Mbc5, false, false, true),
            0x1E => (Mbc5, true, false, true),
            0x20 => (Mbc6, true, false, false),
            0x22 => (Mbc7, true, false, false),
            0xFC => (PocketCamera, true, false, false),
            0xFD => (Tama5, true, true, false),
            0xFE => (HuC3, true, true, false),
            0xFF => (HuC1, true, false, false),
            t => return Err(HeaderError::UnknownCartType(t)),
        };
        let rom_banks = match rom[0x148] {
            n @ 0..=8 => 2usize << n,
            0x52 => 72,
            0x53 => 80,
            0x54 => 96,
            _ => (rom.len() / 0x4000).max(2),
        };
        let ram_bytes = match mapper {
            Mbc2 => 512,
            // MBC7's EEPROM is not mapped RAM; it is sized by the mapper.
            Mbc7 => 256,
            _ => match rom[0x149] {
                0x02 => 0x2000,
                0x03 => 0x8000,
                0x04 => 0x20000,
                0x05 => 0x10000,
                // 0x01 is listed as "unused" (2 KiB on some homebrew); treat it as 2 KiB.
                0x01 => 0x800,
                _ => 0,
            },
        };
        let mut mapper = mapper;
        if mapper == Mbc1 && is_mbc1_multicart(rom) {
            mapper = Mbc1Multi;
        }
        let header_checksum = rom[0x14D];
        Ok(Header {
            title,
            title_bytes,
            manufacturer,
            cgb,
            sgb: rom[0x146] == 0x03,
            cart_type,
            mapper,
            battery,
            rtc,
            rumble,
            rom_banks,
            ram_bytes,
            old_licensee: rom[0x14B],
            new_licensee: [rom[0x144], rom[0x145]],
            version: rom[0x14C],
            header_checksum,
            header_checksum_ok: self::header_checksum(rom) == header_checksum,
            logo_ok: rom[0x104..0x134] == NINTENDO_LOGO,
        })
    }

    /// Nintendo's licensee check used by the CGB boot ROM's compatibility palettes:
    /// old licensee 0x01, or 0x33 with new licensee "01".
    pub fn is_nintendo(&self) -> bool {
        self.old_licensee == 0x01 || (self.old_licensee == 0x33 && self.new_licensee == *b"01")
    }

    /// Sum of the 16 title bytes (the CGB compatibility-palette hash).
    pub fn title_hash(&self) -> u8 {
        self.title_bytes.iter().fold(0u8, |a, &b| a.wrapping_add(b))
    }
}

/// MBC1 multicarts are 8 Mbit (1 MiB) boards wired so each 256 KiB game has its own header:
/// the Nintendo logo appears again at the start of bank 0x10 (offset 0x40104).
fn is_mbc1_multicart(rom: &[u8]) -> bool {
    rom.len() == 0x10_0000 && rom.get(0x40104..0x40134).is_some_and(|l| l == NINTENDO_LOGO)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rom_with(cart_type: u8, rom_size: u8, ram_size: u8, cgb: u8) -> Vec<u8> {
        let mut r = vec![0u8; 0x8000 << rom_size];
        r[0x104..0x134].copy_from_slice(&NINTENDO_LOGO);
        r[0x134..0x13D].copy_from_slice(b"TESTTITLE");
        r[0x143] = cgb;
        r[0x147] = cart_type;
        r[0x148] = rom_size;
        r[0x149] = ram_size;
        r[0x14D] = header_checksum(&r);
        r
    }

    #[test]
    fn parses_types_sizes_and_checksum() {
        let h = Header::parse(&rom_with(0x13, 5, 3, 0x80)).unwrap();
        assert_eq!(h.mapper, MapperKind::Mbc3);
        assert!(h.battery && !h.rtc);
        assert_eq!(h.rom_banks, 64);
        assert_eq!(h.ram_bytes, 0x8000);
        assert_eq!(h.cgb, CgbFlag::Enhanced);
        assert!(h.header_checksum_ok && h.logo_ok);
        assert_eq!(h.title, "TESTTITLE");

        let h = Header::parse(&rom_with(0x10, 1, 0, 0)).unwrap();
        assert!(h.rtc && h.battery);
        let h = Header::parse(&rom_with(0x06, 0, 0, 0xC0)).unwrap();
        assert_eq!((h.mapper, h.ram_bytes, h.cgb), (MapperKind::Mbc2, 512, CgbFlag::CgbOnly));
        let h = Header::parse(&rom_with(0x1E, 2, 4, 0)).unwrap();
        assert!(h.rumble && h.battery);
        assert_eq!(h.ram_bytes, 0x20000);
    }

    #[test]
    fn rejects_short_and_unknown() {
        assert_eq!(Header::parse(&[0; 0x100]), Err(HeaderError::TooSmall(0x100)));
        assert_eq!(Header::parse(&rom_with(0x42, 0, 0, 0)), Err(HeaderError::UnknownCartType(0x42)));
    }

    #[test]
    fn detects_mbc1_multicart() {
        let mut r = rom_with(0x01, 5, 0, 0);
        assert_eq!(Header::parse(&r).unwrap().mapper, MapperKind::Mbc1);
        r[0x40104..0x40134].copy_from_slice(&NINTENDO_LOGO);
        assert_eq!(Header::parse(&r).unwrap().mapper, MapperKind::Mbc1Multi);
    }
}
