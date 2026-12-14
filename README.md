# Pac-Man (1980) — faithful Midway arcade port in Rust / Bevy

A single-crate Rust port of Midway's *Pac-Man* (1980), built to match the
arcade original's graphics, maze, ghost AI, and scoring rules as closely as
`src/maze.rs`'s verified tables allow (Pac-Man Dossier values).

## Run

```sh
cargo run --release
```

Opens a borderless 672x864 (logical) window: the arcade's native 224x288
frame at an exact integer scale with nearest-neighbour sampling — 3x on
1x displays, 6x on 2x/Retina displays (zero non-uniform pixels in every
native block — verified by screenshot analysis). Drag the window edges
to resize it larger (or smaller); the image stays at the largest exact
integer scale that fits, centred with black bars if the aspect differs.
F11 cycles preset sizes 2x / 3x / 4x.

Controls:

| Input | Action |
| --- | --- |
| Arrow keys or WASD | Move (buffered / pre-turns like the arcade) |
| Enter, Space, or click | Start a 1-player game from attract mode |
| P | Pause (extra convenience, not on the arcade) |
| Esc | Quit (high score is saved as soon as it changes) |
| M | Mute |
| F11 | Cycle window preset size 2x / 3x / 4x |
| Drag window edge | Resize freely (integer-scaled, letterboxed) |

The high score persists in `highscore.txt` next to where you run it.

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
  ~9.5s (Cherry 100 ... Key 5000 by level), extra life once at 10,000,
  tile-equality collisions (death and frightened eating), READY! 2s,
  death sequence ~3.2s, level-clear
  2s hold + flashes, attract-mode demo game with INSERT COIN.
- **Audio:** procedural WSG-style synth — alternating soft waka chirps for
  dots, a rising vibrato gulp for eaten ghosts, a falling swallow for
  fruit, siren/fright/eyes loops, death and jingles — no audio files,
  ROM data, or sampled sounds.

## Verification captures (headless-friendly)

The display need not be awake; captures render through the game window:

```sh
PACMAN_CAPTURE="/tmp/frame.png,900" cargo run
PACMAN_AUTOSTART=1 PACMAN_AUTOPLAY=1 PACMAN_CAPTURE="/tmp/play.png,2400" cargo run
```

`cargo test` runs the rule tables plus headless logic simulations
(demo autopilot soak, eyes-return, house counter machines).

## Known deviations (documented, deliberate)

- Wall outlines use smoother rounded two-pixel strokes (the look in
  modern reference screenshots) instead of the ROM's one-pixel
  blueprint-style ticks. Maze geometry, corridors, and timing are
  unchanged; only the stroke rendering differs.

- Logic ticks at the arcade raster rate (60.606061 Hz). On a 60 Hz display
  the fixed-step accumulator repeats some ticks, as any 60.606Hz source does.
- Forced ghost reversals are deferred to the next tile centre (parity
  toggles if two signals land in one tile segment), and the frightened
  turn choice uses an LCG rather than the ROM PRNG sequence (below).
- Ghost decisions use the arcade look-ahead: targets are snapshotted one
  tile early and applied at the next tile center.
- Pac-Man cornering is diagonal with the Dossier pre/post windows (3px/4px
  by approach side). The ROM's exact per-frame 1px substeps are approximated
  by continuous diagonal movement at tick rate.
- Sprite pixel art is redrawn procedurally from measurements of a traced
  arcade frame (sizes, row profiles, palette, layout), not extracted ROM
  bitmaps, so individual pixels can still differ in skirt scallops, fruit
  detail, rounded wall arcs, and font glyph shapes.
- Eaten-eyes speed uses 120%: the Dossier gives no percentage, and the
  ROM-based pacman.zig port estimates alternating 1/2 px per tick
  (avg 1.5px/frame = 120% of maximum). Clone sources vary (120-200%).
- Frightened turns use an LCG with the Dossier's constant reseed per
  level/life and clockwise fallback from the rolled direction; the ROM
  PRNG bit mapping itself is not reproduced.
- No 2-player alternating mode, ghost-name intro sequence, coin/DIP menus,
  or level-256 kill screen. High score is a plain 6-digit counter.
- Pause (P) is an addition for keyboard play; the arcade has no pause.

## Layout

- `src/maze.rs` — maze map, walkability, and all pure arcade rule tables
- `src/sprites.rs` — palette, procedural sprites/font, baked maze textures
- `src/audio.rs` — WAV synth + rodio playback channels
- `src/main.rs` — game logic, ghost AI, house counters, states, Bevy sync
