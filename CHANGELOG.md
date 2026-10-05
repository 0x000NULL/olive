# Changelog

## Unreleased

- M0: the workspace (`olive-core`, `olive-test`, `olive-frontend`, `olive-ffi`), ROM loading
  (`.gb`/`.gbc`/`.zip`), header parsing, mapper selection (ROM only, MBC1/MBC1M, MBC2, MBC3 +
  RTC, MBC5 + rumble), the documented post-boot state for DMG and CGB (no boot ROM), and the
  headless runner `olive --headless --frames N --dump-screen out.png --serial-log out.txt`.
- M1: blargg cpu_instrs (all 11), instr_timing, mem_timing and mem_timing-2 pass. The
  per-instruction trace (`--trace`, Gameboy Doctor format) equals the doctor's truth logs for
  every cpu_instrs single.
