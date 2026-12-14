//! Procedural pixel art: palette, generated textures, 8x8 font, baked maze.
//! All colors are PROM-table values (MAME resistor conversion).
use crate::maze::*;
use bevy::asset::RenderAssetUsages;
use bevy::image::ImageSampler;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use std::collections::HashMap;

pub const BLACK: [u8; 3] = [0, 0, 0];
pub const WALL_BLUE: [u8; 3] = [36, 36, 255]; // #2424FF PROM blue
pub const RED: [u8; 3] = [252, 0, 0];
pub const PINK: [u8; 3] = [252, 180, 255];
pub const CYAN: [u8; 3] = [0, 252, 255];
pub const ORANGE: [u8; 3] = [252, 180, 85];
pub const YELLOW: [u8; 3] = [252, 252, 0];
pub const WHITE: [u8; 3] = [252, 252, 252];
pub const PEACH: [u8; 3] = [252, 180, 170];
pub const TAN: [u8; 3] = [216, 144, 85];
pub const GREEN: [u8; 3] = [0, 252, 0];
pub const SKY: [u8; 3] = [72, 180, 255];
pub const TEAL: [u8; 3] = [72, 180, 170]; // PROM teal slot
pub const BROWN: [u8; 3] = [216, 144, 85];
pub const DARK_BLUE: [u8; 3] = [36, 36, 255]; // frightened body / pupils (PROM blue)

pub fn ghost_body_color(kind: usize) -> [u8; 3] {
    match kind {
        0 => RED,
        1 => PINK,
        2 => CYAN,
        _ => ORANGE,
    }
}

pub fn make_image(width: u32, height: u32, pixels: Vec<u8>) -> Image {
    debug_assert_eq!(pixels.len(), (width * height * 4) as usize);
    let mut img = Image::new(
        Extent3d { width, height, depth_or_array_layers: 1 },
        TextureDimension::D2,
        pixels,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    img.sampler = ImageSampler::nearest();
    img
}

/// Build a 16x16 (or w x h) RGBA buffer from a pixel callback (x,y) -> color/None.
pub fn image_from_fn(w: u32, h: u32, f: impl Fn(u32, u32) -> Option<[u8; 3]>) -> Image {
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            match f(x, y) {
                Some(c) => px.extend_from_slice(&[c[0], c[1], c[2], 255]),
                None => px.extend_from_slice(&[0, 0, 0, 0]),
            }
        }
    }
    make_image(w, h, px)
}

fn angle_to_dir(dx: f32, dy: f32, dir: Dir) -> f32 {
    // Angle (deg, 0..180) between vector and facing direction. dy down-positive (image coords).
    let (fx, fy) = match dir {
        Dir::Right => (1.0, 0.0),
        Dir::Left => (-1.0, 0.0),
        Dir::Up => (0.0, -1.0),
        Dir::Down => (0.0, 1.0),
    };
    let dot = (dx * fx + dy * fy) / (dx * dx + dy * dy).sqrt().max(0.0001);
    dot.clamp(-1.0, 1.0).acos().to_degrees()
}

/// Pac-Man 16x16 frame for a facing direction and mouth half-angle in degrees
/// (0 = closed disc). The drawn shape is ~14px across centered in the 16x16
/// sprite (arcade Pac-Man does not fill the whole sprite cell), wedge cut to center.
pub fn pac_frame(dir: Dir, half_angle_deg: f32) -> Image {
    image_from_fn(16, 16, |x, y| {
        let dx = x as f32 - 7.5;
        let dy = y as f32 - 7.5;
        let r = (dx * dx + dy * dy).sqrt();
        if r > 7.0 {
            return None;
        }
        if half_angle_deg > 0.0 && angle_to_dir(dx, dy, dir) < half_angle_deg {
            return None;
        }
        Some(YELLOW)
    })
}

/// Spare-life HUD icon: left-facing Pac-Man drawn 11px across inside the
/// standard 16x16 cell, so the quad stays on the integer pixel grid.
pub fn pac_icon_frame() -> Image {
    image_from_fn(16, 16, |x, y| {
        let dx = x as f32 - 7.5;
        let dy = y as f32 - 7.5;
        let r = (dx * dx + dy * dy).sqrt();
        if r > 5.5 {
            return None;
        }
        if angle_to_dir(dx, dy, Dir::Left) < 35.0 {
            return None;
        }
        Some(YELLOW)
    })
}

/// Eleven death frames: mouth opens upward widening to invisible, then starbursts.
pub fn pac_death_frames() -> Vec<Image> {
    let mut frames = Vec::new();
    for i in 0..8 {
        let half = 16.0 + i as f32 * 10.0; // 16..86 degrees, already open on frame 1
        frames.push(pac_frame(Dir::Up, half));
    }
    for i in 0..3 {
        let reach = 7.5 - i as f32 * 2.0;
        frames.push(image_from_fn(16, 16, move |x, y| {
            let dx = x as f32 - 7.5;
            let dy = y as f32 - 7.5;
            // 1px rays offset half a pixel above/left of center (sprite parity).
            let horiz = dy == -0.5 && dx.abs() <= reach;
            let vert = dx == -0.5 && dy.abs() <= reach;
            let diag = ((dx - dy).abs() < 0.6 || (dx + dy).abs() < 0.6) && dx.abs() <= reach * 0.75;
            if horiz || vert || diag { Some(YELLOW) } else { None }
        }));
    }
    frames
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum GhostMode {
    Normal,
    FrightBlue,
    FrightWhite,
    EyesOnly,
}

fn ghost_body_mask(x: u32, y: u32, skirt: usize) -> bool {
    // Drawn shape is 14x14 inside the 16x16 sprite cell (1px transparent
    // margin top/bottom, measured on the traced arcade frame): dome expands
    // over rows 1-4, straight sides rows 5-12, two-row scalloped hem
    // rows 13-14 (3px feet with 1px gaps, offset between frames).
    let row = y as i32;
    let col = x as i32;
    match row {
        1 => (6..=9).contains(&col),
        2 => (4..=11).contains(&col),
        3 => (3..=12).contains(&col),
        4 => (2..=13).contains(&col),
        5..=12 => (1..=14).contains(&col),
        13 => (1..=14).contains(&col) && (col - 1 + (skirt as i32) * 2) % 4 < 2,
        14 => (1..=14).contains(&col) && (col - 1 + (skirt as i32) * 2 + 2) % 4 < 2,
        _ => false,
    }
}

/// Slanted-oval eye whites: narrow (2px) at top/bottom rows, 4px in the middle.
/// Rows shifted down 1px for the 14px-tall sprite body (margin at row 0).
fn in_eye_white(xi: i32, yi: i32) -> bool {
    let left = match yi {
        4 | 8 => (4..=5).contains(&xi),
        5..=7 => (3..=6).contains(&xi),
        _ => false,
    };
    let right = match yi {
        4 | 8 => (10..=11).contains(&xi),
        5..=7 => (9..=12).contains(&xi),
        _ => false,
    };
    left || right
}

/// 2x2 pupils, flush against the white's edge in the facing direction.
fn in_pupil(xi: i32, yi: i32, dir: Dir) -> bool {
    let (ox, oy) = match dir {
        Dir::Right => (1, 0),
        Dir::Left => (-1, 0),
        Dir::Up => (0, -2),
        Dir::Down => (0, 1),
    };
    for &bx in &[4, 10] {
        let px = bx + ox;
        let py = 6 + oy;
        if xi >= px && xi < px + 2 && yi >= py && yi < py + 2 {
            return true;
        }
    }
    false
}

/// 16x16 ghost frame with oval eye whites, 2x2 pupils, and (when frightened)
/// 2x2 dot eyes over a connected zigzag mouth.
pub fn ghost_frame(body: [u8; 3], dir: Dir, skirt: usize, mode: GhostMode) -> Image {
    image_from_fn(16, 16, move |x, y| {
        let (xi, yi) = (x as i32, y as i32);
        match mode {
            GhostMode::EyesOnly => {
                if in_pupil(xi, yi, dir) {
                    Some(DARK_BLUE)
                } else if in_eye_white(xi, yi) {
                    Some(WHITE)
                } else {
                    None
                }
            }
            GhostMode::Normal => {
                if in_pupil(xi, yi, dir) {
                    Some(DARK_BLUE)
                } else if in_eye_white(xi, yi) {
                    Some(WHITE)
                } else if ghost_body_mask(x, y, skirt) {
                    Some(body)
                } else {
                    None
                }
            }
            GhostMode::FrightBlue | GhostMode::FrightWhite => {
                let (face_col, body_col) = if mode == GhostMode::FrightBlue {
                    (PEACH, DARK_BLUE)
                } else {
                    (RED, WHITE)
                };
                let face_dot = ((4..=5).contains(&xi) || (10..=11).contains(&xi))
                    && (6..=7).contains(&yi);
                let mouth = (yi == 10 && matches!(xi, 4 | 7 | 10))
                    || (yi == 11 && (3..=12).contains(&xi))
                    || (yi == 12 && matches!(xi, 5 | 8 | 11));
                if face_dot || mouth {
                    Some(face_col)
                } else if ghost_body_mask(x, y, skirt) {
                    Some(body_col)
                } else {
                    None
                }
            }
        }
    })
}

fn in_circle(x: i32, y: i32, cx: f32, cy: f32, r: f32) -> bool {
    let dx = x as f32 - cx;
    let dy = y as f32 - cy;
    dx * dx + dy * dy <= r * r
}

fn stem_leaf(x: i32, y: i32) -> Option<[u8; 3]> {
    // Brown stem leaning right plus green leaf at top.
    if (x == 8 && (3..=6).contains(&y)) || (x == 9 && (2..=3).contains(&y)) {
        return Some(BROWN);
    }
    if in_circle(x, y, 11.0, 2.5, 2.2) {
        return Some(GREEN);
    }
    None
}

/// 16x16 fruit art per kind index (Cherry, Strawberry, Peach, Apple, Melon, Galaxian, Bell, Key).
pub fn fruit_image(kind_index: usize) -> Image {
    image_from_fn(16, 16, move |x, y| {
        let (xi, yi) = (x as i32, y as i32);
        match kind_index {
            0 => {
                // Cherry: two distinct red cherries (left higher), thin tan
                // diagonal stems converging to a top point, 1px highlights.
                let left_stem = matches!((xi, yi), (5, 8) | (6, 7) | (7, 6) | (8, 6) | (9, 5) | (10, 4) | (11, 4));
                let right_stem = matches!((xi, yi), (11, 9) | (11, 8) | (12, 7) | (12, 6) | (12, 5) | (12, 4));
                if left_stem || right_stem {
                    return Some(TAN);
                }
                if (xi == 4 && yi == 9) || (xi == 10 && yi == 11) {
                    return Some(WHITE);
                }
                if in_circle(xi, yi, 5.0, 11.0, 3.0) || in_circle(xi, yi, 11.0, 12.5, 3.0) {
                    return Some(RED);
                }
                None
            }
            1 => {
                // Strawberry: pointed red body (wide top tapering to a
                // bottom point), green leafy calyx, white seeds.
                let half_w: i32 = match yi {
                    6 | 7 => 5,
                    8 | 9 => 4,
                    10 | 11 => 3,
                    12 => 2,
                    13 => 1,
                    14 => 0,
                    _ => -1,
                };
                if half_w >= 0 && (xi - 8).abs() <= half_w {
                    if matches!((xi, yi), (6, 8) | (9, 10) | (7, 11) | (8, 12) | (8, 13)) {
                        return Some(WHITE);
                    }
                    return Some(RED);
                }
                if (3..=12).contains(&xi) && yi == 5 { return Some(GREEN); }
                if (5..=10).contains(&xi) && yi == 4 { return Some(GREEN); }
                None
            }
            2 => {
                // Peach: orange body, tan shade and crease, stem and leaf.
                if let Some(c) = stem_leaf(xi, yi) { return Some(c); }
                if in_circle(xi, yi, 8.0, 10.0, 5.6) {
                    let crease = yi >= 5 && xi == 8 - (yi - 5) / 3 && yi <= 13;
                    if crease || xi >= 10 { return Some(TAN); }
                    return Some(ORANGE);
                }
                None
            }
            3 => {
                // Apple: red with a top dent, stem and leaf.
                if let Some(c) = stem_leaf(xi, yi) { return Some(c); }
                if in_circle(xi, yi, 8.0, 10.5, 5.6) && !(xi == 8 && yi <= 6) {
                    if in_circle(xi, yi, 6.0, 8.0, 1.4) { return Some(WHITE); }
                    return Some(RED);
                }
                None
            }
            4 => {
                // Melon: green oval with curved teal ribs.
                if xi == 8 && (2..=4).contains(&yi) { return Some(TAN); }
                if in_circle(xi, yi, 8.0, 9.5, 6.0) {
                    let rib = ((xi - 8).abs() - (2 + (yi as i32 - 4).abs() / 3)) == 0;
                    if rib || xi == 8 { return Some(TEAL); }
                    return Some(GREEN);
                }
                None
            }
            5 => {
                // Galaxian flagship: red hull, blue wings, yellow cockpit.
                if (6..=9).contains(&xi) && (2..=7).contains(&yi) {
                    if (7..=8).contains(&xi) && (4..=5).contains(&yi) { return Some(YELLOW); }
                    return Some(RED);
                }
                let wing_in = 2 + (yi - 5).max(0) / 2;
                if xi >= wing_in && xi <= 5 && (5..=10).contains(&yi) { return Some(WALL_BLUE); }
                if xi <= 15 - wing_in && xi >= 10 && (5..=10).contains(&yi) { return Some(WALL_BLUE); }
                if (4..=11).contains(&xi) && (11..=13).contains(&yi) { return Some(RED); }
                if xi == 7 || xi == 8 {
                    if (14..=15).contains(&yi) { return Some(YELLOW); }
                }
                None
            }
            6 => {
                // Bell: yellow dome with PROM light-blue band, attached clapper.
                if (6..=9).contains(&xi) && (1..=2).contains(&yi) { return Some(YELLOW); }
                if in_circle(xi, yi, 8.0, 7.0, 5.2) && yi <= 11 {
                    if (9..=10).contains(&yi) { return Some(SKY); }
                    return Some(YELLOW);
                }
                if (7..=8).contains(&xi) && (11..=12).contains(&yi) { return Some(ORANGE); }
                if in_circle(xi, yi, 8.0, 12.8, 1.7) { return Some(ORANGE); }
                None
            }
            _ => {
                // Key: light-blue bow ring, yellow diagonal shaft and teeth.
                if in_circle(xi, yi, 5.0, 5.0, 3.2) && !in_circle(xi, yi, 5.0, 5.0, 1.6) {
                    return Some(SKY);
                }
                let shaft = (5..=11).contains(&xi) && (5..=12).contains(&yi)
                    && (xi - yi).abs() <= 1 && !in_circle(xi, yi, 5.0, 5.0, 1.7);
                if shaft { return Some(YELLOW); }
                if (xi == 11 && (10..=13).contains(&yi)) || (yi == 12 && (9..=12).contains(&xi)) {
                    return Some(YELLOW);
                }
                None
            }
        }
    })
}

// ---------------------------------------------------------------------------
// 8x8 font: 5x7 glyphs centered in an 8x8 tile, white on transparent.
// ---------------------------------------------------------------------------

pub fn glyph_rows(c: char) -> [&'static str; 7] {
    match c {
        'A' => ["01110","10001","10001","11111","10001","10001","10001"],
        'B' => ["11110","10001","10001","11110","10001","10001","11110"],
        'C' => ["01110","10001","10000","10000","10000","10001","01110"],
        'D' => ["11100","10010","10001","10001","10001","10010","11100"],
        'E' => ["11111","10000","10000","11110","10000","10000","11111"],
        'F' => ["11111","10000","10000","11110","10000","10000","10000"],
        'G' => ["01110","10001","10000","10111","10001","10001","01111"],
        'H' => ["10001","10001","10001","11111","10001","10001","10001"],
        'I' => ["01110","00100","00100","00100","00100","00100","01110"],
        'J' => ["00111","00010","00010","00010","00010","10010","01100"],
        'K' => ["10001","10010","10100","11000","10100","10010","10001"],
        'L' => ["10000","10000","10000","10000","10000","10000","11111"],
        'M' => ["10001","11011","10101","10101","10001","10001","10001"],
        'N' => ["10001","11001","10101","10011","10001","10001","10001"],
        'O' => ["01110","10001","10001","10001","10001","10001","01110"],
        'P' => ["11110","10001","10001","11110","10000","10000","10000"],
        'Q' => ["01110","10001","10001","10001","10101","10010","01101"],
        'R' => ["11110","10001","10001","11110","10100","10010","10001"],
        'S' => ["01111","10000","10000","01110","00001","00001","11110"],
        'T' => ["11111","00100","00100","00100","00100","00100","00100"],
        'U' => ["10001","10001","10001","10001","10001","10001","01110"],
        'V' => ["10001","10001","10001","10001","10001","01010","00100"],
        'W' => ["10001","10001","10001","10101","10101","11011","10001"],
        'X' => ["10001","10001","01010","00100","01010","10001","10001"],
        'Y' => ["10001","10001","01010","00100","00100","00100","00100"],
        'Z' => ["11111","00001","00010","00100","01000","10000","11111"],
        '0' => ["01110","10001","10001","10001","10001","10001","01110"],
        '1' => ["00100","01100","10100","00100","00100","00100","11111"],
        '2' => ["01110","10001","00001","00010","00100","01000","11111"],
        '3' => ["11111","00010","00100","00010","00001","10001","01110"],
        '4' => ["00010","00110","01010","10010","11111","00010","00010"],
        '5' => ["11111","10000","11110","00001","00001","10001","01110"],
        '6' => ["00110","01000","10000","11110","10001","10001","01110"],
        '7' => ["11111","00001","00010","00100","01000","01000","01000"],
        '8' => ["01110","10001","10001","01110","10001","10001","01110"],
        '9' => ["01110","10001","10001","01111","00001","00010","01100"],
        '!' => ["00100","00100","00100","00100","00100","00000","00100"],
        '.' => ["00000","00000","00000","00000","00000","00000","00100"],
        '\'' => ["00100","00100","01000","00000","00000","00000","00000"],
        '-' => ["00000","00000","00000","01110","00000","00000","00000"],
        '/' => ["00001","00010","00010","00100","01000","01000","10000"],
        _ => ["00000","00000","00000","00000","00000","00000","00000"],
    }
}

pub fn glyph_image(c: char) -> Image {
    let rows = glyph_rows(c);
    image_from_fn(8, 8, |x, y| {
        if y == 7 || x == 0 || x == 7 {
            return None;
        }
        let gx = x - 1;
        if gx > 4 {
            return None;
        }
        if rows[y as usize].as_bytes()[gx as usize] == b'1' {
            // Pure white texture so Sprite tint multiplies to exact PROM values.
            Some([255, 255, 255])
        } else {
            None
        }
    })
}

pub fn dot_image() -> Image {
    image_from_fn(8, 8, |x, y| {
        if (3..=4).contains(&x) && (3..=4).contains(&y) { Some(PEACH) } else { None }
    })
}

pub fn energizer_image() -> Image {
    image_from_fn(8, 8, |x, y| {
        let dx = x as f32 - 3.5;
        let dy = y as f32 - 3.5;
        if dx * dx + dy * dy <= 16.0 { Some(PEACH) } else { None }
    })
}

/// Bake the full 224x288 frame background: black field, maze wall outlines
/// (rounded 2px strokes inset inside wall tiles, so corridors read wide;
/// the perimeter is the same single frame), and the house door in-line in
/// the top wall.
pub fn bake_maze(wall: [u8; 3]) -> Image {
    let (w, h) = (224u32, 288u32);
    let mut px = vec![0u8; (w * h * 4) as usize];
    let set = |px: &mut Vec<u8>, sx: i32, sy: i32, c: [u8; 3]| {
        if sx >= 0 && sx < 224 && sy >= 0 && sy < 288 {
            let i = ((sy as u32 * w + sx as u32) * 4) as usize;
            px[i] = c[0];
            px[i + 1] = c[1];
            px[i + 2] = c[2];
            px[i + 3] = 255;
        }
    };
    // Opaque black background everywhere in the baked frame.
    for i in (0..px.len()).step_by(4) {
        px[i + 3] = 255;
    }
    let off = HUD_TOP_PX as i32;
    for r in 0..ROWS {
        for c in 0..COLS {
            if walkable(c, r) {
                continue;
            }
            let (x0, y0) = (c * 8, r * 8 + off);
            let west = walkable(c - 1, r);
            let east = walkable(c + 1, r);
            let north = walkable(c, r - 1);
            let south = walkable(c, r + 1);
            if west {
                for dy in 0..8 {
                    set(&mut px, x0 + 4, y0 + dy, wall);
                    set(&mut px, x0 + 5, y0 + dy, wall);
                }
            }
            if east {
                for dy in 0..8 {
                    set(&mut px, x0 + 3, y0 + dy, wall);
                    set(&mut px, x0 + 2, y0 + dy, wall);
                }
            }
            if north {
                for dx in 0..8 {
                    set(&mut px, x0 + dx, y0 + 4, wall);
                    set(&mut px, x0 + dx, y0 + 5, wall);
                }
            }
            if south {
                for dx in 0..8 {
                    set(&mut px, x0 + dx, y0 + 3, wall);
                    set(&mut px, x0 + dx, y0 + 2, wall);
                }
            }
            // Concave diagonal corners: only the diagonal tile is open.
            // Two diagonal step pixels curve the inner corner.
            let corners = [
                (walkable(c - 1, r - 1) && !west && !north, x0 + 4, y0 + 4, x0 + 5, y0 + 5),
                (walkable(c + 1, r - 1) && !east && !north, x0 + 3, y0 + 4, x0 + 2, y0 + 5),
                (walkable(c - 1, r + 1) && !west && !south, x0 + 4, y0 + 3, x0 + 5, y0 + 2),
                (walkable(c + 1, r + 1) && !east && !south, x0 + 3, y0 + 3, x0 + 2, y0 + 2),
            ];
            for (hit, cx, cy, ex, ey) in corners {
                if hit {
                    set(&mut px, cx, cy, wall);
                    set(&mut px, ex, ey, wall);
                }
            }
        }
    }
    // Rounded convex corners: where a wall block turns a convex corner
    // (two adjacent edges open, the other two closed), trim both line
    // stubs past the junction and keep the inner diagonal pixel, giving
    // a radius-2 rounded join with no tick protrusions.
    for r in 0..ROWS {
        for c in 0..COLS {
            if walkable(c, r) {
                continue;
            }
            let (x0, y0) = (c * 8, r * 8 + off);
            let west = walkable(c - 1, r);
            let east = walkable(c + 1, r);
            let north = walkable(c, r - 1);
            let south = walkable(c, r + 1);
            let mut blacks: Vec<(i32, i32)> = Vec::new();
            if north && west && !east && !south {
                // NW corner at (x0+4, y0+4); keep (x0+5, y0+5).
                blacks.extend([(x0 + 4, y0 + 4), (x0 + 5, y0 + 4), (x0 + 4, y0 + 5)]);
                for k in 0..4 {
                    blacks.push((x0 + 4, y0 + k));
                    blacks.push((x0 + 5, y0 + k));
                    blacks.push((x0 + k, y0 + 4));
                    blacks.push((x0 + k, y0 + 5));
                }
            }
            if north && east && !west && !south {
                // NE corner at (x0+3, y0+4); keep (x0+2, y0+5).
                blacks.extend([(x0 + 3, y0 + 4), (x0 + 2, y0 + 4), (x0 + 3, y0 + 5)]);
                for k in 0..4 {
                    blacks.push((x0 + 3, y0 + k));
                    blacks.push((x0 + 2, y0 + k));
                    blacks.push((x0 + 4 + k, y0 + 4));
                    blacks.push((x0 + 4 + k, y0 + 5));
                }
            }
            if south && west && !north && !east {
                // SW corner at (x0+4, y0+3); keep (x0+5, y0+2).
                blacks.extend([(x0 + 4, y0 + 3), (x0 + 5, y0 + 3), (x0 + 4, y0 + 2)]);
                for k in 0..4 {
                    blacks.push((x0 + 4, y0 + 4 + k));
                    blacks.push((x0 + 5, y0 + 4 + k));
                    blacks.push((x0 + k, y0 + 3));
                    blacks.push((x0 + k, y0 + 2));
                }
            }
            if south && east && !north && !west {
                // SE corner at (x0+3, y0+3); keep (x0+2, y0+2).
                blacks.extend([(x0 + 3, y0 + 3), (x0 + 2, y0 + 3), (x0 + 3, y0 + 2)]);
                for k in 0..4 {
                    blacks.push((x0 + 3, y0 + 4 + k));
                    blacks.push((x0 + 2, y0 + 4 + k));
                    blacks.push((x0 + 4 + k, y0 + 3));
                    blacks.push((x0 + 4 + k, y0 + 2));
                }
            }
            for (cx, cy) in blacks {
                set(&mut px, cx, cy, BLACK);
            }
        }
    }
    // No extra outer border: the bake loop's inset-4 strokes already draw
    // the single perimeter frame (top y=off+3, bottom y=off+244,
    // sides x=3 and x=220). Chamfer the tunnel mouth corners where the
    // corridor boundary lines meet the screen edge.
    let mouth_top = off + (TUNNEL_ROW - 1) * 8 + 3;
    let mouth_bot = off + (TUNNEL_ROW + 1) * 8 + 4;
    for &ex in &[0i32, 223] {
        set(&mut px, ex, mouth_top, BLACK);
        set(&mut px, ex, mouth_top - 1, BLACK);
        set(&mut px, ex, mouth_top + 1, wall);
        set(&mut px, ex, mouth_top + 2, wall);
        set(&mut px, ex, mouth_bot, BLACK);
        set(&mut px, ex, mouth_bot + 1, BLACK);
        set(&mut px, ex, mouth_bot - 1, wall);
        set(&mut px, ex, mouth_bot - 2, wall);
    }
    // Explicit rounded perimeter frame (2px), matching the stroke the
    // edge tiles draw (top rows off+2..3, bottom off+244..5, left cols
    // 2..3, right cols 220..221) so the corners are complete and round.
    for sx in 6..218 {
        set(&mut px, sx, off + 2, wall);
        set(&mut px, sx, off + 3, wall);
        set(&mut px, sx, off + 244, wall);
        set(&mut px, sx, off + 245, wall);
    }
    for sy in (off + 5)..(off + 243) {
        // Tunnel gap: the tile-drawn boundary lines fill the lips.
        if sy >= off + 106 && sy <= off + 125 {
            continue;
        }
        set(&mut px, 2, sy, wall);
        set(&mut px, 3, sy, wall);
        set(&mut px, 220, sy, wall);
        set(&mut px, 221, sy, wall);
    }
    // Frame corner arcs (radius ~3 staircase).
    let corner_px: [(i32, i32); 16] = [
        // top-left
        (4, off + 3), (5, off + 3), (3, off + 4), (4, off + 4),
        // top-right
        (218, off + 3), (219, off + 3), (220, off + 4), (221, off + 4),
        // bottom-left
        (4, off + 244), (5, off + 244), (3, off + 243), (4, off + 243),
        // bottom-right
        (218, off + 244), (219, off + 244), (220, off + 243), (221, off + 243),
    ];
    for (cx, cy) in corner_px {
        set(&mut px, cx, cy, wall);
    }
    // Ghost-house door: PROM Pink segment 16x2 sitting in the house top
    // wall line (row 12 north inset line, maze y 100-101), replacing blue.
    for sy in (12 * 8 + 4)..(12 * 8 + 6) {
        for sx in 104..120 {
            set(&mut px, sx, sy + off, PINK);
        }
    }
    make_image(w, h, px)
}

// ---------------------------------------------------------------------------
// Texture handle bundle
// ---------------------------------------------------------------------------

#[derive(Clone)]
pub struct Art {
    /// [dir_idx (R,U,L,D)][0=wide,1=half,2=closed]
    pub pac: Vec<Vec<Handle<Image>>>,
    pub pac_icon: Handle<Image>,
    pub pac_death: Vec<Handle<Image>>,
    /// [kind][dir_idx][skirt]
    pub ghost: Vec<Vec<Vec<Handle<Image>>>>,
    pub fright: Vec<Handle<Image>>,
    pub fright_white: Vec<Handle<Image>>,
    /// [dir_idx]
    pub eyes: Vec<Handle<Image>>,
    pub fruit: Vec<Handle<Image>>,
    pub dot: Handle<Image>,
    pub energizer: Handle<Image>,
    pub glyphs: HashMap<char, Handle<Image>>,
    pub blank: Handle<Image>,
    pub maze_blue: Handle<Image>,
    pub maze_white: Handle<Image>,
}

const CHARS: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789!. '-/";

impl Art {
    pub fn build(images: &mut Assets<Image>) -> Self {
        let dirs = [Dir::Right, Dir::Up, Dir::Left, Dir::Down];
        let mut pac: Vec<Vec<Handle<Image>>> = Vec::new();
        for d in dirs {
            let mut row = Vec::new();
            for half in [35.0f32, 17.0, 0.0] {
                row.push(images.add(pac_frame(d, half)));
            }
            pac.push(row);
        }
        let pac_death: Vec<Handle<Image>> = pac_death_frames().into_iter().map(|im| images.add(im)).collect();
        let mut ghost: Vec<Vec<Vec<Handle<Image>>>> = Vec::new();
        for kind in 0..4 {
            let mut by_dir = Vec::new();
            for d in dirs {
                let mut pair = Vec::new();
                for skirt in 0..2 {
                    pair.push(images.add(ghost_frame(ghost_body_color(kind), d, skirt, GhostMode::Normal)));
                }
                by_dir.push(pair);
            }
            ghost.push(by_dir);
        }
        let fright: Vec<Handle<Image>> = (0..2)
            .map(|s| images.add(ghost_frame(DARK_BLUE, Dir::Right, s, GhostMode::FrightBlue)))
            .collect();
        let fright_white: Vec<Handle<Image>> = (0..2)
            .map(|s| images.add(ghost_frame(WHITE, Dir::Right, s, GhostMode::FrightWhite)))
            .collect();
        let eyes: Vec<Handle<Image>> = dirs
            .iter()
            .map(|&d| images.add(ghost_frame(WHITE, d, 0, GhostMode::EyesOnly)))
            .collect();
        let fruit: Vec<Handle<Image>> = (0..8).map(|i| images.add(fruit_image(i))).collect();
        let mut glyphs: HashMap<char, Handle<Image>> = HashMap::new();
        for c in CHARS.chars() {
            glyphs.insert(c, images.add(glyph_image(c)));
        }
        Art {
            pac,
            pac_icon: images.add(pac_icon_frame()),
            pac_death,
            ghost,
            fright,
            fright_white,
            eyes,
            fruit,
            dot: images.add(dot_image()),
            energizer: images.add(energizer_image()),
            glyphs,
            blank: images.add(glyph_image(' ')),
            maze_blue: images.add(bake_maze(WALL_BLUE)),
            maze_white: images.add(bake_maze(WHITE)),
        }
    }

    pub fn glyph(&self, c: char) -> Handle<Image> {
        self.glyphs.get(&c).cloned().unwrap_or_else(|| self.blank.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opaque_count(img: &Image) -> usize {
        img.data.as_ref().unwrap().chunks(4).filter(|p| p[3] > 0).count()
    }

    #[test]
    fn pac_closed_disc_is_not_full_bleed() {
        let closed = pac_frame(Dir::Right, 0.0);
        let n = opaque_count(&closed);
        // Radius-7 disc in a 16x16 sprite: ~150px, well under the 256px cell.
        assert!((140..=165).contains(&n), "closed disc pixels: {n}");
        let wide = pac_frame(Dir::Right, 32.0);
        assert!(opaque_count(&wide) < n, "wide wedge must remove pixels");
    }

    #[test]
    fn death_starburst_is_thin_rays_not_a_disc() {
        let frames = pac_death_frames();
        assert_eq!(frames.len(), 11);
        let star = &frames[10];
        let n = opaque_count(star);
        assert!(n <= 40, "starburst pixels: {n}");
        // First opening frame is already open (wedge missing at top center).
        let first = &frames[0];
        let data = first.data.as_ref().unwrap();
        let alpha = |x: usize, y: usize| data[(y * 16 + x) * 4 + 3];
        assert_eq!(alpha(7, 1), 0, "top-center must be cut in first death frame");
    }

    #[test]
    fn strawberry_points_down_and_key_shaft_connects() {
        let px_of = |img: &Image, x: usize, y: usize| -> [u8; 4] {
            let data = img.data.as_ref().unwrap();
            let i = (y * 16 + x) * 4;
            [data[i], data[i + 1], data[i + 2], data[i + 3]]
        };
        let berry = fruit_image(1);
        assert_eq!(px_of(&berry, 8, 14), [252, 0, 0, 255], "strawberry tip at bottom centre");
        assert_eq!(px_of(&berry, 3, 14)[3], 0, "strawberry corners empty at bottom row");
        assert_eq!(px_of(&berry, 3, 6), [252, 0, 0, 255], "strawberry wide at top");
        let key = fruit_image(7);
        assert_eq!(px_of(&key, 9, 9), [252, 252, 0, 255], "key shaft connects bow to teeth");
        assert_eq!(px_of(&key, 5, 5)[3], 0, "key bow interior stays hollow");
    }

    #[test]
    fn maze_bake_has_rounded_walls_and_pink_door() {
        let img = bake_maze(WALL_BLUE);
        let data = img.data.as_ref().unwrap();
        let px = |x: usize, y: usize| -> [u8; 4] {
            let i = (y * 224 + x) * 4;
            [data[i], data[i + 1], data[i + 2], data[i + 3]]
        };
        // West inset-4 line of the row-1 center wall tile (col 13): 2px at x=108..109.
        assert_eq!(px(108, 36), [36, 36, 255, 255]);
        assert_eq!(px(109, 36), [36, 36, 255, 255], "wall strokes are 2px wide");
        assert_eq!(px(110, 36), [0, 0, 0, 255], "stroke is exactly 2px wide");
        // Door segment is PROM Pink in the house top wall line (screen y=124, x=110).
        assert_eq!(px(110, 124), [252, 180, 255, 255]);
        // Single inset perimeter frame: top lines at y=off+2..3=26..27, nothing at y=24.
        assert_eq!(px(100, 27), [36, 36, 255, 255]);
        assert_eq!(px(100, 24), [0, 0, 0, 255], "no outer double-rule line");
        // Rounded frame corner: left arm present, top arm starts at x=6 on row 26.
        assert_eq!(px(6, 26), [36, 36, 255, 255]);
        assert_eq!(px(2, 40), [36, 36, 255, 255]);
    }
}


