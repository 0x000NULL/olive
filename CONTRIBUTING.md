# Contributing to Olive

Olive is Fruit Basket No. 9: a from-scratch, cycle-accurate Game Boy (DMG) and Game Boy Color
(CGB) emulator in Rust. Its siblings are Strawberry (GBA), Crabapple (NES, the template this
repository mirrors), Mulberry (SNES), Pomegranate and Grenadine (PS2). `docs/ARCHITECTURE.md` is
the design contract and `docs/COMPAT.md` lists every test ROM and title with its result.

## Ground rules

- **Pan Docs is the spec. Clean room.** Use Pan Docs, gbdev.io, the Game Boy Complete Technical
  Reference and the test ROM sources. Never copy code from SameBoy, Gambatte, mGBA or other
  emulators (reading their docs or issue trackers for hardware behaviour is fine). A contribution
  derived from another emulator's code cannot be accepted.
- **No boot ROM.** The machine starts from the documented post-boot state (`olive-core/src/boot.rs`),
  separately for DMG and CGB. Never embed or require a boot ROM dump.
- **Cartridges only:** `.gb`, `.gbc`, or a `.zip` holding one.
- **Gates are gates.** A milestone is done only when its gate passes headless under `cargo test`.
  Never weaken, skip or special-case a test to pass it. Goldens in `tests/golden.toml` and
  `tests/compat.toml` are pinned only after reviewing the `--png`.
- **No per-game hacks** unless a hardware explanation is impossible; any hack is flagged in
  COMPAT.md.
- **ROMs are never committed.** `tools/` is gitignored, as are `*.gb *.gbc *.zip *.sav`. Paths come
  from env: `OLIVE_TESTS_DIR` (test ROMs, `scripts/fetch-tests.ps1`) and `OLIVE_ROMS` (your own
  cartridge dumps under `gb/` and `gbc/`). See `.env.example`.
- **Branding.** Read `docs/branding/README.txt` and `docs/mocks/README.md` before any UI, README,
  icon, window title or about screen, and apply them exactly. The mark never appears over a game.
  The names and marks are not MIT-licensed (see `NOTICE`).
- **Commits** are signed. Never commit a regression in the test suite: revert or fix first. Run `scripts/gate.ps1` before committing.

## Layout

```
olive-core/      the emulator, zero dependencies (feature `savestate` = serde + bincode 1.x)
  src/cpu/       SM83: mod.rs (step, interrupts, HALT/STOP), ops.rs (opcode table), tests.rs
  src/bus.rs     memory map, OAM DMA, HDMA, KEY1, the per-M-cycle clock
  src/timer.rs   DIV/TIMA falling-edge model with the reload-delay states
  src/ppu/       modes and STAT (mod.rs), the renderer (render.rs)
  src/apu/       four channels, frame sequencer, mixer
  src/cart/      header.rs, mappers (mod.rs), rtc.rs (MBC3 clock + save footer)
  src/boot.rs    post-boot state (no boot ROM)
  src/state.rs   save states: GBCS magic, version, ROM CRC32, body CRC32, bincode
olive-test/      the harness: manifests (golden.rs), checks (blargg serial/memory, Mooneye
                 Fibonacci, reference image, hash), the COMPAT table writer, the olive-test CLI
olive-frontend/  the `olive` binary: windowed player and --headless / --bench
olive-ffi/       C ABI for the iOS and Android apps, fb_gb_* per CORE-ABI v1.1
tests/           golden.toml (test ROMs), compat.toml (games under OLIVE_ROMS)
scripts/         fetch-tests.ps1/.sh, gate.ps1
```

## Commands

```powershell
scripts/fetch-tests.ps1                         # test ROMs into tools/tests
$env:OLIVE_TESTS_DIR = "$PWD\tools\tests"
$env:OLIVE_ROMS = "C:\path\to\your\gb\carts"    # your own dumps (gb/, gbc/), optional
scripts/gate.ps1                                # the gate: tests (ROMs required), clippy, iOS builds
cargo run --release -p olive-test -- run ROM --frames 3000 --check blargg|mooneye|image --png out.png
cargo run --release -p olive-test -- run ROM --trace out.log    # Gameboy Doctor trace (LY = 0x90)
cargo run --release -p olive-test -- suite --write-compat       # regenerate the COMPAT.md table
cargo run --release -p olive-frontend -- --headless --frames 600 --dump-screen out.png --serial-log out.txt ROM
```

On Linux and macOS, `sh scripts/fetch-tests.sh` does what `fetch-tests.ps1` does (it also builds
SameSuite with a downloaded rgbds). Harness exit codes: 0 pass, 1 fail, 2 error.
`OLIVE_TESTS_REQUIRED=1` turns the "OLIVE_TESTS_DIR unset" skip into a failure (the gate and CI
set it). Run the gate as `powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts/gate.ps1`
if your shell's policy blocks scripts.

## Shared UI crates

`basket-ui`, `basket-app` and `basket-build` come from the fruit-basket repository, pinned at tag
v0.5.0. Do not edit them from here; for local development use a `[patch]` to a fruit-basket
checkout. Olive supplies the `Screen` (160x144), the colour table, button names, the glue
`Machine` and `Platform`, the brand, fps, slot magic `GBCL` and app dir `olive`. The resume state
is slot 9 (`<rom>.s9.state`), outside the eight slots `--slot` accepts. The fruit-basket
repository's `docs/` (ECOSYSTEM, LAUNCHER-CONTRACT, RELEASING, DEPS; rust-version 1.89) apply:
read them before a re-pin, a release or a new launcher flag.

## Mobile core (olive-ffi)

`fb_gb_*` per the fruit-basket-ios repository's `docs/CORE-ABI.md` (v1.0 plus the v1.1 Olive
extras). FbStatus, FbInfo, FbDisplay and FbDisplayFlags must stay byte-identical to the doc. Any
change to an exported signature or the `GBCS` state version breaks the iOS and Android apps, so it
must be planned with them.

## Gotchas

- The save-state layout is guarded by a fingerprint test. Anything that changes it needs a
  `STATE_VERSION` bump (old states start fresh with a notice in the frontend), and breaks iOS and
  Android states too. Fields that must not be saved use
  `#[cfg_attr(feature = "savestate", serde(skip))]`.
- Windowed runs write `.sav`/`.s9.state` beside the ROM: use a temp copy of a dump, never the
  one in `OLIVE_ROMS`.

## CI and releases

`.github/workflows/ci.yml` runs on GitHub-hosted runners on every push to main and every pull
request: it fetches the test ROMs (cached between runs), runs `cargo test --workspace --release`
with `OLIVE_TESTS_REQUIRED=1`, clippy `-D warnings`, the two iOS builds of olive-ffi and an
aarch64-linux-android `cargo check`. `scripts/gate.ps1` is the same gate run locally.

`release.yml` runs on a `v*` tag, or by manual dispatch (a dispatch builds every package as a
workflow artifact without publishing). It packages `olive-<tag>-<platform>.zip/.tar.gz`, each with
a `.sha256`, holding the binary, README, LICENSE, NOTICE, QUICKSTART and CHANGELOG. The notes are
the tag's `## vX.Y.Z` CHANGELOG section. Before a tag: a `## vX.Y.Z — YYYY-MM-DD` section at the
top of CHANGELOG.md (user-facing), the workspace `version` in the root Cargo.toml, the gate green.
