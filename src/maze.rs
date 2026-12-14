//! Maze data and pure arcade rule tables (Pac-Man Dossier values).
//! Coordinates: maze tiles (col,row), 28x31, row 0 at top of maze area.
//! Maze pixel space: x in [0,224), y in [0,248); tile center = (col*8+4, row*8+4).

pub const COLS: i32 = 28;
pub const ROWS: i32 = 31;
pub const TILE: f32 = 8.0;
pub const MAZE_W: f32 = 224.0;
pub const SCREEN_H: f32 = 288.0;
pub const HUD_TOP_PX: f32 = 24.0;
pub const TUNNEL_ROW: i32 = 14;
/// Total pills per board: 240 dots + 4 energizers.
pub const TOTAL_PILLS: u32 = 244;

/// Dot map from the arcade maze ('#' wall, '.' dot, 'o' energizer, ' ' empty corridor).
/// This doubles as Pac-Man collision: the ghost-house block rows 12-16, cols 10-17
/// is '#' here, so Pac-Man can never enter the house. Ghosts inside the house use
/// scripted house movement and the door tiles are handled by house states.
pub const GRID: [&str; 31] = [
    "############################",
    "#............##............#",
    "#.####.#####.##.#####.####.#",
    "#o####.#####.##.#####.####o#",
    "#.####.#####.##.#####.####.#",
    "#..........................#",
    "#.####.##.########.##.####.#",
    "#.####.##.########.##.####.#",
    "#......##....##....##......#",
    "######.##### ## #####.######",
    "######.##### ## #####.######",
    "######.##          ##.######",
    "######.## ######## ##.######",
    "######.## ######## ##.######",
    "      .   ########   .      ",
    "######.## ######## ##.######",
    "######.## ######## ##.######",
    "######.##          ##.######",
    "######.## ######## ##.######",
    "######.## ######## ##.######",
    "#............##............#",
    "#.####.#####.##.#####.####.#",
    "#.####.#####.##.#####.####.#",
    "#o..##.......  .......##..o#",
    "###.##.##.########.##.##.###",
    "###.##.##.########.##.##.###",
    "#......##....##....##......#",
    "#.##########.##.##########.#",
    "#.##########.##.##########.#",
    "#..........................#",
    "############################",
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Dir {
    Up,
    Down,
    Left,
    Right,
}

impl Dir {
    pub fn delta(self) -> (i32, i32) {
        match self {
            Dir::Up => (0, -1),
            Dir::Down => (0, 1),
            Dir::Left => (-1, 0),
            Dir::Right => (1, 0),
        }
    }
    pub fn opposite(self) -> Dir {
        match self {
            Dir::Up => Dir::Down,
            Dir::Down => Dir::Up,
            Dir::Left => Dir::Right,
            Dir::Right => Dir::Left,
        }
    }
    pub fn is_opposite(self, other: Dir) -> bool {
        self.opposite() == other
    }
    /// Index for sprite frame arrays: 0=Right,1=Up,2=Left,3=Down handled by caller mapping.
    pub fn frame_idx(self) -> usize {
        match self {
            Dir::Right => 0,
            Dir::Up => 1,
            Dir::Left => 2,
            Dir::Down => 3,
        }
    }
}

/// Tie-break preference order at intersections: up, left, down, right.
pub const TIE_ORDER: [Dir; 4] = [Dir::Up, Dir::Left, Dir::Down, Dir::Right];

pub fn tile_char(col: i32, row: i32) -> Option<char> {
    if row == TUNNEL_ROW {
        let c = col.rem_euclid(COLS);
        return GRID[row as usize].chars().nth(c as usize);
    }
    if col < 0 || col >= COLS || row < 0 || row >= ROWS {
        return None;
    }
    GRID[row as usize].chars().nth(col as usize)
}

/// Walkable for Pac-Man and for ghosts travelling outside the house.
pub fn walkable(col: i32, row: i32) -> bool {
    match tile_char(col, row) {
        Some(ch) => ch != '#',
        None => false,
    }
}

/// Upward exits forbidden to ghosts in scatter/chase (maze-basis tiles).
pub const NO_UP_TILES: [(i32, i32); 4] = [(12, 11), (15, 11), (12, 23), (15, 23)];

pub fn is_no_up(col: i32, row: i32) -> bool {
    NO_UP_TILES.contains(&(col, row))
}

pub fn tile_of_pos(x: f32, y: f32) -> (i32, i32) {
    let col = (x / TILE).floor() as i32;
    let row = (y / TILE).floor() as i32;
    (col.rem_euclid(COLS), row)
}

pub fn center_of_tile(col: i32, row: i32) -> (f32, f32) {
    (col as f32 * TILE + 4.0, row as f32 * TILE + 4.0)
}

// ---------------------------------------------------------------------------
// Ghost kinds: 0=Blinky, 1=Pinky, 2=Inky, 3=Clyde
// ---------------------------------------------------------------------------

pub fn scatter_target(kind: usize) -> (i32, i32) {
    // Fixed unreachable dead-space corner tiles (overshoot outside the maze).
    match kind {
        0 => (25, -3),  // Blinky top-right
        1 => (2, -3),   // Pinky top-left
        2 => (26, 33),  // Inky bottom-right
        _ => (1, 33),   // Clyde bottom-left
    }
}

/// Tile 4 ahead of Pac-Man (2 ahead when `ahead4` is false for Inky's pivot),
/// including the arcade overflow bug: facing up also shifts left.
fn ahead_tile(pac: (i32, i32), dir: Dir, n: i32) -> (i32, i32) {
    let (dx, dy) = dir.delta();
    let mut t = (pac.0 + dx * n, pac.1 + dy * n);
    if dir == Dir::Up {
        t.0 -= n;
    }
    t
}

pub fn chase_target(
    kind: usize,
    pac_tile: (i32, i32),
    pac_dir: Dir,
    blinky_tile: (i32, i32),
    clyde_tile: (i32, i32),
) -> (i32, i32) {
    match kind {
        0 => pac_tile,
        1 => ahead_tile(pac_tile, pac_dir, 4),
        2 => {
            let pivot = ahead_tile(pac_tile, pac_dir, 2);
            (
                blinky_tile.0 + 2 * (pivot.0 - blinky_tile.0),
                blinky_tile.1 + 2 * (pivot.1 - blinky_tile.1),
            )
        }
        _ => {
            let dx = (clyde_tile.0 - pac_tile.0) as f32;
            let dy = (clyde_tile.1 - pac_tile.1) as f32;
            if (dx * dx + dy * dy).sqrt() >= 8.0 {
                pac_tile
            } else {
                scatter_target(3)
            }
        }
    }
}

/// Eyes return target: tile directly above the left side of the house door.
pub const EYES_TARGET: (i32, i32) = (13, 11);

// ---------------------------------------------------------------------------
// Speed tables. Percentages of 100% = 75.75757625 px/sec.
// Level groups: [L1, L2-4, L5-20, L21+]
// ---------------------------------------------------------------------------

pub const PX_PER_SEC_100: f32 = 75.75757625;

pub fn level_group(level: u32) -> usize {
    match level {
        1 => 0,
        2..=4 => 1,
        5..=20 => 2,
        _ => 3,
    }
}

pub fn pac_norm_pct(level: u32) -> f32 {
    [80.0, 90.0, 100.0, 90.0][level_group(level)]
}
pub fn pac_fright_pct(level: u32) -> f32 {
    [90.0, 95.0, 100.0, 90.0][level_group(level)]
}
pub fn ghost_norm_pct(level: u32) -> f32 {
    [75.0, 85.0, 95.0, 95.0][level_group(level)]
}
pub fn ghost_fright_pct(level: u32) -> f32 {
    [50.0, 55.0, 60.0, 60.0][level_group(level)]
}
pub fn ghost_tunnel_pct(level: u32) -> f32 {
    [40.0, 45.0, 50.0, 50.0][level_group(level)]
}
/// Eaten-eyes speed: the Dossier/Table A.1 give no eyes column. The ROM-based
/// pacman.zig port estimates alternating 1/2 px per tick (avg 1.5px/frame at
/// 60.606Hz = 90.9px/s), which is 120% of the 75.7576px/s maximum.
pub const EYES_PCT: f32 = 120.0;

/// Cruise Elroy for Blinky: (dots_left_1, pct_1, dots_left_2, pct_2) by level group
/// [L1, L2, L3-4, L5, L6-8, L9-14, L15-18, L19+].
pub fn elroy(level: u32) -> (u32, f32, u32, f32) {
    match level {
        1 => (20, 80.0, 10, 85.0),
        2 => (30, 90.0, 15, 95.0),
        3..=4 => (40, 90.0, 20, 95.0),
        5 => (40, 100.0, 20, 105.0),
        6..=8 => (50, 100.0, 25, 105.0),
        9..=11 => (60, 100.0, 30, 105.0),
        12..=14 => (80, 100.0, 40, 105.0),
        15..=18 => (100, 100.0, 50, 105.0),
        _ => (120, 100.0, 60, 105.0),
    }
}

// ---------------------------------------------------------------------------
// Frightened mode, scatter/chase schedule, fruit, house counters
// ---------------------------------------------------------------------------

/// Frightened duration in seconds and white-flash count per level (Dossier Table A.1).
/// Irregular on purpose: L6 and L10 spike to 5s; L17 none; L18 final 1s; L19+ none.
pub fn fright_duration_secs(level: u32) -> f32 {
    const T: [f32; 19] = [
        6.0, 5.0, 4.0, 3.0, 2.0, 5.0, 2.0, 2.0, 1.0, 5.0, 2.0, 1.0, 1.0, 3.0, 1.0, 1.0, 0.0, 1.0, 0.0,
    ];
    if level >= 19 { 0.0 } else { T[(level.max(1) - 1) as usize] }
}
pub fn fright_flashes(level: u32) -> u32 {
    const F: [u32; 19] = [5, 5, 5, 5, 5, 5, 5, 5, 3, 5, 5, 3, 3, 5, 3, 3, 0, 3, 0];
    if level >= 19 { 0 } else { F[(level.max(1) - 1) as usize] }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Scatter,
    Chase,
}

/// Scatter/chase schedule as (mode, duration_seconds); last entry is permanent chase.
pub fn scatter_schedule(level: u32) -> Vec<(Mode, f32)> {
    const INF: f32 = f32::INFINITY;
    match level {
        1 => vec![
            (Mode::Scatter, 7.0), (Mode::Chase, 20.0), (Mode::Scatter, 7.0), (Mode::Chase, 20.0),
            (Mode::Scatter, 5.0), (Mode::Chase, 20.0), (Mode::Scatter, 5.0), (Mode::Chase, INF),
        ],
        2..=4 => vec![
            (Mode::Scatter, 7.0), (Mode::Chase, 20.0), (Mode::Scatter, 7.0), (Mode::Chase, 20.0),
            (Mode::Scatter, 5.0), (Mode::Chase, 1033.0), (Mode::Scatter, 1.0 / 60.606061), (Mode::Chase, INF),
        ],
        _ => vec![
            (Mode::Scatter, 5.0), (Mode::Chase, 20.0), (Mode::Scatter, 5.0), (Mode::Chase, 20.0),
            (Mode::Scatter, 5.0), (Mode::Chase, 1037.0), (Mode::Scatter, 1.0 / 60.606061), (Mode::Chase, INF),
        ],
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FruitKind {
    Cherry,
    Strawberry,
    Peach,
    Apple,
    Melon,
    Galaxian,
    Bell,
    Key,
}

impl FruitKind {
    pub fn points(self) -> u32 {
        match self {
            FruitKind::Cherry => 100,
            FruitKind::Strawberry => 300,
            FruitKind::Peach => 500,
            FruitKind::Apple => 700,
            FruitKind::Melon => 1000,
            FruitKind::Galaxian => 2000,
            FruitKind::Bell => 3000,
            FruitKind::Key => 5000,
        }
    }
    pub fn index(self) -> usize {
        match self {
            FruitKind::Cherry => 0,
            FruitKind::Strawberry => 1,
            FruitKind::Peach => 2,
            FruitKind::Apple => 3,
            FruitKind::Melon => 4,
            FruitKind::Galaxian => 5,
            FruitKind::Bell => 6,
            FruitKind::Key => 7,
        }
    }
}

pub fn fruit_for_level(level: u32) -> FruitKind {
    match level {
        1 => FruitKind::Cherry,
        2 => FruitKind::Strawberry,
        3..=4 => FruitKind::Peach,
        5..=6 => FruitKind::Apple,
        7..=8 => FruitKind::Melon,
        9..=10 => FruitKind::Galaxian,
        11..=12 => FruitKind::Bell,
        _ => FruitKind::Key,
    }
}

/// Ghost-house personal dot limits. Pinky always 0; Inky L1=30 then 0;
/// Clyde L1=60, L2=50, then 0.
pub fn personal_limit(kind: usize, level: u32) -> u32 {
    match kind {
        1 => 0,
        2 => if level == 1 { 30 } else { 0 },
        3 => match level {
            1 => 60,
            2 => 50,
            _ => 0,
        },
        _ => 0,
    }
}

/// No-dot house timer limit in seconds: 4s on L1-4, 3s on L5+.
pub fn no_dot_limit_secs(level: u32) -> f32 {
    if level <= 4 { 4.0 } else { 3.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_is_28x31_with_240_dots_4_energizers() {
        assert_eq!(GRID.len(), 31);
        let mut dots = 0;
        let mut energizers = 0;
        for row in GRID {
            assert_eq!(row.chars().count(), 28, "row len: {row}");
            for ch in row.chars() {
                match ch {
                    '.' => dots += 1,
                    'o' => energizers += 1,
                    _ => {}
                }
            }
        }
        assert_eq!(dots, 240);
        assert_eq!(energizers, 4);
    }

    #[test]
    fn tunnel_row_wraps_and_pac_start_is_walkable() {
        assert!(walkable(-1, TUNNEL_ROW));
        assert!(walkable(28, TUNNEL_ROW));
        assert!(walkable(13, 23) && walkable(14, 23));
        assert!(!walkable(13, 12)); // house door block for Pac-Man
        assert!(!walkable(0, 0));
    }

    #[test]
    fn pinky_overflow_and_inky_vector() {
        // Pac facing up: 4 up and 4 left.
        assert_eq!(chase_target(1, (14, 20), Dir::Up, (0, 0), (0, 0)), (10, 16));
        // Inky pivot = 2 ahead (up-overflow), doubled from Blinky.
        // Pac (14,20) up -> pivot (12,18); Blinky (10,20) -> (10+2*2, 20+2*(-2)) = (14,16)
        assert_eq!(chase_target(2, (14, 20), Dir::Up, (10, 20), (0, 0)), (14, 16));
        // Inky facing right: pivot (16,20); Blinky (10,20) -> (22,20)
        assert_eq!(chase_target(2, (14, 20), Dir::Right, (10, 20), (0, 0)), (22, 20));
    }

    #[test]
    fn clyde_shy_distance() {
        // Distance >= 8 targets Pac-Man; < 8 targets scatter corner.
        assert_eq!(chase_target(3, (14, 20), Dir::Left, (0, 0), (14, 12)), (14, 20));
        assert_eq!(chase_target(3, (14, 20), Dir::Left, (0, 0), (14, 15)), scatter_target(3));
    }

    #[test]
    fn tables_match_dossier() {
        assert_eq!(fright_duration_secs(6), 5.0);
        assert_eq!(fright_duration_secs(10), 5.0);
        assert_eq!(fright_duration_secs(17), 0.0);
        assert_eq!(fright_duration_secs(18), 1.0);
        assert_eq!(fright_duration_secs(25), 0.0);
        assert_eq!(fruit_for_level(1).points(), 100);
        assert_eq!(fruit_for_level(9).points(), 2000);
        assert_eq!(fruit_for_level(11).points(), 3000);
        assert_eq!(fruit_for_level(13).points(), 5000);
        assert_eq!(personal_limit(2, 1), 30);
        assert_eq!(personal_limit(2, 2), 0);
        assert_eq!(personal_limit(3, 2), 50);
        assert_eq!(scatter_schedule(1).len(), 8);
        assert!(scatter_schedule(1).last().unwrap().1.is_infinite());
    }

    #[test]
    fn energizer_positions() {
        let mut pos = Vec::new();
        for (r, row) in GRID.iter().enumerate() {
            for (c, ch) in row.chars().enumerate() {
                if ch == 'o' {
                    pos.push((c as i32, r as i32));
                }
            }
        }
        assert_eq!(pos, vec![(1, 3), (26, 3), (1, 23), (26, 23)]);
    }
}

