<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/branding/logo/png/olive-lockup-night@2x.png">
  <img src="docs/branding/logo/png/olive-lockup@2x.png" alt="Olive">
</picture>

# Olive

Olive is a from-scratch, cycle-accurate Game Boy and Game Boy Color emulator in Rust, Fruit
Basket No. 9. It is built clean-room from Pan Docs and the public test ROMs, and it plays
cartridge images only: no boot ROM is needed or used.

Olive is still growing. `PROGRESS.md` gives the current milestone and state, and
`docs/COMPAT.md` lists every test ROM and title with its result.

## Building

```powershell
cargo build --release --workspace
scripts/fetch-tests.ps1                 # test ROMs into tools/tests (gitignored)
$env:OLIVE_TESTS_DIR = "$PWD\tools\tests"
cargo test --workspace
```

Rust 1.89 or later.

## Running

```powershell
cargo run --release -p olive-frontend -- --headless --frames 600 --dump-screen out.png --serial-log out.txt game.gb
cargo run --release -p olive-frontend -- --bench 1200 game.gbc     # headless speed
```

`--headless` runs without a window through the same harness as `olive-test` and exits 0 on a
pass, 1 on a fail and 2 on an error. The windowed player arrives with milestone M4.

## Licence

MIT. See `LICENSE`.
