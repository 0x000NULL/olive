<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/branding/logo/png/olive-lockup-night@2x.png">
  <img src="docs/branding/logo/png/olive-lockup@2x.png" alt="Olive">
</picture>

# Olive

Olive is a Game Boy and Game Boy Color emulator for Windows, macOS and Linux. It's part of Fruit Basket: 15
console emulators and one launcher. No boot ROM needed.

<img src="docs/media/hero.gif" alt="Olive running Link's Awakening DX" width="480">

[![Download the Fruit Basket launcher](https://img.shields.io/badge/download-Fruit%20Basket%20launcher-c0392b)](https://projects.ethanaldrich.net/fruit-basket/launcher/) [![Latest release](https://img.shields.io/github/v/release/0x000NULL/olive?label=release)](https://github.com/0x000NULL/olive/releases/latest) [![GitHub downloads](https://img.shields.io/github/downloads/0x000NULL/olive/total?label=GitHub%20downloads)](https://github.com/0x000NULL/olive/releases) [![License: MIT](https://img.shields.io/github/license/0x000NULL/olive)](LICENSE)

Or download Olive alone: https://projects.ethanaldrich.net/fruit-basket/olive/

Olive is written from scratch in Rust. It's a cycle-accurate Game Boy and Game Boy Color emulator, Fruit Basket
No. 9. It's built from Pan Docs and the public test ROMs. It only plays cartridge images, and it doesn't need or
use a boot ROM.

Where it stands:
- CPU and timing: the Blargg CPU and timing suites pass. The per-instruction trace matches Gameboy Doctor's
  reference logs. Every Mooneye acceptance test for the DMG passes (CPU, timer, interrupts, OAM DMA, PPU,
  post-boot). So do its CGB hardware tests.
- Graphics: a pixel-FIFO renderer matches dmg-acid2 and cgb-acid2 exactly. Game Boy games on a Game Boy Color
  get the boot ROM's compatibility palettes, picked by title.
- Sound: Blargg's DMG and CGB sound suites pass, and there are no audio underruns in play. Most of SameSuite's
  sample-exact tests pass. The rest are listed with their causes in `docs/COMPAT.md`.
- Cartridges:
  - ROM only, MBC1 (and multicarts), MBC2, MBC3 with its clock
  - MBC5 with rumble (the gamepad shakes), HuC1, MBC7 (tilt from the D-pad)
  - the Pocket Camera (without the camera)

  Mooneye's mapper tests pass, and so does rtc3test. Battery saves and the cartridge clock persist, and the
  clock follows the computer's clock.
- The player: a library with All, Game Boy and Color tabs, sorted by each cartridge's header. Game Boy games get
  four shades (Pea soup, Pocket, Backlight, Paper), for one game or for all of them. There are save states,
  picking up where you quit, fast forward, rewind, gamepads and full screen.

The releases (Windows, Linux, macOS) come through the Fruit Basket launcher. `CHANGELOG.md` has the notes.
`QUICKSTART.md` covers running the player. `docs/COMPAT.md` lists every test ROM and game with its result.
`CONTRIBUTING.md` covers building, testing and the project's rules.

## Building

```powershell
cargo build --release --workspace
scripts/fetch-tests.ps1                 # test ROMs into tools/tests (gitignored)
$env:OLIVE_TESTS_DIR = "$PWD\tools\tests"
cargo test --workspace
```

Rust 1.89 or later. Linux builds need the ALSA and udev headers (`libasound2-dev libudev-dev`).

## Running

```powershell
cargo run --release -p olive-frontend                      # the library
cargo run --release -p olive-frontend -- game.gb           # straight into a game (.gb, .gbc or .zip)
cargo run --release -p olive-frontend -- --headless --frames 600 --dump-screen out.png --serial-log out.txt game.gb
```

`--headless` runs without a window, through the same harness as `olive-test`. It exits 0 on a pass, 1 on a
fail and 2 on an error.

## How it's built

Most of this code is written by an AI coding agent. I set the rules it works under and the
documents it can use. I write some of the code myself and review the rest. I test the builds by
hand and decide what ships. `docs/COMPAT.md` lists what was tested.

## Licence

MIT (see `LICENSE`). The Fruit Basket and Olive names, marks and icons are not covered by the MIT
License. See `NOTICE`.
