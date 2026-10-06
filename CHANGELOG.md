# Changelog

## v0.3.0 — 2026-10-05

Rumble, and library tabs from the cartridge.

- Rumble: Pokémon Pinball and other rumble cartridges shake the gamepad while the game runs its
  motor. It stops by itself when the game is paused or closed. Settings → Screen & sound has a
  Rumble switch, greyed out when no connected gamepad has motors.
- The library's Game Boy and Color tabs now come from each cartridge's header, kept beside the
  library index. The first start after updating reads every game once more in the background,
  sorting each onto its tab as it goes (All shows everything meanwhile).
- Built on fruit-basket v0.5.0.

## v0.2.0 — 2026-10-05

Accuracy and more cartridges.

- Picture timing matches the hardware tests: every Mooneye PPU test now passes (7 of 12 before),
  including mid-line object timing, the LCD-on line and the LY=LYC flag.
- Sound: more of SameSuite's sample-exact tests pass (square-channel timing, the DIV-APU skip).
- `EI` followed by `HALT` with an interrupt waiting now behaves as on hardware.
- New cartridge types: HuC1, MBC7 (tilt sensor and EEPROM saves) and the Pocket Camera (no
  camera: captures come out blank). Tilt games tilt with the D-pad, easing in and out.
- Every game in the test library has a compatibility entry, played by script, including the
  dual-mode carts in Game Boy mode.
- Save states from v0.1.0 can't be loaded (the state format changed). A game that would have
  resumed from one starts fresh and says so; battery saves (`.sav`, including the cartridge
  clock) carry over unchanged.

## v0.1.0 — 2026-10-05

The first release: a Game Boy and Game Boy Color emulator, with no boot ROM needed.

- Plays Game Boy and Game Boy Color games (`.gb`, `.gbc`, or a `.zip` holding one), with battery
  saves and the MBC3 cartridge clock, which follows the computer's clock.
- Four shades for Game Boy games: Pea soup, Pocket, Backlight and Paper. Pick them for one game
  or for all. Color games keep their own colours.
- A library with All, Game Boy and Color tabs. Save states, with picking up where you quit, fast
  forward, rewind, gamepads, and full screen.
- Passes the Blargg CPU, timing and sound suites, Mooneye's CPU, timer, interrupt and mapper
  tests, dmg-acid2 and cgb-acid2, and rtc3test. `docs/COMPAT.md` lists every result.
- Launcher flags: `--slot N`, `--no-resume`, `--fullscreen`, `--exit-on-quit`.

## Development history (M0-M7)

- M0: the workspace (`olive-core`, `olive-test`, `olive-frontend`, `olive-ffi`), ROM loading
  (`.gb`/`.gbc`/`.zip`), header parsing, mapper selection (ROM only, MBC1/MBC1M, MBC2, MBC3 +
  RTC, MBC5 + rumble), the documented post-boot state for DMG and CGB (no boot ROM), and the
  headless runner `olive --headless --frames N --dump-screen out.png --serial-log out.txt`.
- M1: blargg cpu_instrs (all 11), instr_timing, mem_timing and mem_timing-2 pass. The
  per-instruction trace (`--trace`, Gameboy Doctor format) equals the doctor's truth logs for
  every cpu_instrs single.
- M2: Mooneye acceptance timer/*, interrupts/* and the EI/DI/HALT tests pass, as do the
  CPU-timing, OAM DMA, post-boot (DMG ABC) and most PPU interrupt tests. Interrupts are sampled
  at the end of the opcode fetch, HALT is a repeated fetch, the serial clock follows the system
  counter, and the post-boot system counter is 0xABC8.
- M3: a pixel-FIFO mode 3. dmg-acid2 matches its reference; 7 of 12 Mooneye PPU tests pass
  (the other 5 are documented); Tetris and Super Mario Land play through input scripts with
  pinned frame hashes.
- `olive-ffi`: the C ABI for the Fruit Basket iOS app (fruit-basket-ios `docs/CORE-ABI.md` v1.1,
  `fb_gb_*`), an rlib on olive-core alone. It has all of v1.0, plus `abi_minor`, `display`,
  `frame_size`, `set_rtc`, `set_dmg_palette` and `is_color`.
  - RGBA8888 frames: DMG games through four shades (Pea soup by default), Color games from
    BGR555.
  - 48 kHz audio in a 200 ms ring.
  - GBCS save states, and battery RAM with the MBC3 clock footer.
  - NULL- and panic-safe. Builds for `aarch64-apple-ios` and `aarch64-apple-ios-sim`.
- M5 (core): the APU. blargg dmg_sound and cgb_sound pass (all 12 each). The four channels,
  frame sequencer, power and wave-RAM rules, and the high-pass-filtered 48 kHz output are in.
  Pokémon Red and Link's Awakening produce their music at the exact sample rate, unclipped.
- M6: every Mooneye MBC1/MBC2/MBC5 test passes, rtc3test (basic, range, sub-second) passes, and
  RTC registers read their unused bits as 0. Pokémon Red's save persists through a `.sav`.
  Pokémon Crystal's save and clock survive a restart, and the clock follows the host's time
  while the game is off.
- M7: Game Boy Color. cgb-acid2 matches its reference. A DMG game on a CGB gets the boot ROM's
  compatibility palettes (by title checksum, from the documented table) and the compatibility-mode
  register state, so dmg-acid2 matches its CGB reference. Starting an H-Blank DMA with the LCD off
  copies a block at once, and cancelling keeps the written length (SameSuite's DMA tests pass).
  Link's Awakening DX, Wario Land 3 and Pokémon Crystal play.
- M4: the windowed player, built on fruit-basket v0.4.0 and laid out as in the Olive mocks.
  - Screens: the library with All / Game Boy / Color tabs, the game window, the pause side
    panel, and the palette screen with a live preview (Pea soup, Pocket, Backlight, Paper; this
    game or every Game Boy game).
  - Save states, with the resume point in slot 9, and settings.
  - Gamepads, rewind, full screen.
  - The launcher flags: `--slot`, `--no-resume`, `--fullscreen`, `--exit-on-quit`.
  - Audio-clocked pacing gives 0 underruns in Pokémon Red and Link's Awakening.
