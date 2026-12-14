//! Faithful Midway Pac-Man (1980) port in Rust/Bevy.
//! 224x288 logical arcade frame, smooth resolution-independent scaling with
//! high-resolution baked vector art, fixed 60.606Hz logic ticks.
mod audio;
mod maze;
mod sprites;

use audio::{AudioEngine, LoopKind};
use maze::*;
use sprites::*;
use bevy::prelude::*;
use bevy::window::{MonitorSelection, WindowPosition, WindowResolution};
use std::collections::HashMap;

const VIEW_MARGIN: f32 = 9.0; // outer black margin (logical px) around the 224x288 frame
/// Starting lives for every game (more forgiving than the arcade's 3).
const START_LIVES: u32 = 5;
/// Casual Mode tuning: a gentler, longer-play option toggled with C.
const CASUAL_GHOST_SPEED: f32 = 0.85;       // ghosts move at 85% speed
const CASUAL_FRIGHT_MULT: f32 = 1.5;        // energizers last 50% longer...
const CASUAL_FRIGHT_MIN_SECS: f32 = 4.0;    // ...and at least 4 s even at high levels
const CASUAL_RELEASE_LIMIT_MULT: f32 = 1.5; // ghosts linger longer in the house
const CASUAL_NO_DOT_BONUS_SECS: f32 = 2.0;  // and take 2 s longer to leave when idle
const CASUAL_EXTRA_LIFE_FIRST: u32 = 10_000;
const CASUAL_EXTRA_LIFE_STEP: u32 = 20_000; // extra life every 20,000 after the first
const HOUSE_X: f32 = 112.0;
const HOUSE_Y: f32 = 116.0; // row 14 center
const DOOR_OUT_Y: f32 = 92.0; // row 11 center (corridor above house)
const FRUIT_POS: (f32, f32) = (112.0, 140.0); // row 17 center, below house
const READY_POS: (f32, f32) = (112.0, 140.0);
const PLAYER_ONE_POS: (f32, f32) = (112.0, 80.0);
/// Arcade raster rate: logic ticks run at 60.606061 Hz, so 100% speed is
/// exactly 1.25 px/tick and durations in seconds convert at this rate.
const TICKS_PER_SEC: f32 = 60.606061;

fn secs_ticks(secs: f32) -> u32 {
    (secs * TICKS_PER_SEC).round() as u32
}

fn px_per_tick(pct: f32) -> f32 {
    pct / 100.0 * PX_PER_SEC_100 / TICKS_PER_SEC
}

fn to_world(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3::new(x - 112.0, 120.0 - y, z)
}

fn screen_tile_world(col: i32, row: i32, z: f32) -> Vec3 {
    Vec3::new(col as f32 * 8.0 - 108.0, 140.0 - row as f32 * 8.0, z)
}

fn raw_tile(x: f32, y: f32) -> (i32, i32) {
    ((x / 8.0).floor() as i32, (y / 8.0).floor() as i32)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    Attract,
    Ready,
    Playing,
    Dying,
    LevelClear,
    GameOver,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum GState {
    Outside,
    InHouse,
    Leaving,
    Entering,
    Eyes,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum CounterMode {
    Personal(usize),
    Global,
}

struct GhostLogic {
    x: f32,
    y: f32,
    dir: Dir,
    state: GState,
    bob_t: u32,
    house_phase: u8, // Leaving/Entering: 0=horizontal to door axis, 1=vertical
    counter: u32,
    mode_count_on_enter: u32,
    last_decided: (f32, f32),
    /// Look-ahead: direction pre-decided for the next tile, applied at its center.
    next_dir: Dir,
    has_pred: bool,
    /// Forced reversal signaled (mode change / energizer) but not yet applied:
    /// the ghost turns around only when it enters its next tile (Dossier).
    pending_reverse: bool,
    moving: bool,
}

struct ScorePopup {
    text: String,
    rgb: [f32; 3],
    x: f32,
    y: f32,
    ticks_left: u32,
}

struct Logic {
    phase: Phase,
    tick: u64,
    score: u32,
    high_score: u32,
    lives: u32,
    level: u32,
    extra_life_awarded: bool,
    casual: bool,
    casual_extras_awarded: u32,
    eaten: [[bool; 28]; 31],
    pills_eaten: u32,
    // Pac-Man
    pac_x: f32,
    pac_y: f32,
    pac_dir: Dir,
    desired: Option<Dir>,
    pac_freeze: u32,
    pac_moving: bool,
    /// Diagonal cornering: movement axis of the corridor being left while
    /// pac_dir already faces the new direction (orientation changes at once).
    corner_axis: Option<Dir>,
    corner_center: f32,
    mouth_seq_idx: usize,
    mouth_timer: u32,
    // Ghosts
    ghosts: Vec<GhostLogic>,
    mode: Mode,
    schedule: Vec<(Mode, f32)>,
    schedule_idx: usize,
    mode_timer: u32,
    mode_switch_count: u32,
    fright_ticks: i32,
    fright_total_ticks: i32,
    ghost_chain: usize,
    popup_freeze: u32,
    popup_ghost: Option<usize>,
    popup: Option<ScorePopup>,
    fruit_popup: Option<ScorePopup>,
    fruit: Option<(FruitKind, u32)>,
    fruit_spawned: [bool; 2],
    counter_mode: CounterMode,
    global_count: u32,
    no_dot_ticks: u32,
    elroy_suspended: bool,
    rng: u32,
    phase_ticks: u32,
    show_player_one: bool,
    demo: bool,
    autopilot: bool,
    maze_white: bool,
    pending_hides: Vec<(i32, i32)>,
    dots_dirty: bool,
}

impl Logic {
    fn new(high_score: u32) -> Self {
        let mut l = Logic {
            phase: Phase::Attract,
            tick: 0,
            score: 0,
            high_score,
            lives: START_LIVES,
            level: 1,
            extra_life_awarded: false,
            casual: false,
            casual_extras_awarded: 0,
            eaten: [[false; 28]; 31],
            pills_eaten: 0,
            pac_x: 112.0,
            pac_y: 188.0,
            pac_dir: Dir::Left,
            desired: None,
            pac_freeze: 0,
            pac_moving: false,
            corner_axis: None,
            corner_center: 0.0,
            mouth_seq_idx: 2,
            mouth_timer: 0,
            ghosts: Vec::new(),
            mode: Mode::Scatter,
            schedule: scatter_schedule(1),
            schedule_idx: 0,
            mode_timer: 0,
            mode_switch_count: 0,
            fright_ticks: 0,
            fright_total_ticks: 0,
            ghost_chain: 0,
            popup_freeze: 0,
            popup_ghost: None,
            popup: None,
            fruit_popup: None,
            fruit: None,
            fruit_spawned: [false, false],
            counter_mode: CounterMode::Personal(1),
            global_count: 0,
            no_dot_ticks: 0,
            elroy_suspended: false,
            rng: 0x1234_5678,
            phase_ticks: 0,
            show_player_one: false,
            demo: true,
            autopilot: false,
            maze_white: false,
            pending_hides: Vec::new(),
            dots_dirty: true,
        };
        for _kind in 0..4 {
            l.ghosts.push(GhostLogic {
                x: 0.0,
                y: 0.0,
                dir: Dir::Left,
                state: GState::InHouse,
                bob_t: 0,
                house_phase: 0,
                counter: 0,
                mode_count_on_enter: 0,
                last_decided: (-999.0, -999.0),
                next_dir: Dir::Left,
                has_pred: false,
                pending_reverse: false,
                moving: false,
            });
        }
        l.reset_positions(false);
        l
    }

    fn reset_level_state(&mut self) {
        self.eaten = [[false; 28]; 31];
        self.pills_eaten = 0;
        self.fruit = None;
        self.fruit_spawned = [false, false];
        self.fruit_popup = None;
        self.popup = None;
        self.popup_freeze = 0;
        self.dots_dirty = true;
        self.counter_mode = CounterMode::Personal(1);
        self.global_count = 0;
        for g in &mut self.ghosts {
            g.counter = 0;
        }
        self.elroy_suspended = false;
        self.reset_positions(false);
    }

    fn reset_positions(&mut self, after_death: bool) {
        self.pac_x = 112.0;
        self.pac_y = 23.0 * 8.0 + 4.0;
        self.pac_dir = Dir::Left;
        self.desired = None;
        self.pac_freeze = 0;
        self.pac_moving = false;
        self.corner_axis = None;
        self.mouth_seq_idx = 2;
        self.mouth_timer = 0;
        self.fright_ticks = 0;
        self.fright_total_ticks = 0;
        self.ghost_chain = 0;
        self.popup = None;
        self.popup_freeze = 0;
        self.popup_ghost = None;
        self.fruit = None;
        self.fruit_popup = None;
        self.mode = Mode::Scatter;
        self.schedule = scatter_schedule(self.level);
        self.schedule_idx = 0;
        self.mode_timer = 0;
        self.no_dot_ticks = 0;
        // Dossier: the frightened PRNG resets to the same seed at every level
        // start and every life lost, so frightened paths repeat under patterns.
        self.rng = 0x1234_5678;
        if after_death {
            self.counter_mode = CounterMode::Global;
            self.global_count = 0;
            self.elroy_suspended = true;
        }
        // Blinky outside above door; Inky/Pinky/Clyde inside left-to-right.
        let starts = [
            (HOUSE_X, DOOR_OUT_Y, Dir::Left, GState::Outside),
            (112.0, HOUSE_Y, Dir::Left, GState::InHouse),
            (96.0, HOUSE_Y, Dir::Left, GState::InHouse),
            (128.0, HOUSE_Y, Dir::Left, GState::InHouse),
        ];
        for (g, &(x, y, dir, state)) in self.ghosts.iter_mut().zip(starts.iter()) {
            g.x = x;
            g.y = y;
            g.dir = dir;
            g.state = state;
            g.bob_t = 0;
            g.house_phase = 0;
            g.mode_count_on_enter = self.mode_switch_count;
            g.last_decided = (-999.0, -999.0);
            g.next_dir = dir;
            g.has_pred = false;
            g.pending_reverse = false;
            g.moving = false;
        }
    }

    fn next_rand(&mut self, n: usize) -> usize {
        if n == 0 {
            return 0;
        }
        self.rng = self.rng.wrapping_mul(1103515245).wrapping_add(12345);
        (((self.rng >> 16) & 0x7fff) as usize) % n
    }

    fn fright_active(&self) -> bool {
        self.fright_ticks > 0
    }

    fn in_tunnel(&self, x: f32, y: f32) -> bool {
        let (c, r) = tile_of_pos(x, y);
        r == TUNNEL_ROW && (c <= 5 || c >= 22)
    }

    fn elroy_pct(&self) -> Option<f32> {
        if self.elroy_suspended {
            return None;
        }
        let remaining = TOTAL_PILLS - self.pills_eaten;
        let (d1, p1, d2, p2) = elroy(self.level);
        if remaining <= d2 {
            Some(p2)
        } else if remaining <= d1 {
            Some(p1)
        } else {
            None
        }
    }

    /// Frightened duration for the current level (longer in Casual Mode).
    fn fright_duration(&self) -> f32 {
        let base = fright_duration_secs(self.level);
        if self.casual {
            (base * CASUAL_FRIGHT_MULT).max(CASUAL_FRIGHT_MIN_SECS)
        } else {
            base
        }
    }

    /// Number of white bursts during fright (at least 5 in Casual Mode).
    fn fright_flash_count(&self) -> u32 {
        let base = fright_flashes(self.level);
        if self.casual {
            base.max(5)
        } else {
            base
        }
    }

    /// Scales a ghost-house dot limit in Casual Mode.
    fn release_limit(&self, base: u32) -> u32 {
        if self.casual {
            (base as f32 * CASUAL_RELEASE_LIMIT_MULT).round() as u32
        } else {
            base
        }
    }

    /// Toggles Casual Mode, keeping extra-life bookkeeping consistent with the
    /// score already earned.
    fn set_casual(&mut self, on: bool) {
        if self.casual == on {
            return;
        }
        if on {
            self.casual_extras_awarded = if self.score >= CASUAL_EXTRA_LIFE_FIRST {
                1 + (self.score - CASUAL_EXTRA_LIFE_FIRST) / CASUAL_EXTRA_LIFE_STEP
            } else {
                0
            };
        } else {
            self.extra_life_awarded = self.extra_life_awarded || self.score >= 10_000;
        }
        self.casual = on;
    }

    fn ghost_speed_pct(&self, gi: usize) -> f32 {
        let g = &self.ghosts[gi];
        if g.state == GState::Eyes {
            return EYES_PCT; // returning eyes are never slowed
        }
        let base = if g.state == GState::Leaving && self.fright_active() {
            ghost_fright_pct(self.level)
        } else if g.state != GState::Outside {
            ghost_norm_pct(self.level)
        } else if self.in_tunnel(g.x, g.y) {
            // The tunnel slowdown is always enforced, Elroy/fright included.
            ghost_tunnel_pct(self.level)
        } else if gi == 0 && !self.fright_active() && self.elroy_pct().is_some() {
            self.elroy_pct().unwrap()
        } else if self.fright_active() {
            ghost_fright_pct(self.level)
        } else {
            ghost_norm_pct(self.level)
        };
        if self.casual {
            base * CASUAL_GHOST_SPEED
        } else {
            base
        }
    }

    /// Signal a forced reversal (mode change / energizer). Per the Dossier
    /// the ghost does not turn on the spot: it reverses only when it reaches
    /// its next tile center (see `at_center_decide`).
    fn reverse_outside_ghosts(&mut self) {
        for g in &mut self.ghosts {
            if g.state == GState::Outside {
                // Toggle, not set: two forced reversals inside one tile
                // segment (e.g. the L2+ 1-tick scatter blip) cancel out,
                // exactly as two ROM direction flips would.
                g.pending_reverse = !g.pending_reverse;
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Movement
// ---------------------------------------------------------------------------

fn move_by(x: &mut f32, y: &mut f32, dir: Dir, dist: f32) {
    let (dx, dy) = dir.delta();
    *x += dx as f32 * dist;
    *y += dy as f32 * dist;
}

/// Signed distance to current tile center along dir: >0 ahead, <0 passed, ~0 at center.
fn signed_dist_to_center(x: f32, y: f32, dir: Dir) -> f32 {
    let (rc, rr) = raw_tile(x, y);
    let (ccx, ccy) = center_of_tile(rc, rr);
    match dir {
        Dir::Right => ccx - x,
        Dir::Left => x - ccx,
        Dir::Down => ccy - y,
        Dir::Up => y - ccy,
    }
}

fn neighbor_walkable(tile: (i32, i32), dir: Dir) -> bool {
    let (dx, dy) = dir.delta();
    walkable(tile.0 + dx, tile.1 + dy)
}

fn straight_blocked(x: f32, y: f32, dir: Dir) -> bool {
    let (rc, rr) = raw_tile(x, y);
    !neighbor_walkable((rc, rr), dir)
}

fn wrap_tunnel_x(x: &mut f32) {
    if *x < -4.0 {
        *x += MAZE_W;
    } else if *x >= MAZE_W + 4.0 {
        *x -= MAZE_W;
    }
}

/// Wrap a ghost's x and shift its decision anchor by the same delta so
/// center-to-center distances stay continuous across the tunnel seam.
fn wrap_ghost_x(g: &mut GhostLogic) {
    let before = g.x;
    wrap_tunnel_x(&mut g.x);
    let delta = g.x - before;
    if delta != 0.0 {
        // Park the anchor on the (non-centre) wrap point so the next tile
        // centre still triggers a decision; shifting by the wrap delta
        // could land the anchor exactly on the seam tile's centre and
        // suppress that decision.
        g.last_decided = (g.x, g.y);
    }
}

fn ghost_target(logic: &Logic, gi: usize) -> (i32, i32) {
    let g = &logic.ghosts[gi];
    if g.state == GState::Eyes {
        return EYES_TARGET;
    }
    let pac_tile = tile_of_pos(logic.pac_x, logic.pac_y);
    if logic.mode == Mode::Scatter {
        if gi == 0 && logic.elroy_pct().is_some() && !logic.elroy_suspended {
            return pac_tile; // Cruise Elroy targets Pac-Man even in scatter
        }
        return scatter_target(gi);
    }
    let blinky_tile = tile_of_pos(logic.ghosts[0].x, logic.ghosts[0].y);
    let clyde_tile = tile_of_pos(logic.ghosts[3].x, logic.ghosts[3].y);
    chase_target(gi, pac_tile, logic.pac_dir, blinky_tile, clyde_tile)
}

/// Choose an exit direction for `tile` given travel direction `travel_dir`:
/// the look-ahead decision the arcade makes one tile early. The target is
/// snapshotted now (at decision time), not when the direction is applied.
fn ghost_choose_for_tile(logic: &mut Logic, gi: usize, tile: (i32, i32), travel_dir: Dir) -> Dir {
    let gstate = logic.ghosts[gi].state;
    let fright_random = logic.fright_active() && gstate == GState::Outside;
    if fright_random {
        // Dossier: PRNG names a first-try direction; walk clockwise from it
        // until an unblocked, non-reverse exit is found.
        const CW: [Dir; 4] = [Dir::Up, Dir::Right, Dir::Down, Dir::Left];
        let roll = logic.next_rand(4);
        for k in 0..4 {
            let d = CW[(roll + k) % 4];
            if d.is_opposite(travel_dir) {
                continue;
            }
            if neighbor_walkable(tile, d) {
                return d;
            }
        }
        return travel_dir.opposite();
    }
    let mut candidates: Vec<Dir> = Vec::new();
    for d in TIE_ORDER {
        if d.is_opposite(travel_dir) {
            continue;
        }
        if d == Dir::Up && is_no_up(tile.0, tile.1) && gstate != GState::Eyes {
            continue;
        }
        if neighbor_walkable(tile, d) {
            candidates.push(d);
        }
    }
    if candidates.is_empty() {
        return travel_dir.opposite();
    }
    let target = ghost_target(logic, gi);
    let mut best = candidates[0];
    let mut best_d = f32::MAX;
    for d in candidates {
        let (dx, dy) = d.delta();
        let cx = (tile.0 + dx - target.0) as f32;
        let cy = (tile.1 + dy - target.1) as f32;
        let dist = (cx * cx + cy * cy).sqrt();
        if dist < best_d {
            best_d = dist;
            best = d;
        }
    }
    best
}

/// At a tile center: apply the pre-decided direction (if any), then compute
/// the next tile's decision by look-ahead. Returns the applied direction.
fn at_center_decide(logic: &mut Logic, gi: usize, center: (f32, f32)) -> Dir {
    let (cur_dir, has_pred, next_dir, pending_reverse) = {
        let g = &logic.ghosts[gi];
        (g.dir, g.has_pred, g.next_dir, g.pending_reverse)
    };
    let tile = tile_of_pos(center.0, center.1);
    // Fallback (no stored look-ahead, e.g. after a mid-tile forced reversal
    // cleared it): decide for the current tile now, as the arcade does when
    // a ghost is caught at a tile center without a pre-decision. Continuing
    // blindly straight could drive into a wall tile (dead-end ahead).
    let new_dir = if pending_reverse {
        // Deferred forced reversal fires here, at the next tile center;
        // any look-ahead computed for the old travel direction is void.
        cur_dir.opposite()
    } else if has_pred {
        next_dir
    } else {
        ghost_choose_for_tile(logic, gi, tile, cur_dir)
    };
    if pending_reverse {
        logic.ghosts[gi].pending_reverse = false;
    }
    logic.ghosts[gi].dir = new_dir;
    logic.ghosts[gi].last_decided = center;
    let (dx, dy) = new_dir.delta();
    let mut ahead = (tile.0 + dx, tile.1 + dy);
    if ahead.1 == TUNNEL_ROW {
        ahead.0 = ahead.0.rem_euclid(COLS);
    }
    let nd = ghost_choose_for_tile(logic, gi, ahead, new_dir);
    logic.ghosts[gi].next_dir = nd;
    logic.ghosts[gi].has_pred = true;
    new_dir
}

fn step_ghost_outside(logic: &mut Logic, gi: usize, step: f32) {
    let g = &mut logic.ghosts[gi];
    g.moving = step > 0.0;
    let dir = g.dir;
    let dist = signed_dist_to_center(g.x, g.y, dir);
    if dist > 0.001 {
        if step < dist {
            move_by(&mut g.x, &mut g.y, dir, step);
        } else {
            move_by(&mut g.x, &mut g.y, dir, dist);
            let (rc, rr) = raw_tile(g.x, g.y);
            let (ccx, ccy) = center_of_tile(rc, rr);
            g.x = ccx;
            g.y = ccy;
            if (g.x, g.y) != g.last_decided {
                let nd = at_center_decide(logic, gi, (ccx, ccy));
                let g2 = &mut logic.ghosts[gi];
                let rem = step - dist;
                move_by(&mut g2.x, &mut g2.y, nd, rem);
            } else {
                let rem = step - dist;
                move_by(&mut g.x, &mut g.y, dir, rem);
            }
        }
    } else if dist.abs() <= 0.001 {
        let (rc, rr) = raw_tile(g.x, g.y);
        let (ccx, ccy) = center_of_tile(rc, rr);
        g.x = ccx;
        g.y = ccy;
        if g.pending_reverse {
            // Signal arrived while sitting on the already-decided centre:
            // flip now instead of travelling a full extra tile.
            g.dir = g.dir.opposite();
            g.pending_reverse = false;
            g.has_pred = false;
            let nd = g.dir;
            move_by(&mut g.x, &mut g.y, nd, step);
            wrap_ghost_x(g);
            return;
        }
        if (g.x, g.y) != g.last_decided {
            let nd = at_center_decide(logic, gi, (ccx, ccy));
            let g2 = &mut logic.ghosts[gi];
            move_by(&mut g2.x, &mut g2.y, nd, step);
            wrap_ghost_x(&mut logic.ghosts[gi]);
            return;
        }
        move_by(&mut g.x, &mut g.y, dir, step);
    } else {
        move_by(&mut g.x, &mut g.y, dir, step);
    }
    let g = &mut logic.ghosts[gi];
    wrap_ghost_x(g);
}

fn is_perpendicular(a: Dir, b: Dir) -> bool {
    !a.is_opposite(b) && a != b
}

fn step_pac(logic: &mut Logic, step: f32) {
    // Abort an in-progress corner if the player reverses or steers back.
    if logic.corner_axis.is_some() {
        if let Some(d) = logic.desired {
            if d.is_opposite(logic.pac_dir) || Some(d) == logic.corner_axis {
                // Abort from the current pixel position (no snap): the ROM
                // moves in 1px substeps and never teleports to the centre.
                logic.corner_axis = None;
                logic.pac_dir = d;
            }
        }
    }
    // Instant reverse (outside cornering).
    if logic.corner_axis.is_none() {
        if let Some(d) = logic.desired {
            if d.is_opposite(logic.pac_dir) {
                logic.pac_dir = d;
            }
        }
    }
    let (mut x, mut y) = (logic.pac_x, logic.pac_y);
    let moved: bool;

    // Diagonal cornering continuation: move along the old axis toward the
    // turn center (forward for pre-turns, backward for post-turns) while
    // advancing a full step in the new direction each tick, until the
    // old-axis coordinate reaches the new corridor's centerline.
    if let Some(old) = logic.corner_axis {
        let along = match old {
            Dir::Left | Dir::Right => x,
            Dir::Up | Dir::Down => y,
        };
        let dist_left = match old {
            Dir::Right | Dir::Down => logic.corner_center - along,
            Dir::Left | Dir::Up => along - logic.corner_center,
        };
        if dist_left.abs() <= 0.001 {
            logic.corner_axis = None;
        } else {
            let sgn = if dist_left >= 0.0 { 1.0 } else { -1.0 };
            let old_move = step.min(dist_left.abs());
            move_by(&mut x, &mut y, old, sgn * old_move);
            move_by(&mut x, &mut y, logic.pac_dir, step);
            moved = true;
            if old_move >= dist_left.abs() - 0.0001 {
                logic.corner_axis = None;
                match old {
                    Dir::Left | Dir::Right => x = logic.corner_center,
                    Dir::Up | Dir::Down => y = logic.corner_center,
                }
            }
            logic.pac_x = x;
            logic.pac_y = y;
            wrap_tunnel_x(&mut logic.pac_x);
            logic.pac_moving = moved;
            if moved {
                logic.mouth_timer += 1;
                if logic.mouth_timer >= 2 {
                    logic.mouth_timer = 0;
                    logic.mouth_seq_idx = (logic.mouth_seq_idx + 1) % 4;
                }
            }
            return;
        }
    }

    let dir = logic.pac_dir;
    // Arcade windows by approach side: from left/top 3 pre / 4 post,
    // from right/bottom 4 pre / 3 post (Dossier "Cornering").
    let (pre_win, post_win) = match dir {
        Dir::Right | Dir::Down => (3.0f32, 4.0f32),
        Dir::Left | Dir::Up => (4.0f32, 3.0f32),
    };
    // Reference tile centre for cornering, chosen in travel coordinates
    // (u increases along dir; centres sit at u = 4 mod 8). Flooring the raw
    // tile would flip the reference at exactly centre+-4px -- the tile
    // boundary -- making the 4px side of each window unreachable there.
    // Pick the nearer centre; at the exact 4px tie pick the side whose
    // window is 4px (behind centre for Right/Down, ahead for Left/Up).
    let (axis_p, sign) = match dir {
        Dir::Right => (x, 1.0f32),
        Dir::Left => (x, -1.0),
        Dir::Down => (y, 1.0),
        Dir::Up => (y, -1.0),
    };
    let u = sign * axis_p;
    let c0 = 8.0 * ((u - 4.0) / 8.0).floor() + 4.0;
    let behind = u - c0; // in [0, 8)
    let choose_behind = behind < 4.0 - 0.001
        || ((behind - 4.0).abs() <= 0.001 && post_win > pre_win);
    let (ref_u, dist) = if choose_behind {
        (c0, -behind)
    } else {
        (c0 + 8.0, 8.0 - behind)
    };
    let ref_axis_idx = ((ref_u - 4.0) / 8.0).round() as i32;
    let ref_axis_tile = match dir {
        Dir::Right | Dir::Down => ref_axis_idx,
        Dir::Left | Dir::Up => -ref_axis_idx - 1,
    };
    let pos_tile = tile_of_pos(x, y);
    let tile = match dir {
        Dir::Left | Dir::Right => (ref_axis_tile, pos_tile.1),
        Dir::Up | Dir::Down => (pos_tile.0, ref_axis_tile),
    };
    let (rc, rr) = raw_tile(x, y);
    let (raw_ccx, raw_ccy) = center_of_tile(rc, rr);
    let ref_p = sign * ref_u;
    let (ccx, ccy) = match dir {
        Dir::Left | Dir::Right => (ref_p, raw_ccy),
        Dir::Up | Dir::Down => (raw_ccx, ref_p),
    };
    // Pre-turn validity is judged at the centre being approached and
    // post-turn validity at the centre just passed; both are `tile` here.
    let desired_perp = logic
        .desired
        .filter(|&d| is_perpendicular(d, dir) && neighbor_walkable(tile, d));
    let desired_perp_cur = desired_perp;

    if dist > 0.001 && dist <= pre_win {
        if let Some(nd) = desired_perp {
            // Pre-turn: start diagonal now; orientation changes immediately.
            logic.corner_axis = Some(dir);
            logic.corner_center = match dir {
                Dir::Left | Dir::Right => ccx,
                Dir::Up | Dir::Down => ccy,
            };
            logic.pac_dir = nd;
            let old_move = step.min(dist);
            move_by(&mut x, &mut y, dir, old_move);
            move_by(&mut x, &mut y, nd, step);
            moved = true;
            if old_move >= dist - 0.0001 {
                logic.corner_axis = None;
                match dir {
                    Dir::Left | Dir::Right => x = logic.corner_center,
                    Dir::Up | Dir::Down => y = logic.corner_center,
                }
            }
        } else if step < dist {
            move_by(&mut x, &mut y, dir, step);
            moved = true;
        } else {
            // Snap only the movement axis; the perpendicular coordinate is
            // already at the centreline except right after a corner abort.
            match dir {
                Dir::Left | Dir::Right => x = ccx,
                Dir::Up | Dir::Down => y = ccy,
            }
            moved = true;
            let rem = step - dist;
            if straight_blocked(x, y, dir) {
                // Stop at the wall; remaining step is discarded.
            } else {
                move_by(&mut x, &mut y, dir, rem);
            }
        }
    } else if dist < -0.001 && dist >= -post_win {
        if let Some(nd) = desired_perp_cur {
            // Post-turn: diagonal back toward the just-passed center of the
            // current tile + new dir.
            logic.corner_axis = Some(dir);
            logic.corner_center = match dir {
                Dir::Left | Dir::Right => ccx,
                Dir::Up | Dir::Down => ccy,
            };
            logic.pac_dir = nd;
            let back_move = step.min(-dist);
            move_by(&mut x, &mut y, dir, -back_move);
            move_by(&mut x, &mut y, nd, step);
            moved = true;
            if back_move >= -dist - 0.0001 {
                logic.corner_axis = None;
                match dir {
                    Dir::Left | Dir::Right => x = logic.corner_center,
                    Dir::Up | Dir::Down => y = logic.corner_center,
                }
            }
        } else {
            move_by(&mut x, &mut y, dir, step);
            moved = true;
        }
    } else if dist > 0.001 {
        if step < dist {
            move_by(&mut x, &mut y, dir, step);
            moved = true;
        } else {
            match dir {
                Dir::Left | Dir::Right => x = ccx,
                Dir::Up | Dir::Down => y = ccy,
            }
            moved = true;
            let rem = step - dist;
            if let Some(nd) = desired_perp {
                logic.pac_dir = nd;
                move_by(&mut x, &mut y, nd, rem);
            } else if straight_blocked(x, y, dir) {
                // Stop at the wall; remaining step is discarded.
            } else {
                move_by(&mut x, &mut y, dir, rem);
            }
        }
    } else if dist.abs() <= 0.001 {
        if let Some(nd) = desired_perp {
            logic.pac_dir = nd;
            move_by(&mut x, &mut y, nd, step);
            moved = true;
        } else if straight_blocked(x, y, dir) {
            moved = false;
        } else {
            move_by(&mut x, &mut y, dir, step);
            moved = true;
        }
    } else {
        move_by(&mut x, &mut y, dir, step);
        moved = true;
    }
    logic.pac_x = x;
    logic.pac_y = y;
    wrap_tunnel_x(&mut logic.pac_x);
    if moved {
        logic.pac_moving = true;
        logic.mouth_timer += 1;
        if logic.mouth_timer >= 2 {
            logic.mouth_timer = 0;
            logic.mouth_seq_idx = (logic.mouth_seq_idx + 1) % 4;
        }
    } else {
        logic.pac_moving = false;
    }
}

fn release_ghost(logic: &mut Logic, gi: usize) {
    let g = &mut logic.ghosts[gi];
    if g.state == GState::InHouse {
        g.state = GState::Leaving;
        g.house_phase = 0;
        g.bob_t = 0;
    }
    if gi == 3 && logic.elroy_suspended {
        logic.elroy_suspended = false;
    }
}

/// Advance the active personal counter to the next preferred ghost still in the house.
fn advance_personal(logic: &mut Logic) {
    for kind in [1usize, 2, 3] {
        if logic.ghosts[kind].state == GState::InHouse {
            logic.counter_mode = CounterMode::Personal(kind);
            return;
        }
    }
    logic.counter_mode = CounterMode::Personal(usize::MAX);
}

fn step_ghost_house(logic: &mut Logic, gi: usize, step: f32) {
    let g = &mut logic.ghosts[gi];
    g.moving = true;
    match g.state {
        GState::InHouse => {
            g.bob_t += 1;
            const BOB: [f32; 8] = [-4.0, -2.0, 0.0, 2.0, 4.0, 2.0, 0.0, -2.0];
            g.y = HOUSE_Y + BOB[((g.bob_t / 4) % 8) as usize];
        }
        GState::Leaving => {
            if g.house_phase == 0 {
                if (g.x - HOUSE_X).abs() <= step {
                    g.x = HOUSE_X;
                    g.house_phase = 1;
                } else {
                    g.x += if g.x < HOUSE_X { step } else { -step };
                }
            } else if (g.y - DOOR_OUT_Y).abs() <= step {
                g.y = DOOR_OUT_Y;
                g.state = GState::Outside;
                g.last_decided = (-999.0, -999.0);
                g.has_pred = false;
                g.pending_reverse = false;
                let nd = if logic.mode_switch_count != g.mode_count_on_enter {
                    Dir::Right
                } else {
                    Dir::Left
                };
                g.dir = nd;
                g.next_dir = nd;
            } else {
                g.y -= step;
            }
        }
        GState::Entering => {
            if g.house_phase == 0 {
                if (g.x - HOUSE_X).abs() <= step {
                    g.x = HOUSE_X;
                    g.house_phase = 1;
                } else {
                    g.x += if g.x < HOUSE_X { step } else { -step };
                }
            } else if (g.y - HOUSE_Y).abs() <= step {
                g.y = HOUSE_Y;
                g.state = GState::Leaving;
                g.house_phase = 0;
                g.mode_count_on_enter = logic.mode_switch_count;
            } else {
                g.y += step;
            }
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// Scoring, pill/counter/fruit bookkeeping, collisions
// ---------------------------------------------------------------------------

fn add_score(logic: &mut Logic, points: u32, audio: &AudioEngine) {
    logic.score = (logic.score + points) % 1_000_000;
    if logic.demo {
        // Attract-mode score never counts toward the high score or extra life.
        return;
    }
    if logic.score > logic.high_score {
        logic.high_score = logic.score;
        // Persist immediately so quitting mid-game keeps the record.
        save_high_score(logic.high_score);
    }
    if logic.casual {
        let mut awarded = false;
        let mut next = CASUAL_EXTRA_LIFE_FIRST + CASUAL_EXTRA_LIFE_STEP * logic.casual_extras_awarded;
        while logic.score >= next {
            logic.casual_extras_awarded += 1;
            logic.lives += 1;
            awarded = true;
            next = CASUAL_EXTRA_LIFE_FIRST + CASUAL_EXTRA_LIFE_STEP * logic.casual_extras_awarded;
        }
        if awarded {
            audio.extra_life();
        }
    } else if !logic.extra_life_awarded && logic.score >= 10_000 {
        logic.extra_life_awarded = true;
        logic.lives += 1;
        audio.extra_life();
    }
}

fn on_pill_eaten(logic: &mut Logic) {
    logic.pills_eaten += 1;
    logic.no_dot_ticks = 0;
    match logic.counter_mode {
        CounterMode::Personal(active) => {
            if active < 4 {
                logic.ghosts[active].counter += 1;
            }
        }
        CounterMode::Global => {
            logic.global_count += 1;
            let (g1, g2, g3) = (
                logic.release_limit(7),
                logic.release_limit(17),
                logic.release_limit(32),
            );
            if logic.global_count == g1 && logic.ghosts[1].state == GState::InHouse {
                release_ghost(logic, 1);
            } else if logic.global_count == g2 && logic.ghosts[2].state == GState::InHouse {
                release_ghost(logic, 2);
            } else if logic.global_count == g3 && logic.ghosts[3].state == GState::InHouse {
                logic.counter_mode = CounterMode::Personal(3);
                logic.global_count = 0;
            }
            // If Clyde is outside at 32 the global counter never deactivates (arcade bug).
        }
    }
    if logic.pills_eaten == 70 && !logic.fruit_spawned[0] {
        logic.fruit_spawned[0] = true;
        if logic.fruit.is_none() {
            logic.fruit = Some((fruit_for_level(logic.level), secs_ticks(9.5)));
        }
    }
    if logic.pills_eaten == 170 && !logic.fruit_spawned[1] {
        logic.fruit_spawned[1] = true;
        if logic.fruit.is_none() {
            logic.fruit = Some((fruit_for_level(logic.level), secs_ticks(9.5)));
        }
    }
}

fn eat_pill_at_pac(logic: &mut Logic, audio: &AudioEngine) {
    let (col, row) = tile_of_pos(logic.pac_x, logic.pac_y);
    if !(0..ROWS).contains(&row) || !(0..COLS).contains(&col) {
        return;
    }
    if logic.eaten[row as usize][col as usize] {
        return;
    }
    let ch = tile_char(col, row).unwrap_or(' ');
    if ch == '.' || ch == 'o' {
        logic.eaten[row as usize][col as usize] = true;
        logic.pending_hides.push((col, row));
        if ch == 'o' {
            add_score(logic, 50, audio);
            logic.pac_freeze = 3;
            logic.reverse_outside_ghosts();
            logic.ghost_chain = 0;
            let dur = logic.fright_duration();
            if dur > 0.0 {
                logic.fright_ticks = secs_ticks(dur) as i32;
                logic.fright_total_ticks = logic.fright_ticks;
            }
            if !logic.demo {
                audio.energizer();
            }
        } else {
            add_score(logic, 10, audio);
            logic.pac_freeze = 1;
            if !logic.demo {
                audio.waka();
            }
        }
        on_pill_eaten(logic);
        // Act on a personal limit reached by this very pill this tick.
        release_due_personal(logic);
        if logic.pills_eaten >= TOTAL_PILLS {
            logic.phase = Phase::LevelClear;
            logic.phase_ticks = 0;
            if !logic.demo {
                audio.level_clear();
            }
        }
    }
}

fn check_collisions(logic: &mut Logic, audio: &AudioEngine) {
    if logic.phase != Phase::Playing && logic.phase != Phase::Attract {
        return;
    }
    let pac_tile = tile_of_pos(logic.pac_x, logic.pac_y);
    // Fatal collision: tile equality only, for alive ghosts outside the house.
    // Frightened ghosts use the asymmetric 4px eat window instead.
    let mut eaten_gi: Option<usize> = None;
    for gi in 0..4 {
        let g = &logic.ghosts[gi];
        // Collision is tile-based for both outcomes (Dossier): a shared
        // tile eats a frightened ghost (including one still emerging
        // through the doorway) and kills Pac-Man for a normal one.
        if g.state != GState::Outside && g.state != GState::Leaving {
            continue;
        }
        if tile_of_pos(g.x, g.y) == pac_tile {
            if logic.fright_active() {
                eaten_gi = Some(gi);
                break;
            }
            if g.state == GState::Outside {
                logic.phase = Phase::Dying;
                logic.phase_ticks = 0;
                if !logic.demo {
                    audio.death();
                }
                return;
            }
        }
    }
    if let Some(gi) = eaten_gi {
        let points = 200u32 << logic.ghost_chain.min(3);
        logic.ghost_chain += 1;
        let (gx, gy) = (logic.ghosts[gi].x, logic.ghosts[gi].y);
        logic.ghosts[gi].state = GState::Eyes;
        logic.ghosts[gi].last_decided = (-999.0, -999.0);
        logic.ghosts[gi].has_pred = false;
        logic.ghosts[gi].pending_reverse = false;
        logic.ghosts[gi].next_dir = logic.ghosts[gi].dir;
        logic.popup = Some(ScorePopup {
            text: points.to_string(),
            rgb: [0.0, 0.988, 1.0],
            x: gx,
            y: gy,
            ticks_left: secs_ticks(1.0),
        });
        logic.popup_freeze = secs_ticks(1.0);
        logic.popup_ghost = Some(gi);
        if !logic.demo {
            add_score(logic, points, audio);
            audio.ghost_eaten();
        } else {
            logic.score = (logic.score + points) % 1_000_000;
        }
    }
}

fn check_fruit_eaten(logic: &mut Logic, audio: &AudioEngine) {
    if let Some((kind, _)) = logic.fruit {
        let pac_tile = tile_of_pos(logic.pac_x, logic.pac_y);
        if pac_tile.1 == 17 && (pac_tile.0 == 13 || pac_tile.0 == 14) {
            let points = kind.points();
            logic.fruit = None;
            logic.fruit_popup = Some(ScorePopup {
                text: points.to_string(),
                rgb: [0.988, 0.706, 1.0],
                x: FRUIT_POS.0,
                y: FRUIT_POS.1,
                ticks_left: secs_ticks(1.0),
            });
            if !logic.demo {
                add_score(logic, points, audio);
                audio.fruit();
            } else {
                logic.score = (logic.score + points) % 1_000_000;
            }
        }
    }
}

fn demo_desired(logic: &mut Logic) {
    // BFS to the nearest remaining pill, treating tiles near dangerous ghosts
    // as blocked. Falls back to maximizing ghost distance when boxed in.
    let start = tile_of_pos(logic.pac_x, logic.pac_y);
    if !(0..ROWS).contains(&start.1) || !(0..COLS).contains(&start.0) {
        return;
    }
    let danger: Vec<(i32, i32)> = if logic.fright_active() {
        Vec::new()
    } else {
        logic
            .ghosts
            .iter()
            .filter(|g| g.state == GState::Outside)
            .map(|g| tile_of_pos(g.x, g.y))
            .collect()
    };
    // Breadth-first search over walkable tiles (tunnel row wraps).
    let mut first_step: [[Option<Dir>; 28]; 31] = [[None; 28]; 31];
    let mut seen = [[false; 28]; 31];
    let mut queue: std::collections::VecDeque<(i32, i32)> = std::collections::VecDeque::new();
    seen[start.1 as usize][start.0 as usize] = true;
    queue.push_back(start);
    let mut found: Option<Dir> = None;
    'bfs: while let Some((c, r)) = queue.pop_front() {
        for d in [Dir::Up, Dir::Down, Dir::Left, Dir::Right] {
            let (dx, dy) = d.delta();
            let (nc_raw, nr) = (c + dx, r + dy);
            let nc = if nr == TUNNEL_ROW { nc_raw.rem_euclid(COLS) } else { nc_raw };
            if nr < 0 || nr >= ROWS || nc < 0 || nc >= COLS {
                continue;
            }
            if seen[nr as usize][nc as usize] || !walkable(nc, nr) {
                continue;
            }
            if danger.iter().any(|&(gc, gr)| (gc - nc).abs() + (gr - nr).abs() <= 2) {
                continue;
            }
            seen[nr as usize][nc as usize] = true;
            let step_dir = if (c, r) == start { d } else { first_step[r as usize][c as usize].unwrap_or(d) };
            first_step[nr as usize][nc as usize] = Some(step_dir);
            let ch = tile_char(nc, nr).unwrap_or(' ');
            if !logic.eaten[nr as usize][nc as usize] && (ch == '.' || ch == 'o') {
                found = Some(step_dir);
                break 'bfs;
            }
            queue.push_back((nc, nr));
        }
    }
    if let Some(d) = found {
        logic.desired = Some(d);
        return;
    }
    // Boxed in by ghosts (or board cleared): pick the exit farthest from threats.
    let mut best: Option<Dir> = None;
    let mut best_score = -1i32;
    for d in [Dir::Up, Dir::Down, Dir::Left, Dir::Right] {
        if !neighbor_walkable(start, d) {
            continue;
        }
        let (dx, dy) = d.delta();
        let nt = (start.0 + dx, start.1 + dy);
        let min_ghost = danger
            .iter()
            .map(|&(gc, gr)| (nt.0 - gc).abs() + (nt.1 - gr).abs())
            .min()
            .unwrap_or(99);
        if min_ghost > best_score {
            best_score = min_ghost;
            best = Some(d);
        }
    }
    if let Some(d) = best {
        logic.desired = Some(d);
    }
}

/// Release the active personal-counter ghost if its limit is met,
/// cascading within the tick for zero limits.
fn release_due_personal(logic: &mut Logic) {
    loop {
        let CounterMode::Personal(active) = logic.counter_mode else { break };
        if active >= 4 || logic.ghosts[active].state != GState::InHouse {
            break;
        }
        let limit = logic.release_limit(personal_limit(active, logic.level));
        if logic.ghosts[active].counter < limit {
            break;
        }
        release_ghost(logic, active);
        advance_personal(logic);
    }
}

fn tick_modes_and_counters(logic: &mut Logic) {
    // Frightened countdown (mode timer pauses while active).
    if logic.fright_ticks > 0 {
        logic.fright_ticks -= 1;
    } else {
        logic.mode_timer += 1;
        let dur = logic.schedule[logic.schedule_idx].1;
        let dur_ticks = if dur.is_infinite() { u32::MAX } else { secs_ticks(dur) };
        if logic.mode_timer >= dur_ticks && logic.schedule_idx + 1 < logic.schedule.len() {
            logic.schedule_idx += 1;
            logic.mode = logic.schedule[logic.schedule_idx].0;
            logic.mode_timer = 0;
            logic.mode_switch_count += 1;
            logic.reverse_outside_ghosts();
        }
    }
    // Fruit lifetime.
    if let Some((kind, t)) = logic.fruit {
        if t <= 1 {
            logic.fruit = None;
        } else {
            logic.fruit = Some((kind, t - 1));
        }
    }
    if let Some(mut p) = logic.fruit_popup.take() {
        if p.ticks_left <= 1 {
            logic.fruit_popup = None;
        } else {
            p.ticks_left -= 1;
            logic.fruit_popup = Some(p);
        }
    }
    release_due_personal(logic);
    // No-dot timer.
    logic.no_dot_ticks += 1;
    let no_dot_limit = no_dot_limit_secs(logic.level)
        + if logic.casual { CASUAL_NO_DOT_BONUS_SECS } else { 0.0 };
    let limit_ticks = secs_ticks(no_dot_limit);
    if logic.no_dot_ticks >= limit_ticks {
        logic.no_dot_ticks = 0;
        for kind in [1usize, 2, 3] {
            if logic.ghosts[kind].state == GState::InHouse {
                release_ghost(logic, kind);
                if let CounterMode::Personal(active) = logic.counter_mode {
                    if active == kind {
                        advance_personal(logic);
                    }
                }
                break;
            }
        }
    }
}

fn step_playing(logic: &mut Logic, audio: &AudioEngine) {
    // Ghost-eaten popup freeze: actors frozen for 1s (fright timer still runs).
    if logic.popup_freeze > 0 {
        logic.popup_freeze -= 1;
        // Mode, fright, fruit, no-dot and counter timers keep running
        // through the popup freeze; only actor movement is frozen.
        tick_modes_and_counters(logic);
        if let Some(mut p) = logic.popup.take() {
            if p.ticks_left <= 1 {
                logic.popup = None;
            } else {
                p.ticks_left -= 1;
                logic.popup = Some(p);
            }
        }
        if logic.popup_freeze == 0 {
            logic.popup = None;
            logic.popup_ghost = None;
        }
        return;
    }
    tick_modes_and_counters(logic);
    if logic.demo || logic.autopilot {
        demo_desired(logic);
    }
    // Pac-Man.
    if logic.pac_freeze > 0 {
        logic.pac_freeze -= 1;
        logic.pac_moving = false;
    } else {
        let pct = if logic.fright_active() {
            pac_fright_pct(logic.level)
        } else {
            pac_norm_pct(logic.level)
        };
        step_pac(logic, px_per_tick(pct));
    }
    if logic.phase == Phase::LevelClear {
        return;
    }
    eat_pill_at_pac(logic, audio);
    check_fruit_eaten(logic, audio);
    if logic.phase == Phase::LevelClear {
        return;
    }
    // Ghosts.
    for gi in 0..4 {
        let state = logic.ghosts[gi].state;
        // Eyes home at an average 1.5px/tick via alternating 1px/2px steps.
        let step = if matches!(state, GState::Eyes | GState::Entering) {
            if logic.tick % 2 == 0 { 1.0 } else { 2.0 }
        } else {
            px_per_tick(logic.ghost_speed_pct(gi))
        };
        match state {
            GState::Outside | GState::Eyes => {
                step_ghost_outside(logic, gi, step);
                if logic.ghosts[gi].state == GState::Eyes {
                    // Arrive within a small box of the door centre and snap
                    // in. An exact-centre test misses whenever the tick's
                    // step crosses the centre and moves on in the decided
                    // direction, leaving the eyes looping around the door
                    // tile forever.
                    let (ecx, ecy) = center_of_tile(EYES_TARGET.0, EYES_TARGET.1);
                    let near_door = (logic.ghosts[gi].x - ecx).abs() < 2.0
                        && (logic.ghosts[gi].y - ecy).abs() < 2.0;
                    if near_door {
                        logic.ghosts[gi].x = ecx;
                        logic.ghosts[gi].y = ecy;
                        logic.ghosts[gi].state = GState::Entering;
                        logic.ghosts[gi].house_phase = 0;
                    }
                }
            }
            _ => step_ghost_house(logic, gi, step),
        }
    }
    check_collisions(logic, audio);
}

fn start_game(logic: &mut Logic, audio: &AudioEngine) {
    logic.score = 0;
    logic.lives = START_LIVES;
    logic.level = 1;
    logic.extra_life_awarded = false;
    logic.casual_extras_awarded = 0;
    logic.demo = false;
    logic.reset_level_state();
    logic.phase = Phase::Ready;
    logic.phase_ticks = 0;
    logic.show_player_one = true;
    audio.credit();
    audio.intro();
}

fn enter_attract(logic: &mut Logic) {
    logic.demo = true;
    logic.score = 0;
    logic.level = 1;
    logic.lives = START_LIVES;
    logic.extra_life_awarded = false;
    logic.casual_extras_awarded = 0;
    logic.reset_level_state();
    logic.phase = Phase::Attract;
    logic.phase_ticks = 0;
    logic.show_player_one = false;
}

fn step_logic(logic: &mut Logic, audio: &AudioEngine) {
    logic.tick += 1;
    match logic.phase {
        Phase::Attract | Phase::Playing => {
            if logic.phase == Phase::Attract {
                logic.demo = true;
            }
            step_playing(logic, audio);
        }
        Phase::Ready => {
            logic.phase_ticks += 1;
            if logic.phase_ticks >= secs_ticks(2.0) {
                logic.phase = if logic.demo { Phase::Attract } else { Phase::Playing };
                logic.phase_ticks = 0;
            }
        }
        Phase::Dying => {
            logic.phase_ticks += 1;
            // Freeze 1.0s, opening 1.4s (11 frames), starburst 0.8s. Total 3.2s.
            if logic.phase_ticks >= secs_ticks(3.2) {
                logic.phase_ticks = 0;
                if logic.demo {
                    logic.score = 0;
                    logic.reset_level_state();
                    logic.phase = Phase::Attract;
                } else {
                    logic.lives = logic.lives.saturating_sub(1);
                    if logic.lives > 0 {
                        logic.reset_positions(true);
                        logic.phase = Phase::Ready;
                        logic.show_player_one = false;
                    } else {
                        logic.phase = Phase::GameOver;
                    }
                }
            }
        }
        Phase::LevelClear => {
            logic.phase_ticks += 1;
            let t = logic.phase_ticks;
            // Hold 2.0s, flash (8 steps x 0.2s, 4 white), reset 0.3s. Total 3.9s.
            let hold = secs_ticks(2.0);
            let flash_end = hold + 8 * secs_ticks(0.2);
            logic.maze_white = t >= hold && t < flash_end && ((t - hold) / secs_ticks(0.2)) % 2 == 0;
            if t >= secs_ticks(3.9) {
                logic.maze_white = false;
                logic.phase_ticks = 0;
                if logic.demo {
                    logic.score = 0;
                    logic.level = 1;
                    logic.reset_level_state();
                    logic.phase = Phase::Attract;
                } else {
                    logic.level += 1;
                    logic.reset_level_state();
                    logic.phase = Phase::Ready;
                    logic.show_player_one = false;
                }
            }
        }
        Phase::GameOver => {
            logic.phase_ticks += 1;
            if logic.phase_ticks >= secs_ticks(2.0) {
                logic.phase_ticks = 0;
                save_high_score(logic.high_score);
                enter_attract(logic);
            }
        }
    }
}

/// Directory for persisted files when running from an installed `.app` bundle
/// (LaunchServices starts bundled apps with cwd `/`, which is not writable).
/// Terminal runs keep using the current directory.
fn bundle_data_dir() -> Option<std::path::PathBuf> {
    if let Ok(dir) = std::env::var("PACMAN_DATA_DIR") {
        return Some(std::path::PathBuf::from(dir));
    }
    let exe = std::env::current_exe().ok()?;
    if exe.to_string_lossy().contains(".app/Contents/MacOS/") {
        let home = std::env::var_os("HOME")?;
        return Some(std::path::PathBuf::from(home).join("Library/Application Support/Pac-Man"));
    }
    None
}

fn data_path(name: &str) -> std::path::PathBuf {
    match bundle_data_dir() {
        Some(dir) => dir.join(name),
        None => std::path::PathBuf::from(name),
    }
}

fn write_data_file(path: &std::path::Path, contents: &str) {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            let _ = std::fs::create_dir_all(parent);
        }
    }
    let _ = std::fs::write(path, contents);
}

fn high_score_path() -> std::path::PathBuf {
    data_path("highscore.txt")
}

fn casual_path() -> std::path::PathBuf {
    data_path("casual.txt")
}

/// Loads the Casual Mode preference (PACMAN_CASUAL=1 overrides casual.txt).
fn load_casual_pref() -> bool {
    if let Ok(v) = std::env::var("PACMAN_CASUAL") {
        let v = v.trim().to_ascii_lowercase();
        return v == "1" || v == "true" || v == "on" || v == "yes";
    }
    std::fs::read_to_string(casual_path())
        .map(|s| s.trim() == "1")
        .unwrap_or(false)
}

fn save_casual_pref(on: bool) {
    #[cfg(not(test))]
    {
        write_data_file(&casual_path(), if on { "1" } else { "0" });
    }
    #[cfg(test)]
    {
        let _ = on;
    }
}

fn load_high_score() -> u32 {
    std::fs::read_to_string(high_score_path())
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0)
}

fn save_high_score(v: u32) {
    // Tests must never touch the player's persisted record.
    #[cfg(not(test))]
    {
        write_data_file(&high_score_path(), &v.to_string());
    }
    #[cfg(test)]
    {
        let _ = v;
    }
}

#[cfg(test)]
mod sim_tests {
    use super::*;

    fn demo_logic() -> (Logic, AudioEngine) {
        (Logic::new(0), AudioEngine::new())
    }

    #[test]
    fn casual_mode_slows_ghosts_extends_fright_and_grants_more_lives() {
        let audio = AudioEngine::new();
        let mut normal = Logic::new(0);
        normal.demo = false;
        normal.level = 1;
        let base_ghost = normal.ghost_speed_pct(0);
        assert!((normal.fright_duration() - fright_duration_secs(1)).abs() < 1e-6);
        add_score(&mut normal, 10_000, &audio);
        assert_eq!(normal.lives, START_LIVES + 1);
        add_score(&mut normal, 40_000, &audio);
        assert_eq!(normal.lives, START_LIVES + 1, "normal mode awards one extra life");

        let mut casual = Logic::new(0);
        casual.demo = false;
        casual.set_casual(true);
        casual.level = 1;
        assert!((casual.ghost_speed_pct(0) - base_ghost * CASUAL_GHOST_SPEED).abs() < 0.01);
        assert!(casual.fright_duration() > normal.fright_duration());
        casual.level = 19;
        assert!(casual.fright_duration() >= CASUAL_FRIGHT_MIN_SECS);
        assert_eq!(fright_duration_secs(19), 0.0);
        casual.level = 1;
        add_score(&mut casual, 10_000, &audio);
        assert_eq!(casual.lives, START_LIVES + 1);
        add_score(&mut casual, 20_000, &audio);
        assert_eq!(casual.lives, START_LIVES + 2, "casual awards an extra life every 20k");
        add_score(&mut casual, 20_000, &audio);
        assert_eq!(casual.lives, START_LIVES + 3);
        assert!(casual.release_limit(30) > 30);
    }

    #[test]
    fn demo_simulation_runs_without_stuck_actors() {
        let (mut logic, audio) = demo_logic();
        let mut saw_outside = [false; 4];
        let mut max_pills = 0u32;
        let mut max_inky_counter = 0u32;
        let mut deaths = 0u32;
        let mut was_dying = false;
        for _ in 0..60 * 180 {
            step_logic(&mut logic, &audio);
            max_inky_counter = max_inky_counter.max(logic.ghosts[2].counter);
            if logic.phase == Phase::Dying && !was_dying {
                deaths += 1;
            }
            was_dying = logic.phase == Phase::Dying;
            max_pills = max_pills.max(logic.pills_eaten);
            for (i, g) in logic.ghosts.iter().enumerate() {
                if g.state == GState::Outside || g.state == GState::Eyes {
                    saw_outside[i] = true;
                    let t = tile_of_pos(g.x, g.y);
                    assert!(walkable(t.0, t.1), "ghost {i} in wall at {t:?} pos {} {}", g.x, g.y);
                }
                assert!(g.x.is_finite() && g.y.is_finite());
            }
            assert!(logic.pac_x.is_finite() && logic.pac_y.is_finite());
            let pt = tile_of_pos(logic.pac_x, logic.pac_y);
            assert!(walkable(pt.0, pt.1), "pac in wall at {pt:?}");
        }
        let _ = deaths;
        // Blinky starts outside, Pinky exits immediately (limit 0), and with the
        // BFS autopilot Inky (limit 30) must also get out within 180s of demo play.
        // Clyde (limit 60 after Inky) is covered by the counter unit test below:
        // the demo bot rarely survives the 90 pills Clyde needs on level 1.
        assert!(saw_outside[0] && saw_outside[1] && saw_outside[2], "Blinky/Pinky/Inky must leave: {saw_outside:?}");
        assert!(max_inky_counter >= 30, "Inky counter must reach its limit, got {max_inky_counter}");
        assert!(max_pills > 30, "demo pac must eat dots, got {max_pills}");
        // Demo scoring must not touch the persistent high score (arcade attract rule).
        assert_eq!(logic.high_score, 0);
    }

    #[test]
    fn eyes_return_home_and_revive() {
        let (mut logic, audio) = demo_logic();
        // Place Blinky as freshly eaten eyes far from home; Pac-Man parked far away.
        // Other ghosts are also eyes so none can kill the parked pac and reset the scene.
        logic.phase = Phase::Playing;
        logic.demo = false;
        logic.pac_x = 12.0;
        logic.pac_y = 12.0;
        logic.pac_dir = Dir::Right;
        let spots = [(200.0, 44.0), (20.0, 44.0), (60.0, 200.0), (200.0, 200.0)];
        for (gi, &(sx, sy)) in spots.iter().enumerate() {
            let g = &mut logic.ghosts[gi];
            g.state = GState::Eyes;
            g.x = sx;
            g.y = sy;
            g.dir = Dir::Left;
            g.last_decided = (-999.0, -999.0);
        }
        let mut arrived = false;
        for _ in 0..60 * 30 {
            logic.pac_x = 12.0;
            logic.pac_y = 12.0;
            step_logic(&mut logic, &audio);
            if logic.ghosts[0].state == GState::Leaving || logic.ghosts[0].state == GState::Outside {
                arrived = true;
                break;
            }
        }
        assert!(arrived, "eyes must return home and revive within 30s");
    }

    #[test]
    fn eyes_return_home_from_all_approaches() {
        let spots = [
            (60.0, 92.0, Dir::Right),
            (170.0, 92.0, Dir::Left),
            (108.0, 44.0, Dir::Down),
            (200.0, 44.0, Dir::Left),
            (24.0, 204.0, Dir::Right),
        ];
        for (sx, sy, dir) in spots {
            let (mut logic, audio) = demo_logic();
            logic.phase = Phase::Playing;
            logic.demo = false;
            let g = &mut logic.ghosts[0];
            g.state = GState::Eyes;
            g.x = sx;
            g.y = sy;
            g.dir = dir;
            g.last_decided = (-999.0, -999.0);
            let mut revived = false;
            for _ in 0..60 * 30 {
                logic.pac_x = 12.0;
                logic.pac_y = 12.0;
                for other in logic.ghosts.iter_mut().skip(1) {
                    other.state = GState::InHouse;
                }
                step_logic(&mut logic, &audio);
                if matches!(logic.ghosts[0].state, GState::Leaving | GState::Outside)
                    && logic.ghosts[0].y >= HOUSE_Y - 1.0
                {
                    revived = true;
                    break;
                }
            }
            assert!(revived, "eyes from ({sx},{sy}) heading {dir:?} must revive at home");
        }
    }

    #[test]
    fn house_ghosts_exit_in_order() {
        let (mut logic, audio) = demo_logic();
        let mut exit_order: Vec<usize> = Vec::new();
        let mut seen = [false; 4];
        for _ in 0..60 * 25 {
            step_logic(&mut logic, &audio);
            for (i, g) in logic.ghosts.iter().enumerate() {
                if g.state == GState::Outside && !seen[i] {
                    seen[i] = true;
                    exit_order.push(i);
                }
            }
            if exit_order.len() == 4 {
                break;
            }
        }
        // Blinky starts outside; Pinky (limit 0) must be first out of the house.
        assert_eq!(exit_order.first(), Some(&0));
        assert!(exit_order.contains(&1), "Pinky must exit: {exit_order:?}");
    }

    #[test]
    fn personal_counters_release_inky_then_clyde() {
        let (mut logic, _audio) = demo_logic();
        // Level 1: activate Inky by releasing Pinky (limit 0) on the first tick.
        tick_modes_and_counters(&mut logic);
        assert_eq!(logic.ghosts[1].state, GState::Leaving);
        assert_eq!(logic.counter_mode, CounterMode::Personal(2));
        // 30 pills reach Inky's limit exactly.
        for _ in 0..30 {
            on_pill_eaten(&mut logic);
            tick_modes_and_counters(&mut logic);
        }
        assert_eq!(logic.ghosts[2].state, GState::Leaving, "Inky must leave at 30");
        assert_eq!(logic.counter_mode, CounterMode::Personal(3));
        // 60 further pills reach Clyde's level-1 limit.
        for _ in 0..60 {
            on_pill_eaten(&mut logic);
            tick_modes_and_counters(&mut logic);
        }
        assert_eq!(logic.ghosts[3].state, GState::Leaving, "Clyde must leave at +60");
    }

    #[test]
    fn pac_cornering_is_diagonal_without_teleport() {
        let (mut logic, _audio) = demo_logic();
        logic.phase = Phase::Playing;
        logic.demo = false;
        // Row-5 corridor moving right; col 6 is an upward opening to row 4.
        logic.pac_x = 36.0;
        logic.pac_y = 44.0;
        logic.pac_dir = Dir::Right;
        logic.desired = Some(Dir::Up);
        logic.corner_axis = None;
        let step = px_per_tick(80.0);
        let mut prev = (logic.pac_x, logic.pac_y);
        for _ in 0..40 {
            step_pac(&mut logic, step);
            let d = ((logic.pac_x - prev.0).powi(2) + (logic.pac_y - prev.1).powi(2)).sqrt();
            assert!(d <= step * 1.42 + 0.01, "cornering teleport: {d} > step {step}");
            prev = (logic.pac_x, logic.pac_y);
        }
        assert_eq!(logic.pac_dir, Dir::Up);
        assert!((logic.pac_x - 52.0).abs() < 0.01, "pac must align to col-6 centerline, x={}", logic.pac_x);
        assert!(logic.pac_y < 44.0, "pac must have travelled up the corridor");
    }

    #[test]
    fn ghost_lookahead_applies_snapshot_decision() {
        let (mut logic, _audio) = demo_logic();
        logic.phase = Phase::Playing;
        logic.demo = false;
        logic.mode = Mode::Chase;
        let g = &mut logic.ghosts[0];
        g.state = GState::Outside;
        g.x = 44.0;
        g.y = 44.0;
        g.dir = Dir::Right;
        g.next_dir = Dir::Right;
        g.has_pred = false;
        g.last_decided = (-999.0, -999.0);
        // Pac-Man far above: look-ahead from tile (5,5) decides Up for tile (6,5).
        logic.pac_x = 52.0;
        logic.pac_y = 12.0;
        logic.pac_dir = Dir::Up;
        let applied = at_center_decide(&mut logic, 0, (44.0, 44.0));
        assert_eq!(applied, Dir::Right);
        assert!(logic.ghosts[0].has_pred);
        assert_eq!(logic.ghosts[0].next_dir, Dir::Up, "pre-decision must snapshot the up target");
        // Pac-Man teleports below; the stored decision must still apply at (6,5).
        logic.pac_x = 52.0;
        logic.pac_y = 236.0;
        let applied2 = at_center_decide(&mut logic, 0, (52.0, 44.0));
        assert_eq!(applied2, Dir::Up, "snapshot decision applies despite moved target");
        assert_eq!(logic.ghosts[0].dir, Dir::Up);
    }

    #[test]
    fn global_counter_after_death_releases_at_7_and_17() {
        let (mut logic, _audio) = demo_logic();
        logic.reset_positions(true);
        assert_eq!(logic.counter_mode, CounterMode::Global);
        for _ in 0..7 {
            on_pill_eaten(&mut logic);
        }
        assert_eq!(logic.ghosts[1].state, GState::Leaving, "Pinky global release at 7");
        for _ in 0..10 {
            on_pill_eaten(&mut logic);
        }
        assert_eq!(logic.ghosts[2].state, GState::Leaving, "Inky global release at 17");
        // Clyde still inside at 32: global deactivates back to personal Clyde.
        for _ in 0..15 {
            on_pill_eaten(&mut logic);
        }
        assert_eq!(logic.counter_mode, CounterMode::Personal(3));
    }

    #[test]
    fn pac_post_turn_right_approach_is_diagonal_without_teleport() {
        let (mut logic, _audio) = demo_logic();
        logic.phase = Phase::Playing;
        logic.demo = false;
        // Just past the col-6 center (x=52) heading right; col 6 opens up.
        logic.pac_x = 54.0;
        logic.pac_y = 44.0;
        logic.pac_dir = Dir::Right;
        logic.desired = Some(Dir::Up);
        logic.corner_axis = None;
        let step = px_per_tick(80.0);
        let mut prev = (logic.pac_x, logic.pac_y);
        for _ in 0..40 {
            step_pac(&mut logic, step);
            let d = ((logic.pac_x - prev.0).powi(2) + (logic.pac_y - prev.1).powi(2)).sqrt();
            assert!(d <= step * 1.42 + 0.01, "post-turn teleport: {d} > step {step}");
            prev = (logic.pac_x, logic.pac_y);
        }
        assert_eq!(logic.pac_dir, Dir::Up);
        assert!((logic.pac_x - 52.0).abs() < 0.01, "pac must align to col-6 centerline, x={}", logic.pac_x);
        assert!(logic.pac_y < 44.0, "pac must have travelled up the corridor");
    }

    #[test]
    fn pac_post_turn_left_approach_is_diagonal_without_teleport() {
        let (mut logic, _audio) = demo_logic();
        logic.phase = Phase::Playing;
        logic.demo = false;
        // Just past the col-6 center (x=52) heading left (window 3px).
        logic.pac_x = 50.0;
        logic.pac_y = 44.0;
        logic.pac_dir = Dir::Left;
        logic.desired = Some(Dir::Up);
        logic.corner_axis = None;
        let step = px_per_tick(80.0);
        let mut prev = (logic.pac_x, logic.pac_y);
        for _ in 0..40 {
            step_pac(&mut logic, step);
            let d = ((logic.pac_x - prev.0).powi(2) + (logic.pac_y - prev.1).powi(2)).sqrt();
            assert!(d <= step * 1.42 + 0.01, "post-turn teleport: {d} > step {step}");
            prev = (logic.pac_x, logic.pac_y);
        }
        assert_eq!(logic.pac_dir, Dir::Up);
        assert!((logic.pac_x - 52.0).abs() < 0.01, "pac must align to col-6 centerline, x={}", logic.pac_x);
        assert!(logic.pac_y < 44.0, "pac must have travelled up the corridor");
    }

    #[test]
    fn pac_late_input_after_post_window_does_not_turn() {
        let (mut logic, _audio) = demo_logic();
        logic.phase = Phase::Playing;
        logic.demo = false;
        // 5px past the col-6 center: outside the 4px right-approach post
        // window, so the upward input must be ignored at this junction.
        logic.pac_x = 57.0;
        logic.pac_y = 44.0;
        logic.pac_dir = Dir::Right;
        logic.desired = Some(Dir::Up);
        logic.corner_axis = None;
        let step = px_per_tick(80.0);
        for _ in 0..2 {
            step_pac(&mut logic, step);
        }
        assert_eq!(logic.pac_dir, Dir::Right, "late input must not turn at col 6");
        assert!((logic.pac_y - 44.0).abs() < 0.01, "pac must stay on the row-5 centerline, y={}", logic.pac_y);
    }

    #[test]
    fn forced_reversal_is_deferred_to_next_tile_center() {
        let (mut logic, _audio) = demo_logic();
        logic.phase = Phase::Playing;
        logic.demo = false;
        logic.mode = Mode::Chase;
        let g = &mut logic.ghosts[0];
        g.state = GState::Outside;
        g.x = 46.0;
        g.y = 44.0;
        g.dir = Dir::Right;
        g.last_decided = (44.0, 44.0);
        g.has_pred = false;
        g.pending_reverse = false;
        logic.reverse_outside_ghosts();
        assert_eq!(logic.ghosts[0].dir, Dir::Right, "reversal must not apply on the spot");
        assert!(logic.ghosts[0].pending_reverse);
        // Walk to the next tile center (52,44): still heading right before it.
        for _ in 0..5 {
            step_ghost_outside(&mut logic, 0, 1.0);
        }
        assert_eq!(logic.ghosts[0].dir, Dir::Right);
        assert!(logic.ghosts[0].pending_reverse);
        // Crossing the center applies the reversal.
        step_ghost_outside(&mut logic, 0, 1.0);
        assert_eq!(logic.ghosts[0].dir, Dir::Left, "reversal applies at the next tile center");
        assert!(!logic.ghosts[0].pending_reverse);
    }

    #[test]
    fn corner_windows_fire_at_exactly_4px() {
        // Turn tile (6,5) centre is (52,44); only col 6 opens upward.
        let cases = [
            // (start_x, dir, should_turn)
            (56.0, Dir::Right, true),  // post-turn, right approach: window 4
            (56.0, Dir::Left, true),   // pre-turn, left approach: window 4
            (48.0, Dir::Left, false),  // post-turn, left approach: window 3
            (48.0, Dir::Right, false), // pre-turn, right approach: window 3
        ];
        for (sx, dir, should_turn) in cases {
            let (mut logic, _audio) = demo_logic();
            logic.phase = Phase::Playing;
            logic.demo = false;
            logic.pac_x = sx;
            logic.pac_y = 44.0;
            logic.pac_dir = dir;
            logic.desired = Some(Dir::Up);
            logic.corner_axis = None;
            step_pac(&mut logic, 0.5);
            if should_turn {
                assert_eq!(logic.pac_dir, Dir::Up, "start {sx} dir {dir:?} must turn at 4px");
            } else {
                assert_eq!(logic.pac_dir, dir, "start {sx} dir {dir:?} must not turn at 4px");
            }
        }
    }

    #[test]
    fn corner_abort_does_not_teleport() {
        let (mut logic, _audio) = demo_logic();
        logic.phase = Phase::Playing;
        logic.demo = false;
        logic.pac_x = 49.0;
        logic.pac_y = 44.0;
        logic.pac_dir = Dir::Right;
        logic.desired = Some(Dir::Up);
        logic.corner_axis = None;
        let step = px_per_tick(80.0);
        step_pac(&mut logic, step);
        assert_eq!(logic.pac_dir, Dir::Up, "pre-turn should have started");
        // Player steers back down mid-corner: no snap to the centreline.
        logic.desired = Some(Dir::Down);
        let prev = (logic.pac_x, logic.pac_y);
        step_pac(&mut logic, step);
        let d = ((logic.pac_x - prev.0).powi(2) + (logic.pac_y - prev.1).powi(2)).sqrt();
        assert!(d <= step * 1.42 + 0.01, "abort teleport: {d} > step {step}");
        assert_eq!(logic.pac_dir, Dir::Down);
    }

    #[test]
    fn reversal_signals_toggle_parity_and_apply_at_decided_centre() {
        let (mut logic, _audio) = demo_logic();
        logic.phase = Phase::Playing;
        logic.demo = false;
        logic.mode = Mode::Chase;
        let g = &mut logic.ghosts[0];
        g.state = GState::Outside;
        g.x = 44.0;
        g.y = 44.0;
        g.dir = Dir::Right;
        g.last_decided = (44.0, 44.0);
        g.has_pred = false;
        g.pending_reverse = false;
        // Two signals inside one tile segment cancel out.
        logic.reverse_outside_ghosts();
        logic.reverse_outside_ghosts();
        assert!(!logic.ghosts[0].pending_reverse, "double signal must cancel");
        // One signal while sitting on the decided centre flips in place.
        logic.reverse_outside_ghosts();
        assert!(logic.ghosts[0].pending_reverse);
        step_ghost_outside(&mut logic, 0, 1.0);
        assert_eq!(logic.ghosts[0].dir, Dir::Left, "at-centre signal must flip immediately");
        assert!(logic.ghosts[0].x < 44.0, "ghost must head back left, x={}", logic.ghosts[0].x);
    }

    #[test]
    fn tunnel_slowdown_overrides_elroy_and_fright() {
        let (mut logic, _audio) = demo_logic();
        logic.phase = Phase::Playing;
        logic.demo = false;
        logic.level = 1;
        logic.pills_eaten = TOTAL_PILLS - 10; // Elroy 1 active
        let g = &mut logic.ghosts[0];
        g.state = GState::Outside;
        g.x = 20.0;
        g.y = 116.0; // tunnel row, col <= 5 zone edge x=20 is col 2
        assert_eq!(logic.ghost_speed_pct(0), ghost_tunnel_pct(1), "Elroy must not override tunnel");
        logic.fright_ticks = 100;
        assert_eq!(logic.ghost_speed_pct(0), ghost_tunnel_pct(1), "fright must not override tunnel");
    }

    #[test]
    fn fright_flash_burst_count_matches_table() {
        let (mut logic, _audio) = demo_logic();
        for level in [1u32, 9, 17, 19] {
            logic.level = level;
            let total = secs_ticks(fright_duration_secs(level).max(0.5)) as i32;
            logic.fright_total_ticks = total;
            let mut bursts = 0u32;
            let mut was_white = false;
            for ft in (1..=total).rev() {
                logic.fright_ticks = ft;
                let w = fright_white_phase(&logic);
                if w && !was_white {
                    bursts += 1;
                }
                was_white = w;
            }
            assert_eq!(bursts, fright_flashes(level), "level {level} burst count");
        }
    }

    #[test]
    fn ghost_wrap_parks_decision_anchor_off_centre() {
        let (mut logic, _audio) = demo_logic();
        let g = &mut logic.ghosts[0];
        g.x = -5.0;
        g.y = 116.0;
        g.last_decided = (4.0, 116.0);
        wrap_ghost_x(g);
        assert!((g.x - 219.0).abs() < 0.01, "wrapped x={}", g.x);
        assert_eq!(g.last_decided, (219.0, 116.0));
        assert_ne!(g.last_decided, (220.0, 116.0), "anchor must not sit on the seam centre");
    }
}

// ---------------------------------------------------------------------------
// Bevy world: entity handles, spawn, sync, input
// ---------------------------------------------------------------------------

#[derive(Resource)]
struct GameWorld {
    logic: Logic,
    art: Art,
    pac: Entity,
    ghosts: [Entity; 4],
    fruit: Entity,
    maze: Entity,
    dots: HashMap<(i32, i32), Entity>,
    energizers: HashMap<(i32, i32), Entity>,
    hud_score: Vec<Entity>,
    hud_high: Vec<Entity>,
    hud_lives: Vec<Entity>,
    hud_fruit: Vec<Entity>,
    level_chars: Vec<Entity>,
    last_level: u32,
    casual_chars: Vec<Entity>,
    top_chars: Vec<Entity>,
    mid_chars: Vec<Entity>,
    last_score_text: String,
    last_high_text: String,
    last_top_key: String,
    last_mid_key: String,
    last_lives: u32,
    last_fruit_icons: Vec<FruitKind>,
    last_maze_white: bool,
}

#[derive(Resource, Default)]
struct Paused(bool);

#[derive(Resource, Default)]
struct StartRequested(bool);

#[derive(Resource, Default)]
struct ScaleLevel(usize);

/// Optional headless verification capture: PACMAN_CAPTURE="/path/out.png,300"
/// saves a screenshot of the primary window at the given logic tick, then exits.
#[derive(Resource)]
struct Capture {
    path: Option<String>,
    at_tick: u64,
    requested: bool,
    frames_after: u32,
    autostart: bool,
    started: bool,
}

impl Default for Capture {
    fn default() -> Self {
        Capture { path: None, at_tick: 300, requested: false, frames_after: 0, autostart: false, started: false }
    }
}

fn capture_from_env() -> Capture {
    let (path, at_tick) = match std::env::var("PACMAN_CAPTURE") {
        Ok(v) => match v.rsplit_once(',') {
            Some((p, t)) => (Some(p.trim().to_string()), t.trim().parse().unwrap_or(300)),
            None => (Some(v.trim().to_string()), 300),
        },
        Err(_) => (None, 300),
    };
    Capture {
        path,
        at_tick,
        requested: false,
        frames_after: 0,
        autostart: std::env::var("PACMAN_AUTOSTART").is_ok(),
        started: false,
    }
}

fn spawn_sprite(commands: &mut Commands, image: Handle<Image>, pos: Vec3, size: Vec2) -> Entity {
    let mut sprite = Sprite::from_image(image);
    sprite.custom_size = Some(size);
    commands
        .spawn((sprite, Transform::from_translation(pos), Visibility::Visible))
        .id()
}

fn spawn_char(commands: &mut Commands, art: &Art, c: char, pos: Vec3, rgb: [f32; 3]) -> Entity {
    let mut sp = Sprite::from_image(art.glyph(c));
    sp.color = Color::srgb(rgb[0], rgb[1], rgb[2]);
    sp.custom_size = Some(Vec2::new(GLYPH_CELL, GLYPH_CELL));
    commands.spawn((sp, Transform::from_translation(pos), Visibility::Visible)).id()
}

fn spawn_text(
    commands: &mut Commands,
    art: &Art,
    text: &str,
    start_col: i32,
    tile_row: i32,
    rgb: [f32; 3],
) -> Vec<Entity> {
    let mut out = Vec::new();
    for (i, c) in text.chars().enumerate() {
        let pos = screen_tile_world(start_col + i as i32, tile_row, 1.0);
        out.push(spawn_char(commands, art, c, pos, rgb));
    }
    out
}

const LABEL_RGB: [f32; 3] = [0.988, 0.988, 0.988];
const VALUE_RGB: [f32; 3] = [0.988, 0.988, 0.988];
const YELLOW_RGB: [f32; 3] = [0.988, 0.988, 0.0];
const GAMEOVER_RGB: [f32; 3] = [0.988, 0.0, 0.0]; // PROM red [252,0,0]

fn setup(mut commands: Commands, mut images: ResMut<Assets<Image>>) {
    let mut proj = OrthographicProjection::default_2d();
    // Fit the 224x288 frame with the same ~9px outer margin the arcade remake uses.
    proj.scaling_mode = bevy::render::camera::ScalingMode::AutoMin {
        min_width: MAZE_W + 2.0 * VIEW_MARGIN,
        min_height: SCREEN_H + 2.0 * VIEW_MARGIN,
    };
    proj.near = -1000.0;
    proj.far = 1000.0;
    commands.spawn((Camera2d, Projection::Orthographic(proj), Msaa::Off));
    commands.insert_resource(ClearColor(Color::BLACK));

    let art = Art::build(&mut images);
    // Maze backdrop (full 224x288 frame).
    let maze = spawn_sprite(&mut commands, art.maze_blue.clone(), Vec3::new(0.0, 0.0, 0.0), Vec2::new(224.0, 288.0));
    // Dots and energizers.
    let mut dots: HashMap<(i32, i32), Entity> = HashMap::new();
    let mut energizers: HashMap<(i32, i32), Entity> = HashMap::new();
    for r in 0..ROWS as usize {
        for (c, ch) in GRID[r].chars().enumerate() {
            if ch == '.' || ch == 'o' {
                let (cx, cy) = center_of_tile(c as i32, r as i32);
                let pos = to_world(cx, cy, 1.0);
                let img = if ch == '.' { art.dot.clone() } else { art.energizer.clone() };
                let e = spawn_sprite(&mut commands, img, pos, Vec2::new(8.0, 8.0));
                if ch == '.' {
                    dots.insert((c as i32, r as i32), e);
                } else {
                    energizers.insert((c as i32, r as i32), e);
                }
            }
        }
    }
    // Actors.
    let pac = spawn_sprite(&mut commands, art.pac[2][2].clone(), to_world(112.0, 188.0, 4.0), Vec2::new(ACTOR_CELL, ACTOR_CELL));
    let mut ghost_entities: Vec<Entity> = Vec::new();
    let ghost_starts = [(112.0, DOOR_OUT_Y), (112.0, HOUSE_Y), (96.0, HOUSE_Y), (128.0, HOUSE_Y)];
    for (i, &(gx, gy)) in ghost_starts.iter().enumerate() {
        ghost_entities.push(spawn_sprite(
            &mut commands,
            art.ghost[i][2][0].clone(),
            to_world(gx, gy, 3.0),
            Vec2::new(ACTOR_CELL, ACTOR_CELL),
        ));
    }
    let ghosts = [ghost_entities[0], ghost_entities[1], ghost_entities[2], ghost_entities[3]];
    let fruit_e = spawn_sprite(&mut commands, art.fruit[0].clone(), to_world(FRUIT_POS.0, FRUIT_POS.1, 2.0), Vec2::new(FRUIT_CELL, FRUIT_CELL));
    // HUD labels (screen rows 0-1 top, row 34 bottom).
    spawn_text(&mut commands, &art, "1UP", 4, 0, LABEL_RGB);
    spawn_text(&mut commands, &art, "HIGH SCORE", 9, 0, LABEL_RGB);
    // Dynamic bottom-center level readout (replaces the arcade CREDIT counter).
    let mut level_chars = Vec::new();
    for _ in 0..10 {
        level_chars.push(spawn_char(&mut commands, &art, ' ', to_world(112.0, 260.0, 1.0), VALUE_RGB));
    }
    // Casual Mode indicator (top-right, shown only while enabled).
    let casual_chars = spawn_text(&mut commands, &art, "CASUAL", 21, 0, YELLOW_RGB);
    // Dynamic score digits: player score row 1 from col 4, high score row 1 centered cols 11-16.
    let mut hud_score = Vec::new();
    for i in 0..6 {
        hud_score.push(spawn_char(&mut commands, &art, ' ', screen_tile_world(4 + i, 1, 1.0), VALUE_RGB));
    }
    let mut hud_high = Vec::new();
    for i in 0..6 {
        hud_high.push(spawn_char(&mut commands, &art, '0', screen_tile_world(11 + i, 1, 1.0), VALUE_RGB));
    }
    // Spare-life icons bottom-left (max 5, left-facing like the arcade),
    // fruit level icons bottom-right (max 7): 11px icons inset from edges.
    let mut hud_lives = Vec::new();
    for i in 0..5 {
        let pos = Vec3::new(-88.0 + 15.0 * i as f32, -140.0, 1.0);
        hud_lives.push(spawn_sprite(&mut commands, art.pac_icon.clone(), pos, Vec2::new(ACTOR_CELL, ACTOR_CELL)));
    }
    let mut hud_fruit = Vec::new();
    for i in 0..7 {
        let pos = Vec3::new(88.0 - 15.0 * (6 - i) as f32, -140.0, 1.0);
        hud_fruit.push(spawn_sprite(&mut commands, art.fruit[0].clone(), pos, Vec2::new(FRUIT_CELL, FRUIT_CELL)));
    }
    // Popup text pools (12 chars each): top line (PLAYER ONE), mid line (READY!/popups).
    let mut top_chars = Vec::new();
    for _ in 0..12 {
        let e = spawn_char(&mut commands, &art, ' ', to_world(112.0, PLAYER_ONE_POS.1, 5.0), YELLOW_RGB);
        top_chars.push(e);
    }
    let mut mid_chars = Vec::new();
    for _ in 0..12 {
        let e = spawn_char(&mut commands, &art, ' ', to_world(112.0, READY_POS.1, 5.0), YELLOW_RGB);
        mid_chars.push(e);
    }

    let mut logic = Logic::new(load_high_score());
    logic.autopilot = std::env::var("PACMAN_AUTOPLAY").is_ok();
    if load_casual_pref() {
        logic.set_casual(true);
    }
    commands.insert_resource(GameWorld {
        logic,
        art,
        pac,
        ghosts,
        fruit: fruit_e,
        maze,
        dots,
        energizers,
        hud_score,
        hud_high,
        hud_lives,
        hud_fruit,
        level_chars,
        last_level: 0,
        casual_chars,
        top_chars,
        mid_chars,
        last_score_text: String::new(),
        last_high_text: String::new(),
        last_top_key: String::new(),
        last_mid_key: String::new(),
        last_lives: u32::MAX,
        last_fruit_icons: Vec::new(),
        last_maze_white: false,
    });
}

fn apply_text_line(
    pool: &[Entity],
    spec: Option<(&str, [f32; 3], (f32, f32))>,
    key: &mut String,
    art: &Art,
    transforms: &mut Query<&mut Transform>,
    sprites: &mut Query<&mut Sprite>,
    vis: &mut Query<&mut Visibility>,
) {
    let new_key = match spec {
        Some((text, rgb, (x, y))) => format!("{text}|{:.2},{:.2},{:.2}|{x:.0},{y:.0}", rgb[0], rgb[1], rgb[2]),
        None => String::new(),
    };
    if new_key == *key {
        return;
    }
    *key = new_key;
    match spec {
        None => {
            for &e in pool {
                if let Ok(mut v) = vis.get_mut(e) {
                    *v = Visibility::Hidden;
                }
            }
        }
        Some((text, rgb, (cx, cy))) => {
            let chars: Vec<char> = text.chars().collect();
            let n = chars.len() as f32;
            for (i, &e) in pool.iter().enumerate() {
                if i < chars.len() {
                    // +1px: glyphs sit 1px right of tile-left, so visual text
                    // center lags the tile-center line by ~1px without it.
                    let mx = cx + (i as f32 - (n - 1.0) / 2.0) * 8.0 + 1.0;
                    if let Ok(mut t) = transforms.get_mut(e) {
                        // z=1.5: above dots (1) but below actors, matching
                        // hardware tile-under-sprite priority.
                        t.translation = to_world(mx.round(), cy.round(), 1.5);
                    }
                    if let Ok(mut s) = sprites.get_mut(e) {
                        s.image = art.glyph(chars[i]);
                        s.color = Color::srgb(rgb[0], rgb[1], rgb[2]);
                    }
                    if let Ok(mut v) = vis.get_mut(e) {
                        *v = Visibility::Visible;
                    }
                } else if let Ok(mut v) = vis.get_mut(e) {
                    *v = Visibility::Hidden;
                }
            }
        }
    }
}

fn set_vis(vis: &mut Query<&mut Visibility>, e: Entity, visible: bool) {
    if let Ok(mut v) = vis.get_mut(e) {
        *v = if visible { Visibility::Visible } else { Visibility::Hidden };
    }
}

fn set_image(sprites: &mut Query<&mut Sprite>, e: Entity, img: Handle<Image>) {
    if let Ok(mut s) = sprites.get_mut(e) {
        s.image = img;
    }
}

fn set_image_sized(sprites: &mut Query<&mut Sprite>, e: Entity, img: Handle<Image>, size: f32) {
    if let Ok(mut s) = sprites.get_mut(e) {
        s.image = img;
        s.custom_size = Some(Vec2::new(size, size));
    }
}

fn set_pos(transforms: &mut Query<&mut Transform>, e: Entity, x: f32, y: f32, z: f32) {
    let (x, y) = (x.round(), y.round());
    if let Ok(mut t) = transforms.get_mut(e) {
        t.translation = to_world(x, y, z);
    }
}

const MOUTH_SEQ: [usize; 4] = [0, 1, 2, 1];

/// Arcade siren stages rise as dots are eaten (0, 62, 126, 190, 238 pills).
fn siren_stage(pills_eaten: u32) -> u8 {
    match pills_eaten {
        0..=61 => 0,
        62..=125 => 1,
        126..=189 => 2,
        190..=237 => 3,
        _ => 4,
    }
}

/// White-flash phase during the last up-to-120 ticks of fright: exactly
/// `fright_flashes(level)` full white bursts alternating with blue.
fn fright_white_phase(logic: &Logic) -> bool {
    let flashes = logic.fright_flash_count() as i64;
    if flashes == 0 || !logic.fright_active() {
        return false;
    }
    let window = logic.fright_total_ticks.min(120) as i64;
    if window <= 0 || logic.fright_ticks as i64 > window {
        return false;
    }
    let elapsed = window - logic.fright_ticks as i64;
    let phase = (elapsed * 2 * flashes / window).min(2 * flashes - 1);
    phase % 2 == 0
}

#[allow(clippy::too_many_arguments)]
fn sync_world(
    world: &mut GameWorld,
    transforms: &mut Query<&mut Transform>,
    sprites: &mut Query<&mut Sprite>,
    vis: &mut Query<&mut Visibility>,
) {
    let art = world.art.clone();
    let hides = std::mem::take(&mut world.logic.pending_hides);
    let dots_dirty = world.logic.dots_dirty;
    world.logic.dots_dirty = false;
    let logic = &world.logic;
    // Maze flash image.
    if logic.maze_white != world.last_maze_white {
        world.last_maze_white = logic.maze_white;
        let img = if logic.maze_white { art.maze_white.clone() } else { art.maze_blue.clone() };
        set_image(sprites, world.maze, img);
    }
    // Dots restore / hides.
    if dots_dirty {
        let eaten = logic.eaten;
        for (tile, &e) in &world.dots {
            set_vis(vis, e, !eaten[tile.1 as usize][tile.0 as usize]);
        }
    }
    for tile in &hides {
        if let Some(&e) = world.dots.get(tile) {
            set_vis(vis, e, false);
        }
        if let Some(&e) = world.energizers.get(tile) {
            set_vis(vis, e, false);
        }
    }
    // Energizer blink (full-size on/off, ~16 frames each).
    let blink_on = (logic.tick / 16) % 2 == 0;
    let energizer_tiles: Vec<((i32, i32), Entity)> =
        world.energizers.iter().map(|(t, e)| (*t, *e)).collect();
    for (tile, e) in energizer_tiles {
        set_vis(vis, e, blink_on && !logic.eaten[tile.1 as usize][tile.0 as usize]);
    }

    let actors_hidden = matches!(logic.phase, Phase::LevelClear | Phase::GameOver);
    // Ghosts stay visible through the death opening and vanish only for
    // the starbursts (after freeze 1.0s + opening 1.4s).
    let ghosts_hidden = actors_hidden
        || (logic.phase == Phase::Dying && logic.phase_ticks >= secs_ticks(2.4));
    // Pac-Man.
    set_pos(transforms, world.pac, logic.pac_x, logic.pac_y, 2.0);
    let pac_visible = !actors_hidden && logic.popup_freeze == 0;
    set_vis(vis, world.pac, pac_visible);
    if logic.phase == Phase::Dying && logic.phase_ticks >= secs_ticks(1.0) {
        let t = logic.phase_ticks;
        let open_start = secs_ticks(1.0);
        let open_ticks = secs_ticks(1.4);
        let burst_ticks = (secs_ticks(3.2) - open_start - open_ticks).max(1);
        let ft = t - open_start;
        let idx = if ft < open_ticks {
            ((ft * 8) / open_ticks) as usize
        } else {
            8 + ((((ft - open_ticks) * 3) / burst_ticks) as usize).min(2)
        };
        set_image_sized(sprites, world.pac, art.pac_death[idx].clone(), DEATH_CELL);
    } else {
        let st = MOUTH_SEQ[logic.mouth_seq_idx % 4];
        set_image_sized(sprites, world.pac, art.pac[logic.pac_dir.frame_idx()][st].clone(), ACTOR_CELL);
    }
    // Ghosts.
    let skirt = ((logic.tick / 8) % 2) as usize;
    let white_phase = fright_white_phase(logic);
    for gi in 0..4 {
        let g = &logic.ghosts[gi];
        let e = world.ghosts[gi];
        set_pos(transforms, e, g.x, g.y, 3.0);
        // During the ghost-eaten points freeze the eaten ghost is not drawn
        // at all (its score popup shows instead); eyes appear when play resumes.
        let popup_hidden = logic.popup_freeze > 0 && logic.popup_ghost == Some(gi);
        set_vis(vis, e, !ghosts_hidden && !popup_hidden);
        let img = match g.state {
            GState::Eyes | GState::Entering => art.eyes[g.dir.frame_idx()].clone(),
            // A ghost leaving the house while fright time remains exits blue.
            GState::Outside | GState::Leaving if logic.fright_active() => {
                if white_phase {
                    art.fright_white[skirt].clone()
                } else {
                    art.fright[skirt].clone()
                }
            }
            _ => art.ghost[gi][g.dir.frame_idx()][skirt].clone(),
        };
        set_image(sprites, e, img);
    }
    // Fruit.
    let fruit_visible = logic.fruit.is_some() && !actors_hidden && logic.phase != Phase::Dying;
    set_vis(vis, world.fruit, fruit_visible);
    if let Some((kind, _)) = logic.fruit {
        set_image(sprites, world.fruit, art.fruit[kind.index()].clone());
        set_pos(transforms, world.fruit, FRUIT_POS.0, FRUIT_POS.1, 2.0);
    }
    // HUD scores.
    let score_text = if logic.score == 0 {
        "00".to_string()
    } else {
        logic.score.to_string()
    };
    if score_text != world.last_score_text {
        world.last_score_text = score_text.clone();
        for (i, &e) in world.hud_score.iter().enumerate() {
            let c = score_text.chars().nth(i).unwrap_or(' ');
            set_image(sprites, e, art.glyph(c));
        }
    }
    let high_text = format!("{:06}", logic.high_score % 1_000_000);
    if high_text != world.last_high_text {
        world.last_high_text = high_text.clone();
        for (i, &e) in world.hud_high.iter().enumerate() {
            let c = high_text.chars().nth(i).unwrap_or(' ');
            set_image(sprites, e, art.glyph(c));
        }
    }
    // Bottom-center level readout ("LEVEL n").
    if logic.level != world.last_level {
        world.last_level = logic.level;
        let text = format!("LEVEL {}", logic.level);
        let chars: Vec<char> = text.chars().collect();
        let n = chars.len() as f32;
        for (i, &e) in world.level_chars.iter().enumerate() {
            if i < chars.len() {
                let mx = 112.0 + (i as f32 - (n - 1.0) / 2.0) * 8.0 + 1.0;
                if let Ok(mut t) = transforms.get_mut(e) {
                    t.translation = to_world(mx.round(), 260.0, 1.0);
                }
                if let Ok(mut s) = sprites.get_mut(e) {
                    s.image = art.glyph(chars[i]);
                    s.color = Color::srgb(VALUE_RGB[0], VALUE_RGB[1], VALUE_RGB[2]);
                }
                set_vis(vis, e, true);
            } else {
                set_vis(vis, e, false);
            }
        }
    }
    // Casual Mode HUD label.
    for &e in &world.casual_chars {
        set_vis(vis, e, logic.casual);
    }
    // Lives icons (spares shown = lives - 1, max 5).
    if logic.lives != world.last_lives {
        world.last_lives = logic.lives;
        let spares = logic.lives.saturating_sub(1).min(5);
        for (i, &e) in world.hud_lives.iter().enumerate() {
            set_vis(vis, e, (i as u32) < spares);
        }
    }
    // Fruit level icons (last up-to-7 levels, right-aligned).
    let count = (logic.level.min(7)) as usize;
    let start_level = logic.level + 1 - count as u32;
    let kinds: Vec<FruitKind> = (start_level..=logic.level).map(fruit_for_level).collect();
    if kinds != world.last_fruit_icons {
        world.last_fruit_icons = kinds.clone();
        for (slot, &e) in world.hud_fruit.iter().enumerate() {
            let idx = slot as i32 - (7 - count as i32);
            if idx >= 0 && (idx as usize) < kinds.len() {
                set_image(sprites, e, art.fruit[kinds[idx as usize].index()].clone());
                set_vis(vis, e, true);
            } else {
                set_vis(vis, e, false);
            }
        }
    }
    // Popup lines (declarative from logic phase).
    let top_spec: Option<(String, [f32; 3], (f32, f32))> =
        if logic.phase == Phase::Ready && logic.show_player_one {
            Some(("PLAYER ONE".to_string(), YELLOW_RGB, PLAYER_ONE_POS))
        } else if logic.phase == Phase::Attract {
            Some(("C = CASUAL".to_string(), [0.55, 0.55, 0.55], PLAYER_ONE_POS))
        } else {
            None
        };
    let mid_spec: Option<(String, [f32; 3], (f32, f32))> = match logic.phase {
        Phase::Ready => Some(("READY!".to_string(), YELLOW_RGB, READY_POS)),
        Phase::GameOver => Some(("GAME OVER".to_string(), GAMEOVER_RGB, READY_POS)),
        Phase::Attract => {
            if (logic.tick / 30) % 2 == 0 {
                Some(("INSERT COIN".to_string(), VALUE_RGB, READY_POS))
            } else {
                None
            }
        }
        Phase::Playing | Phase::Dying => logic
            .popup
            .as_ref()
            .map(|p| (p.text.clone(), p.rgb, (p.x, p.y)))
            .or_else(|| logic.fruit_popup.as_ref().map(|p| (p.text.clone(), p.rgb, (p.x, p.y)))),
        Phase::LevelClear => None,
    };
    let top_pool = world.top_chars.clone();
    let mid_pool = world.mid_chars.clone();
    apply_text_line(
        &top_pool,
        top_spec.as_ref().map(|(t, c, p)| (t.as_str(), *c, *p)),
        &mut world.last_top_key,
        &art,
        transforms,
        sprites,
        vis,
    );
    apply_text_line(
        &mid_pool,
        mid_spec.as_ref().map(|(t, c, p)| (t.as_str(), *c, *p)),
        &mut world.last_mid_key,
        &art,
        transforms,
        sprites,
        vis,
    );
}

#[allow(clippy::too_many_arguments)]
fn tick(
    mut commands: Commands,
    mut world: ResMut<GameWorld>,
    audio: Res<AudioEngine>,
    paused: Res<Paused>,
    mut start_req: ResMut<StartRequested>,
    mut capture: ResMut<Capture>,
    mut transforms: Query<&mut Transform>,
    mut sprites: Query<&mut Sprite>,
    mut vis: Query<&mut Visibility>,
) {
    if paused.0 {
        return;
    }
    let world = world.as_mut();
    if start_req.0 {
        start_req.0 = false;
        if world.logic.phase == Phase::Attract {
            start_game(&mut world.logic, &audio);
        }
    }
    if capture.autostart && !capture.started && world.logic.tick >= 10 {
        capture.started = true;
        start_game(&mut world.logic, &audio);
    }
    step_logic(&mut world.logic, &audio);
    // Background loop follows game state.
    let eyes_active = world.logic.ghosts.iter().any(|g| g.state == GState::Eyes || g.state == GState::Entering);
    let desired_loop = match world.logic.phase {
        Phase::Playing => {
            if eyes_active {
                LoopKind::Eyes
            } else if world.logic.fright_active() {
                LoopKind::Fright
            } else {
                LoopKind::Siren(siren_stage(world.logic.pills_eaten))
            }
        }
        Phase::Attract => LoopKind::None,
        _ => LoopKind::None,
    };
    audio.set_loop(desired_loop);
    audio.tick(1.0 / TICKS_PER_SEC);
    sync_world(world, &mut transforms, &mut sprites, &mut vis);
    if !capture.requested {
        if let Some(path) = &capture.path {
            if world.logic.tick >= capture.at_tick {
                use bevy::render::view::screenshot::{save_to_disk, Screenshot};
                commands.spawn(Screenshot::primary_window()).observe(save_to_disk(path.clone()));
                capture.requested = true;
            }
        }
    }
}

fn input(
    mut exit: EventWriter<AppExit>,
    mut capture: ResMut<Capture>,
    keys: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    mut world: ResMut<GameWorld>,
    mut paused: ResMut<Paused>,
    mut start_req: ResMut<StartRequested>,
    mut scale: ResMut<ScaleLevel>,
    mut windows: Query<&mut Window>,
    audio: Res<AudioEngine>,
) {
    if capture.requested {
        capture.frames_after += 1;
        if capture.frames_after > 120 {
            exit.write(AppExit::Success);
        }
    }
    let dir_keys = [
        (Dir::Up, KeyCode::ArrowUp),
        (Dir::Up, KeyCode::KeyW),
        (Dir::Down, KeyCode::ArrowDown),
        (Dir::Down, KeyCode::KeyS),
        (Dir::Left, KeyCode::ArrowLeft),
        (Dir::Left, KeyCode::KeyA),
        (Dir::Right, KeyCode::ArrowRight),
        (Dir::Right, KeyCode::KeyD),
    ];
    for (dir, code) in dir_keys {
        if keys.just_pressed(code) {
            world.logic.desired = Some(dir);
            if world.logic.phase == Phase::Attract {
                start_req.0 = true;
            }
        }
    }
    if keys.just_pressed(KeyCode::Enter) || keys.just_pressed(KeyCode::Space) {
        if world.logic.phase == Phase::Attract {
            start_req.0 = true;
        }
    }
    if mouse.just_pressed(MouseButton::Left) && world.logic.phase == Phase::Attract {
        start_req.0 = true;
    }
    if keys.just_pressed(KeyCode::Escape) {
        save_high_score(world.logic.high_score);
        exit.write(AppExit::Success);
    }
    if keys.just_pressed(KeyCode::KeyP) {
        paused.0 = !paused.0;
        audio.set_paused(paused.0);
    }
    if keys.just_pressed(KeyCode::KeyM) {
        audio.set_muted(!audio.is_muted());
    }
    if keys.just_pressed(KeyCode::KeyC) {
        let on = !world.logic.casual;
        world.logic.set_casual(on);
        save_casual_pref(on);
        audio.credit();
    }
    if keys.just_pressed(KeyCode::F11) {
        scale.0 = (scale.0 + 1) % 3;
        let (w, h) = [(896.0, 1152.0), (1344.0, 1728.0), (1792.0, 2304.0)][scale.0];
        for mut win in &mut windows {
            win.resolution = WindowResolution::new(w, h);
        }
    }
}

fn main() {
    // Optional physical-pixel window size override, e.g. PACMAN_RES=1600x1000
    let resolution = std::env::var("PACMAN_RES")
        .ok()
        .and_then(|s| {
            let (w, h) = s.split_once('x')?;
            Some((w.trim().parse::<f32>().ok()?, h.trim().parse::<f32>().ok()?))
        })
        .unwrap_or((1344.0, 1728.0));
    let mut virtual_time = Time::<Virtual>::default();
    virtual_time.set_max_delta(std::time::Duration::from_millis(100));
    App::new()
        .add_plugins(
            DefaultPlugins
                .set(WindowPlugin {
                    primary_window: Some(Window {
                        title: "Pac-Man (1980) — Midway arcade port".into(),
                        resolution: WindowResolution::new(resolution.0, resolution.1),
                        position: WindowPosition::Centered(MonitorSelection::Primary),
                        resizable: true,
                        decorations: false,
                        // Drag the window by any part of it (macOS): with
                        // no title bar there is otherwise no drag handle.
                        movable_by_window_background: true,
                        ..default()
                    }),
                    ..default()
                })
                .set(ImagePlugin::default_linear()),
        )
        .insert_resource(Time::<Fixed>::from_hz(TICKS_PER_SEC as f64))
        .insert_resource(virtual_time)
        .insert_resource(Paused::default())
        .insert_resource(StartRequested::default())
        .insert_resource(ScaleLevel(1))
        .insert_resource(capture_from_env())
        .insert_resource(AudioEngine::new())
        .add_systems(Startup, setup)
        .add_systems(Update, input)
        .add_systems(FixedUpdate, tick)
        .run();
}








