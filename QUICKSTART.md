# Olive: quick start

Olive is a Game Boy and Game Boy Color emulator. It plays cartridge images only (`.gb`, `.gbc`,
or a `.zip` holding one); no boot ROM is involved.

The windowed player arrives with milestone M4. Until then Olive runs headless:

```
olive --headless --frames 600 --dump-screen out.png --serial-log out.txt "Some Game.gb"
olive --bench 1200 "Some Game.gbc"
```

`--headless` exits 0 on a pass, 1 on a fail and 2 on an error.
