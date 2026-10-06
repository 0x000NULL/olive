# Olive architecture

The design contract. Change it when the design changes, in the same commit.

## Crates

| Crate | Role | Dependencies |
|---|---|---|
| `olive-core` | the emulator | none (feature `savestate`: serde + bincode 1.x) |
| `olive-test` | harness library + `olive-test` CLI | core, clap, toml, png, zip, xxhash |
| `olive-frontend` | the `olive` player (library, game window with the pause and palette panels, save states, settings) and `--headless` | core, test, basket-ui/app/build v0.5.0, minifb, gilrs, tiny-skia, chrono |
| `olive-ffi` | C ABI for the iOS and Android apps (`fb_gb_*`) | core with `savestate` only |

## Time

- **The master clock counts dots** at 4.194304 MHz (`Bus::dots`).
- **Time moves only inside the CPU's bus calls.** Every memory access, and every internal cycle
  (`CpuBus::idle`), is one M-cycle. `Bus::tick` first advances the rest of the machine to the end
  of that M-cycle, then the access happens.
- **M-cycle length:** 4 dots at normal speed, 2 in CGB double speed.
- **What runs at which rate:**
  - The CPU-clock parts (timer, serial, OAM DMA) step once per M-cycle.
  - The dot-clock parts (PPU, APU, cartridge RTC) advance by the M-cycle's dots.
  - So in double speed the CPU, timer and DMA run twice as fast, and the PPU, APU and RTC don't.
- **No per-frame batching.**
  - Each component tracks its own next event: PPU mode edges inside the line, the TIMA reload
    state, the remaining serial bits, the HDMA block on the H-Blank edge, the next audio sample.
  - `Gb::run_frame` simply runs instructions until the PPU reports V-Blank.
- **The serial clock** is a falling edge of system-counter bit 8 (8192 Hz), or bit 3 with the CGB
  fast clock, so transfers stay aligned with DIV.
- **The APU frame sequencer** clocks on the falling edge of system-counter bit 12 (bit 13 in double
  speed), the "DIV-APU" event. Writing DIV can clock it, as on hardware.

## CPU (`cpu/`)

- **Bus abstraction.** `Cpu::step` runs one instruction, one interrupt dispatch, or one M-cycle of
  HALT/STOP, against `impl CpuBus`. Unit tests use a flat 64 KiB bus.
- **Interrupts are sampled at the end of the opcode fetch**, not before it.
  - A pending interrupt (with IME=1) discards the fetched byte. That fetch is the first of the
    dispatch's 5 M-cycles: the fetch, idle, push PC high, push PC low, idle.
  - The vector is chosen after the high byte is pushed, so a push that writes IE can cancel the
    dispatch, which then jumps to 0x0000.
  - Evidence: Mooneye `rapid_toggle` (a TAC-write overflow taken before the next instruction) and
    `di_timing-GS`.
- **EI** sets IME after the following instruction (`ei_delay`).
- **HALT is a repeated fetch.** Each halted M-cycle reads the opcode after HALT and samples
  interrupts at its end:
  - with IME=1 that fetch starts the dispatch;
  - with IME=0 the fetched opcode runs at once, with no extra wake cycle.
  - Evidence: `halt_ime1_timing2-GS`, `halt_ime0_nointr_timing`.
- **HALT bug:** HALT with IME=0 and an interrupt pending doesn't halt, and the next opcode byte is
  read twice.
- **Illegal opcodes** lock the CPU.
- **`LD B,B`** sets a sticky flag: it's Mooneye's breakpoint.

## Memory map (`bus.rs`)

- **ROM and RAM banks:** the cartridge (`cart/`).
- **VRAM and OAM:** in the PPU, gated by mode (VRAM is unreadable in mode 3, OAM in modes 2-3).
- **WRAM:** 32 KiB, banked by SVBK in CGB mode.
- **OAM DMA:** starts one M-cycle after the FF46 write and copies one byte per M-cycle. OAM reads
  as FF while it runs.
- **HDMA/GDMA:** in CGB mode. General DMA copies every block at once; H-Blank DMA copies one
  16-byte block per mode-0 edge. The CPU stalls 8 M-cycles per block (16 in double speed).
- **CGB-only registers:** with a DMG cartridge on a CGB (compatibility mode) they read FF and
  ignore writes, except the ones the hardware keeps.

## No boot ROM (`boot.rs`)

- **DMG:**
  - Registers AF=01B0 (01 80 with a zero header checksum), BC=0013, DE=00D8, HL=014D.
  - The system counter starts at 0xABC8 (Mooneye `boot_div-dmgABCmgb`, `boot_sclk_align`).
  - The PPU is inside line 153 with LY already 0 (STAT reads 0x85).
  - The I/O values are the documented post-boot values.
  - The logo tiles and map are in VRAM, as the boot ROM leaves them.
- **CGB:**
  - Registers AF=1180, BC=0000, DE=FF56, HL=000D. KEY0 = 0x80.
  - The BG palettes are white.
- **DMG game on a CGB:**
  - Registers AF=1180, with B = the title-byte sum for Nintendo-licensed carts.
  - KEY0 = 0x04.
  - The compatibility palettes come from `compat_palettes.rs`: a generated table of the
    documented assignments (TCRF "Assigned Palette Configurations").
    - Nintendo-licensed titles are matched by title checksum, and by the fourth title letter
      where the checksum is ambiguous; everything else gets the default set.
    - The chosen set is written to BG palette 0 and OBJ palettes 0 and 1.
    - OPRI = 1; BCPS/OCPS are left at 0x88/0x90.
  - The system counter starts at 0x2674 (Mooneye misc/boot_div-cgbABCDE).
  - In compatibility mode VBK, BCPS and OCPS stay readable, and KEY1, SVBK, BCPD/OCPD, OPRI and
    FF74 are unmapped (Mooneye misc/boot_hwio-C, unused_hwio-C).

## Picture

- **Pixel format:** `Gb::framebuffer()` is 160x144 `u16`.
  - On a DMG, each pixel is a shade 0-3 after BGP/OBP mapping. The front end owns the four
    colours (the palette picker), as the iOS ABI's `fb_gb_set_dmg_palette` does.
  - On a CGB, each pixel is a BGR555 colour.
  - `Gb::color_output()` says which.
- **Renderer: a pixel FIFO** (`ppu/render.rs`), stepped one dot at a time through mode 3. The
  mode-3 length comes out of the model, not a formula.
  - **Fetcher:** 2-dot steps (tile, low, high), then it retries the push each dot until the BG
    FIFO is empty.
  - **Line start:** the first fetch of a line is done twice, giving 172 dots for a plain line.
    SCX & 7 pixels are dropped at the start.
  - **Window:** clears the BG FIFO and restarts the fetcher on the window map (6 dots).
  - **Objects:** an object at the current X waits for the BG fetcher to finish its fetch, then
    takes 6 dots (the 6-11 dot penalty).
  - **Mixing:** objects merge into an 8-pixel object FIFO. On a DMG the first-fetched object
    keeps the pixel; in CGB mode the lower OAM index wins.
  - **Mid-line writes:** registers are read when used, so writes during the line show where they
    land.
  - **OAM scan:** at the end of mode 2, up to 10 objects in OAM order.

## Sound (`apu/`)

- **Channels** (`channels.rs`). The structure follows Strawberry's PSG, retimed to the 4.194304
  MHz dot clock. Frequency timers in dots: square `(2048-f)*4`, wave `(2048-f)*2`, noise
  `divisor << shift`.
  - Square: the trigger keeps the timer's low 2 bits.
  - Wave: the first sample comes 6 dots after a trigger.
  - Noise: an XNOR LFSR, 15 or 7 bits; shifts 14 and 15 stop it.
- **Frame sequencer:** the DIV-APU event clocks it. Length on even steps, sweep on 2 and 6,
  envelope on 7.
- **Edge cases modelled:**
  - the extra length clock when length is enabled before a non-length step
  - the sweep negate quirk and its overflow checks
  - DAC-off disabling the channel
  - DMG power-off keeping the length counters, which stay writable
  - wave RAM seen through the playing channel: on a DMG only in the same M-cycle as its read
  - the DMG wave-trigger corruption
- **Output.**
  - Each DAC maps 0-15 to an analog level (0 when off). NR51 pans and NR50 scales.
  - The hardware's high-pass filter: a capacitor with Pan Docs' charge factor (DMG 0.999958,
    CGB 0.998943 per clock).
  - A box filter down to 48 kHz stereo i16, exactly 48000 samples per emulated second.
  - The front end paces itself on the audio clock (±2%) rather than dropping samples.

## Cartridges (`cart/`)

- **Mappers:** ROM only, MBC1 (and MBC1M multicart, detected by a second logo at 0x40104), MBC2,
  MBC3 with RTC, MBC5 with rumble, HuC1 (IR reads "no light"), MBC7 (accelerometer through
  `Gb::set_tilt`, 93LC56 EEPROM) and the Pocket Camera as a stub (blank captures). HuC3, MBC6,
  MMM01 and TAMA5 are refused as unsupported.
- **Rumble:** the MBC5 motor bit sets `Cart::rumble_on` and latches `rumble_seen`, so a pulse
  inside a frame counts. `Gb::take_rumble` returns and clears it once per frame; the latch is not
  part of a save state.
- **Battery save:** the external RAM, then for MBC3 clock carts the 48-byte footer VBA-M and BGB
  use:
  - current s m h dl dh
  - latched s m h dl dh
  - each of those as u32 LE, then the Unix time as u64 LE
  - the 44-byte form is read too
  - The same bytes are what the iOS ABI's `sram_read` returns.
- **The clock** counts emulated time. `Gb::set_host_time(now)` adds the host time that passed
  since the save was written ("the cartridge clock follows the device").

## Front end (`olive-frontend`)

- **Shared crates:** basket-ui / basket-app / basket-build at fruit-basket v0.5.0. Olive supplies
  the `Machine` and `GbPlatform` glue (`glue.rs`), slot magic `GBCL`, app dir `olive`, resume in
  slot 9.
- **Library tabs:** `GbPlatform::probe_system` tags each ROM `gb` or `gbc` (the header's CGB
  flag); basket-app keeps the tags in `systems.toml` beside the index. The tabs are
  `Library::entries_in(None | Some("gb") | Some("gbc"))` and labels read `Library::system_of`.
  The save id holds only the save kind (`battery`, `clock`, `none`); v0.2.0's `+color` suffix is
  still read for entries not yet re-tagged.
- **Rumble:** the session takes `Gb::take_rumble` after each real frame (run-ahead frames are
  discarded) and the main loop passes `App::take_rumble` to `Gamepads::set_rumble` (1.0 or 0.0,
  0.0 when the Rumble setting is off). No call while paused: basket-app stops the motors 250 ms
  after the last one.
- **Tilt:** MBC7 carts take their tilt from the D-pad, eased 0.1 per frame.

## Save states (`state.rs`)

- **Layout:** `GBCS`, version (u32, currently 2), ROM CRC32 (u32), body CRC32 (u32), then
  bincode 1.x of `{cpu, bus}`. Trailing bytes are refused, and a layout-fingerprint test fails on
  any change that needs a version bump.
- **Not saved:** the ROM, the frame buffer, pending audio and the serial log.
- **Refused, not migrated:** another game, another version or a bad body CRC.
- **Compatibility.** A version bump breaks iOS and Android save states: plan it with the
  mobile apps first.

## Test harness

- **Manifests:** `tests/golden.toml` (test ROMs, `OLIVE_TESTS_DIR`) and `tests/compat.toml`
  (games, `OLIVE_ROMS`). `cargo test` (`olive-test/tests/roms.rs`) requires every entry to pass,
  apart from `skip` / `known_fail`.
- **Checks:** blargg serial ("Passed"/"Failed"), blargg memory ($A000 protocol), Mooneye (`LD B,B`
  then Fibonacci registers), reference image (pixel-exact), frame hash.
- **COMPAT table:** `olive-test suite --write-compat` regenerates it between the markers in
  `docs/COMPAT.md`.
- **Traces:** `--trace` writes Gameboy Doctor lines, with LY stubbed to 0x90 as its truth logs
  assume.
