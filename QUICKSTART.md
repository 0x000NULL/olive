# Olive: quick start

Olive is a Game Boy and Game Boy Color emulator. It only plays cartridge images (`.gb`, `.gbc`,
or a `.zip` holding one), and no boot ROM is involved.

```
olive                                  # the library
olive "Some Game.gb"                   # play it (picks up where you quit, if you did)
olive "Some Game.gb" --slot 3          # start from save state 3
olive "Some Game.gb" --no-resume       # start fresh
olive "Some Game.gb" --fullscreen --exit-on-quit
olive --library D:\roms\gb             # an extra library folder (repeatable)
```

The window is 1280 × 800 with the picture at 4×. `--scale N` gives a window that fits the picture
at N× instead.

## Keys

| Key | Does |
|---|---|
| Z, X | A, B |
| Enter, Right Shift | Start, Select |
| Arrows | the D-pad |
| Esc | pause (the side panel: save, load, fast forward, controls, screen, palette) |
| F5, F7 | save state, load state (the current slot) |
| Tab | fast forward 2× on and off |
| P | next palette (Game Boy games) |
| F11 | full screen |
| F2 | the save states |
| F4 | reset |
| F6 | write the `.sav` now |
| Backspace (held) | rewind |

On tilt cartridges (MBC7, such as Kirby Tilt 'n' Tumble) the D-pad tilts the Game Boy as well as
pressing the D-pad. Hold a direction to lean further, and let go to level it out.

Gamepads: South = A, East = B, Start, Select (Back), the D-pad or the left stick. Guide, or Start
and Select held for a second, pauses. Every key and button can be changed in Settings › Controls.
Rumble cartridges (such as Pokémon Pinball) shake a gamepad that has motors. Settings › Screen &
sound › Rumble turns it off.

## Palettes

Game Boy games are drawn in four shades: Pea soup (the default), Pocket, Backlight or Paper.
Pause and choose Palette… to preview them on the game, then keep one for this game or for every
Game Boy game. Game Boy Color games keep their own colours.

## Files

Battery saves (`<game>.sav`, with the cartridge clock), save states (`<game>.s1.state` …
`.s8.state`, each with a `.png` picture) and the resume point (`<game>.s9.state`) are written
beside the game. Settings are in `settings.toml` in the user's config folder under `olive`, and
the library's index and covers are in the cache folder under `olive`. The cartridge clock follows
the computer's clock.

## Headless

```
olive --headless --frames 600 --dump-screen out.png --serial-log out.txt "Some Game.gb"
olive --bench 1200 "Some Game.gbc"
```

`--headless` exits 0 on a pass, 1 on a fail and 2 on an error.
