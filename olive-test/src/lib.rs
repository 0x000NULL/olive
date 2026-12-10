//! Headless harness API shared by the `olive-test` binary, the `cargo test` driver and the
//! frontend's `--headless` mode.

pub mod checks;
pub mod compat;
pub mod golden;
pub mod input_script;

use anyhow::{anyhow, Context, Result};
use olive_core::{Gb, Model, Options, SCREEN_H, SCREEN_W};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

/// ROM extensions the harness and the frontend open.
pub const ROM_EXTS: [&str; 3] = ["gb", "gbc", "sgb"];

fn is_rom_name(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    ROM_EXTS.iter().any(|e| n.ends_with(&format!(".{e}")))
}

/// Load a ROM from a `.gb`/`.gbc` file or the first ROM entry of a `.zip`.
pub fn load_rom(path: &Path) -> Result<Vec<u8>> {
    let bytes = fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip")) || bytes.starts_with(b"PK\x03\x04") {
        let cursor = std::io::Cursor::new(bytes);
        let mut archive = zip::ZipArchive::new(cursor).context("opening zip")?;
        let idx = (0..archive.len())
            .find(|&i| archive.by_index(i).map(|f| f.name().is_ok_and(|n| is_rom_name(&n))).unwrap_or(false))
            .ok_or_else(|| anyhow!("no .gb/.gbc entry in {}", path.display()))?;
        let mut f = archive.by_index(idx)?;
        let mut out = Vec::with_capacity(f.size() as usize);
        f.read_to_end(&mut out)?;
        return Ok(out);
    }
    Ok(bytes)
}

/// `<rom>.sav` beside the ROM.
pub fn save_path_for(rom: &Path) -> PathBuf {
    rom.with_extension("sav")
}

pub fn parse_model(s: &str) -> Result<Model> {
    match s.to_ascii_lowercase().as_str() {
        "dmg" => Ok(Model::Dmg),
        "cgb" => Ok(Model::Cgb),
        _ => Err(anyhow!("unknown model {s:?} (dmg|cgb)")),
    }
}

pub fn build_gb(rom_path: &Path, model: Option<Model>) -> Result<Gb> {
    let rom = load_rom(rom_path)?;
    Gb::new(&rom, Options { model }).map_err(|e| anyhow!("{e}"))
}

/// xxh3-64 of the frame buffer as little-endian u16s.
pub fn fb_hash(fb: &[u16]) -> u64 {
    let mut bytes = Vec::with_capacity(fb.len() * 2);
    for &p in fb {
        bytes.extend_from_slice(&p.to_le_bytes());
    }
    xxhash_rust::xxh3::xxh3_64(&bytes)
}

/// The harness's fixed DMG shades (the dmg-acid2 reference greys).
pub const HARNESS_SHADES: [[u8; 3]; 4] = [[0xFF; 3], [0xAA; 3], [0x55; 3], [0x00; 3]];

/// BGR555 to RGB888 by bit replication (no colour correction), as the cgb-acid2 reference.
pub fn rgb555(c: u16) -> [u8; 3] {
    let e = |v: u16| -> u8 {
        let v = (v & 0x1F) as u8;
        v << 3 | v >> 2
    };
    [e(c), e(c >> 5), e(c >> 10)]
}

/// The picture as RGB888: harness greys for DMG shades, plain expansion for colours.
pub fn picture_rgb(gb: &Gb) -> Vec<u8> {
    let color = gb.color_output();
    let mut out = Vec::with_capacity(SCREEN_W * SCREEN_H * 3);
    for &p in gb.framebuffer() {
        out.extend_from_slice(&if color { rgb555(p) } else { HARNESS_SHADES[(p & 3) as usize] });
    }
    out
}

pub fn write_png(path: &Path, gb: &Gb) -> Result<()> {
    write_rgb_png(path, &picture_rgb(gb))
}

pub fn write_rgb_png(path: &Path, rgb: &[u8]) -> Result<()> {
    let file = fs::File::create(path).with_context(|| format!("creating {}", path.display()))?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), SCREEN_W as u32, SCREEN_H as u32);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header()?;
    w.write_image_data(rgb)?;
    Ok(())
}

/// Read a 160x144 PNG as RGB888.
pub fn read_png_rgb(path: &Path) -> Result<Vec<u8>> {
    let mut dec = png::Decoder::new(std::io::BufReader::new(fs::File::open(path).with_context(|| format!("opening {}", path.display()))?));
    // Palette, low-bit-depth greyscale and 16-bit images all come out as 8-bit samples.
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = dec.read_info()?;
    let mut buf = vec![0; reader.output_buffer_size().ok_or_else(|| anyhow!("png too large"))?];
    let info = reader.next_frame(&mut buf)?;
    if (info.width, info.height) != (SCREEN_W as u32, SCREEN_H as u32) {
        return Err(anyhow!("{} is {}x{}, not 160x144", path.display(), info.width, info.height));
    }
    let px = (info.width * info.height) as usize;
    let data = &buf[..info.buffer_size()];
    let out = match (info.color_type, info.bit_depth) {
        (png::ColorType::Rgb, png::BitDepth::Eight) => data.to_vec(),
        (png::ColorType::Rgba, png::BitDepth::Eight) => data.chunks(4).flat_map(|c| [c[0], c[1], c[2]]).collect(),
        (png::ColorType::Grayscale, png::BitDepth::Eight) => data.iter().flat_map(|&g| [g, g, g]).collect(),
        (png::ColorType::GrayscaleAlpha, png::BitDepth::Eight) => data.chunks(2).flat_map(|c| [c[0], c[0], c[0]]).collect(),
        (t, d) => return Err(anyhow!("{}: unsupported PNG format {t:?}/{d:?}", path.display())),
    };
    if out.len() != px * 3 {
        return Err(anyhow!("{}: unexpected PNG size", path.display()));
    }
    Ok(out)
}

/// Write 16-bit stereo PCM as a WAV file.
pub fn write_wav(path: &Path, samples: &[[i16; 2]], rate: u32) -> Result<()> {
    let data_len = (samples.len() * 4) as u32;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 4).to_le_bytes());
    out.extend_from_slice(&4u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        out.extend_from_slice(&s[0].to_le_bytes());
        out.extend_from_slice(&s[1].to_le_bytes());
    }
    fs::write(path, out)?;
    Ok(())
}

/// CPU state for the harness output.
pub fn cpu_state_line(gb: &Gb) -> String {
    let c = &gb.cpu;
    format!(
        "pc={:04X} af={:04X} bc={:04X} de={:04X} hl={:04X} sp={:04X} ime={} {:?} instrs={} ly={} frame={}",
        c.pc,
        c.af(),
        c.bc(),
        c.de(),
        c.hl(),
        c.sp,
        c.ime as u8,
        c.state,
        c.instrs,
        gb.bus.ppu.ly,
        gb.frame_count()
    )
}

/// Directory holding the test ROMs, from `OLIVE_TESTS_DIR`.
pub fn tests_dir() -> Option<PathBuf> {
    std::env::var_os("OLIVE_TESTS_DIR").filter(|p| !p.is_empty()).map(PathBuf::from)
}

/// Directory holding commercial dumps (`gb/`, `gbc/`), from `OLIVE_ROMS`.
pub fn roms_dir() -> Option<PathBuf> {
    std::env::var_os("OLIVE_ROMS").filter(|p| !p.is_empty()).map(PathBuf::from)
}

/// `OLIVE_TESTS_REQUIRED=1` turns "test ROMs missing" skips into failures (CI sets it).
pub fn tests_required() -> bool {
    std::env::var_os("OLIVE_TESTS_REQUIRED").is_some_and(|v| v == "1")
}

/// Repository root (the directory holding the workspace `Cargo.toml`).
pub fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}
