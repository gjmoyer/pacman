# Notices & Attribution

This is an unofficial, non-commercial fan tribute. **Pac-Man** and its
characters are trademarks and copyrights of Bandai Namco Entertainment Inc.
(original arcade game by Namco / Midway, 1980). This project is not affiliated
with, sponsored by, or endorsed by Bandai Namco. No original Namco ROM data
(bitmaps, wavetables, sound samples) is included or extracted here.

## Graphics (GPLv3 — derived work)

The following files are **baked from the Pac-Man (1980) mode drawing routines
of Shaun Williams' HTML5 Pac-Man remake** (https://github.com/shaunew/Pac-Man),
which is licensed under the **GNU General Public License v3.0**:

- `assets/sprites/*.png` — Pac-Man, ghost, frightened/eyes, fruit, dot and
  ArcadeR glyph textures
- `assets/maze_blue.png`, `assets/maze_white.png` — maze wall paths, door and
  flash variant
- `src/assets_gen.rs` — generated table embedding the PNGs
- `bake/` — extraction + headless-Chrome baking scripts (`bake/README.md`)

They are not extracted from the 1980 arcade ROM. Because they are derived from
GPLv3 code, **these assets are covered by GPL-3.0** and must be distributed
with the same license, source and attribution.

The HUD/score font `assets/font/ARCADE_R.TTF` (ArcadeR) is the font file
distributed with the same HTML5 remake. Its upstream font license is not
stated in that repository; verify its terms before redistributing it publicly.

## Audio (original work)

All audio in this project (`src/audio.rs`) is original procedural synthesis
written for this port — 48 kHz stereo wavetables, filters, envelopes and
reverb generated from mathematics at startup. **No audio files, sampled
recordings, ROM wavetables or Ms. Pac-Man MP3s are included.**

## Rules & research

The arcade rule tables (ghost AI schedules, speeds, frightened timers, house
counters, Elroy thresholds, fruit table) are based on publicly documented
research and analysis, primarily Jamey Pittman's *Pac-Man Dossier* and Bart
Grantham's research referenced by the HTML5 remake.

## License

The project is distributed under the **GNU General Public License v3.0** — see
`LICENSE`. If you share the source or a compiled binary, GPLv3 requires that
you: (1) keep the license and these notices, (2) license the combined work
under GPLv3, and (3) make the corresponding source available to recipients.
For purely personal use these distribution obligations are not triggered, but
keeping `LICENSE`, `NOTICE.md` and the attribution in the README is still the
right thing to do.
