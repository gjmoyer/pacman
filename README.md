# Pac-Man (1980) — faithful arcade port in Rust / Bevy

A single-crate Rust port of Midway's *Pac-Man* (1980), built to match the
arcade original's maze, ghost AI, scoring rules and pacing as closely as
`src/maze.rs`'s verified tables allow (Pac-Man Dossier values), with
high-resolution vector art and a 48 kHz stereo procedural sound bank.

![Pac-Man gameplay](docs/screenshot.png)

## Run

```sh
cargo run --release
# or build a standalone binary:
cargo build --release   # -> target/release/pacman-bevy
```

**macOS app:** `scripts/bundle-app.sh --install` builds `dist/Pac-Man.app` and
installs it to `/Applications/Pac-Man.app` (ad-hoc signed, with the generated
app icon from `scripts/make_icon.py`). Pass a path instead of `--install` to
copy the bundle elsewhere, or omit arguments to just build `dist/Pac-Man.app`.

Opens a centred, borderless 1344x1728 physical-pixel window (672x864 pt on
Retina — about 80 % of a 1080p logical screen's height) showing the arcade's
224x288 frame with a 9px outer margin. Sprites, maze, fruits and the ArcadeR
HUD are high-resolution (6x) smooth vector art with linear filtering, and the
camera scales smoothly to fit the window at any size — no integer-scale
jumps, blocky pixels, or wasted black bars when you resize.

### Controls

| Input | Action |
| --- | --- |
| Arrow keys or WASD | Move (buffered / pre-turns like the arcade) |
| Enter, Space, or click | Start a 1-player game from attract mode |
| P | Pause / resume (also pauses all audio) |
| Esc | Quit (high score is saved as soon as it changes) |
| M | Mute / unmute |
| C | Toggle Casual Mode on/off |
| F11 | Cycle window preset sizes (896x1152, 1344x1728, 1792x2304 physical px) |
| Drag window edge | Resize freely (smoothly scaled, letterboxed) |

### Environment variables

| Variable | Effect |
| --- | --- |
| `PACMAN_CASUAL=1` | Force Casual Mode on at launch (overrides `casual.txt`) |
| `PACMAN_RES=1600x1000` | Custom initial window size in physical pixels |
| `PACMAN_CAPTURE=/path.png,900` | Save a screenshot at the given logic tick and exit |
| `PACMAN_AUTOSTART=1` | Start playing automatically (used with captures) |
| `PACMAN_AUTOPLAY=1` | Let the demo autopilot play the game (used with captures) |

The high score persists in `highscore.txt` next to where you run it; the
Casual Mode preference in `casual.txt`. When running from the installed
`.app` bundle (where the working directory is not writable), both files live in
`~/Library/Application Support/Pac-Man/`; `PACMAN_DATA_DIR=/some/dir`
overrides the location.

### HUD

- **Top:** `1UP` score, `HIGH SCORE`, and a yellow `CASUAL` badge while Casual
  Mode is on.
- **Bottom:** spare-life icons (left), **current `LEVEL n` readout** (center —
  the static arcade `CREDIT 0` counter is repurposed since this port is free
  play), and the fruit icon / fruit history (right).

### Lives & Casual Mode

- **5 starting lives** (4 spare icons) instead of the arcade's 3, in every game.
- **Casual Mode** (press `C` in attract mode or during play) makes sessions
  longer and gentler:
  - ghosts move at **85 % speed** (returning eyes are unaffected);
  - energizers last **1.5× longer** and at least **4 seconds** at every level,
    with at least 5 white flashes (so they still work past level 19, where
    normal mode gives 0 s);
  - ghosts linger in the house longer (personal/global release dot limits
    ×1.5) and the idle no-dot timer is +2 seconds;
  - **extra life every 20,000 points** after the first at 10,000
    (10k, 30k, 50k, …), instead of one at 10k.
  Pac-Man's own speed, scoring, ghost AI and the level progression are
  unchanged. The setting persists in `casual.txt`; `PACMAN_CASUAL=1` forces it on.

### Levels

Pac-Man (1980) has a single maze layout that repeats forever — there are no
additional screens in the original (unlike Ms. Pac-Man). What changes as you
advance: **fruit** (Cherry L1 → Strawberry L2 → Peach L3–4 → Apple L5–6 →
Melon L7–8 → Galaxian L9–10 → Bell L11–12 → Key L13+), **ghost/Pac-Man
speeds** (ramping to level 21 then flat), **energizer durations** (shrinking to
0 s at L17/L19), Elroy thresholds and house-release limits. There is no
level-256 kill screen here; boards continue indefinitely.

## What's faithful

- **Frame/maze:** 224x288, 28x36 tiles of 8px; maze rows 3-33 (28x31),
  240 dots + 4 energizers = 2,600 points per board; tunnel on maze row 14.
- **Walls:** rounded two-pixel blue outline strokes on black (never filled
  cells), including rounded perimeter frame and tunnel mouths, PROM-pink
  ghost-house door, white maze flash on board clear (4 flashes).
- **Palette:** PROM values (#2424FF wall blue, #FC0000 red, #FCB4FF pink,
  #00FCFF cyan, #FCB455 orange, #FCFC00 yellow, peach dots).
- **Pac-Man:** 4-direction wedge animation, 1-frame dot freeze (3 for
  energizers), diagonal pre/post-turn cornering, instant reverse.
- **Ghosts:** scatter/chase schedules (L1 7/20/7/20/5/20/5/forever, L2+
  variants), forced reversals (never on fright exit), tie-break
  up-left-down-right, Pinky 4-ahead and Inky vector targeting including the
  up-overflow bug, Clyde's 8-tile shyness, no-up zones, tunnel slowdown.
- **Frightened:** irregular Dossier durations incl. the L6/L10 5-second
  spikes, L17 none, L18 final 1s, L19+ reverse-only; blue-to-white flashes;
  ghost chain 200/400/800/1600 with the 1-second points popup freeze.
- **Ghost house:** personal dot counters (Pinky 0, Inky 30 on L1, Clyde
  60/50), post-death global counter (7/17/32, including the Clyde-outside
  bug), 4s/3s no-dot timer, exit heading by mode switches, eyes return home.
- **Cruise Elroy:** both speed thresholds per level, suspended after death
  until Clyde leaves.
- **Scoring/flow:** dot 10, energizer 50, fruit at 70 and 170 pills for
  ~9.5s (Cherry 100 ... Key 5000 by level), extra life at 10,000
  (Casual Mode: every 20k), tile-equality collisions (death and frightened
  eating), READY! 2s, death sequence ~3.2s, level-clear 2s hold + flashes,
  attract-mode demo game with INSERT COIN.
- **Graphics:** smooth vector Pac-Man, ghosts (skirt animation, directional
  eyes, blue/white frightened, eyes-only), the 8 original fruits, rounded
  blue maze + pink door + white flash variant and the ArcadeR font — baked at
  6x from the Pac-Man-mode drawing routines of Shaun Williams' GPLv3 HTML5
  remake (`bake/README.md`).
- **Audio:** original procedural Namco-WSG-inspired synth rendering **48 kHz
  stereo** voices at startup (no audio files, sampled recordings or ROM data):
  additive band-limited pulse/custom wavetables (2048 pts, cubic
  interpolation, per-voice harmonic caps), state-variable resonant filters,
  4x-oversampled saturation, stereo staging (antiphase/delayed side bloom,
  Haas widening, panned arpeggios), decorrelated stereo room/plate, RMS-based
  loudness targets and TPDF dither. Voices follow the 1980 arcade gestures:
  asymmetric waka (492→211 / 164→445 Hz, 84 ms), 5-stage triangle-ramp siren
  (375↔938 Hz up to 844↔1594 Hz), frightened growl (8×132 ms 64→280 Hz
  retriggered ramps), eyes zip (3×264 ms 2484→375 Hz), ghost-eaten buzz
  (0.528 s accelerating 105→720 Hz fuzz reed), fruit swallow (560→70→520 Hz
  "gl-ulp" with noise/thump contacts), 3.25 s death zigzag + last notes + pop,
  10-ding extra-life cadence (0.195 s spacing), original swing C-major intro
  fanfare with hats/kick, credit chime, energizer power-up accent and
  level-clear flourish. Each effect has its own mixer lane, loops phase-lock
  exactly across their seam (f64 phase, circular filters) and crossfade on
  changes; loops sit ~3.5 dB under the munch and all lanes pause/resume with P.

## Verification captures (headless-friendly)

The display need not be awake; captures render through the game window:

```sh
PACMAN_CAPTURE="/tmp/frame.png,900" cargo run
PACMAN_AUTOSTART=1 PACMAN_AUTOPLAY=1 PACMAN_CAPTURE="/tmp/play.png,700" cargo run
```

`cargo test` runs the rule tables plus headless logic simulations (demo
autopilot soak, eyes-return, house counter machines, Casual Mode rules) and
audio synthesis/seam/loudness checks (33 tests).

## Known deviations (documented, deliberate)

- Wall outlines use smoother rounded two-pixel strokes (the look in modern
  reference screenshots) instead of the ROM's one-pixel blueprint-style ticks.
  Maze geometry, corridors, and timing are unchanged; only the stroke rendering
  differs.
- Logic ticks at the arcade raster rate (60.606061 Hz). On a 60 Hz display the
  fixed-step accumulator repeats some ticks, as any 60.606Hz source does.
- Forced ghost reversals are deferred to the next tile centre (parity toggles
  if two signals land in one tile segment), and the frightened turn choice
  uses an LCG rather than the ROM PRNG sequence.
- Ghost decisions use the arcade look-ahead: targets are snapshotted one tile
  early and applied at the next tile center.
- Pac-Man cornering is diagonal with the Dossier pre/post windows (3px/4px by
  approach side). The ROM's exact per-frame 1px substeps are approximated by
  continuous diagonal movement at tick rate.
- Sprite/maze/font art is the GPLv3 HTML5 remake's smooth vector Pac-Man-mode
  art (baked at 6x), not extracted Namco ROM bitmaps, so fine details follow
  that remake's hand-drawn shapes rather than the original ROM pixels.
- Audio is original procedural wavetable synthesis approximating the arcade's
  WSG voices; it is not a recording or cycle-accurate WSG emulation.
- Eaten-eyes speed uses 120% (Dossier gives no figure; ROM-based estimates
  vary 120–200%).
- Frightened turns use an LCG with the Dossier's constant reseed per
  level/life and clockwise fallback from the rolled direction; the ROM PRNG
  bit mapping itself is not reproduced.
- No 2-player alternating mode, ghost-name intro sequence, coin/DIP menus, or
  level-256 kill screen. Additions for keyboard play: pause, mute, Casual
  Mode, level readout, 5 starting lives and smooth window scaling.

## License & attribution

- **License:** GNU GPL v3.0 — see [`LICENSE`](LICENSE) and [`NOTICE.md`](NOTICE.md).
- **Graphics:** baked from the Pac-Man-mode drawing code of
  [Shaun Williams' HTML5 Pac-Man remake](https://github.com/shaunew/Pac-Man)
  (GPLv3). No Namco ROM data or Ms. Pac-Man assets are used. Because these
  assets are derived from GPLv3 code, distributions must remain GPLv3 with
  attribution and source availability.
- **Font:** `ARCADE_R.TTF` (ArcadeR) as distributed with that remake; verify
  its own font terms before broad redistribution.
- **Audio:** 100 % original procedural synthesis in `src/audio.rs`.
- **Pac-Man** is a trademark of Bandai Namco Entertainment. This is an
  unofficial fan tribute, not affiliated with or endorsed by Bandai Namco.

## Layout

- `src/maze.rs` — maze map, walkability, and all pure arcade rule tables
- `src/sprites.rs` — decodes the embedded baked PNGs into Bevy textures
- `src/assets_gen.rs`, `assets/` — baked sprites, glyphs, maze (generated)
- `src/audio.rs` — procedural 48 kHz stereo synth + per-lane mixer
- `src/main.rs` — game logic, ghost AI, house counters, states, Bevy sync
- `bake/` — art bake pipeline (6x headless-Chrome render of the GPLv3 art)
- `scripts/` — macOS `.app` bundler (`bundle-app.sh`) and icon generator
- `app/icon.png` — 1024x1024 app icon used by the macOS bundle
- `docs/screenshot.png` — gameplay screenshot used above
- `NOTICE.md`, `LICENSE` — attribution and GPLv3 license
