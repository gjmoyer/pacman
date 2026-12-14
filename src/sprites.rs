//! Baked Pac-Man (1980) sprite/maze/font textures.
//!
//! The PNGs in `assets/` are baked at 6x the logical arcade resolution from the
//! drawing routines of Shaun Williams' GPLv3 HTML5 Pac-Man remake (Pac-Man mode
//! only): smooth vector Pac-Man/ghost/fruit art, the arcade maze and the ArcadeR
//! font. See `bake/` for the bake pipeline. Textures are decoded once at startup
//! and sampled linearly so they stay crisp at any window size.
use bevy::asset::RenderAssetUsages;
use bevy::image::ImageSampler;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use std::collections::HashMap;

include!("assets_gen.rs");

/// All baked textures are rendered at this multiple of the logical arcade scale.
pub const BAKE_SCALE: u32 = 6;
/// Logical world size (and art bounds) of actor sprites (Pac-Man, ghosts).
pub const ACTOR_CELL: f32 = 16.0;
/// Logical world size of fruit sprites (baked slightly larger so nothing clips).
pub const FRUIT_CELL: f32 = 18.0;
/// Logical world size of the Pac-Man death animation frames.
pub const DEATH_CELL: f32 = 18.0;
/// Logical size of a text glyph cell.
pub const GLYPH_CELL: f32 = 8.0;

fn make_image_linear(width: u32, height: u32, pixels: Vec<u8>) -> Image {
    debug_assert_eq!(pixels.len(), (width * height * 4) as usize);
    let mut img = Image::new(
        Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        pixels,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    img.sampler = ImageSampler::linear();
    img
}

fn decode_png(bytes: &[u8]) -> Image {
    let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    let mut reader = decoder.read_info().expect("PNG header");
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).expect("PNG frame");
    assert_eq!(
        info.color_type,
        png::ColorType::Rgba,
        "baked PNGs are expected to be RGBA"
    );
    assert_eq!(info.bit_depth, png::BitDepth::Eight);
    let pixels = buf[..info.buffer_size()].to_vec();
    make_image_linear(info.width, info.height, pixels)
}

fn baked(name: &str) -> &'static BakedSprite {
    SPRITES
        .iter()
        .find(|s| s.name == name)
        .unwrap_or_else(|| panic!("missing baked sprite: {name}"))
}

fn add_baked(images: &mut Assets<Image>, name: &str) -> Handle<Image> {
    let sp = baked(name);
    let img = decode_png(sp.png);
    debug_assert_eq!(
        (img.width(), img.height()),
        (sp.w * BAKE_SCALE, sp.h * BAKE_SCALE),
        "{name}: baked PNG dimensions do not match its declared logical cell"
    );
    images.add(img)
}

// ---------------------------------------------------------------------------
// Texture handle bundle
// ---------------------------------------------------------------------------

const CHARS: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789!. '-/";

/// (dir tag, mouth tag) order used by `pac[dir_idx][mouth_idx]`:
/// dirs: Right, Up, Left, Down; mouths: wide, half, closed.
const PAC_DIR_TAGS: [&str; 4] = ["r", "u", "l", "d"];
const PAC_MOUTH_TAGS: [&str; 3] = ["wide", "half", "closed"];
/// Ghost sprite direction tags in the same dir order (Right, Up, Left, Down).
const GHOST_DIR_TAGS: [&str; 4] = ["r", "u", "l", "d"];

/// All sprite handles grouped the same way the renderer consumes them.
#[derive(Clone)]
pub struct Art {
    /// `[dir_idx (R,U,L,D)][0=wide, 1=half, 2=closed]`
    pub pac: Vec<Vec<Handle<Image>>>,
    pub pac_icon: Handle<Image>,
    pub pac_death: Vec<Handle<Image>>,
    /// `[kind][dir_idx][skirt_frame]`
    pub ghost: Vec<Vec<Vec<Handle<Image>>>>,
    pub fright: Vec<Handle<Image>>,
    pub fright_white: Vec<Handle<Image>>,
    /// `[dir_idx]`
    pub eyes: Vec<Handle<Image>>,
    pub fruit: Vec<Handle<Image>>,
    pub dot: Handle<Image>,
    pub energizer: Handle<Image>,
    pub glyphs: HashMap<char, Handle<Image>>,
    pub blank: Handle<Image>,
    pub maze_blue: Handle<Image>,
    pub maze_white: Handle<Image>,
}

impl Art {
    /// Decodes all baked PNGs into Bevy images and returns the handles.
    pub fn build(images: &mut Assets<Image>) -> Self {
        let mut pac: Vec<Vec<Handle<Image>>> = Vec::new();
        for d in PAC_DIR_TAGS {
            let mut row = Vec::new();
            for m in PAC_MOUTH_TAGS {
                row.push(add_baked(images, &format!("pac_{d}_{m}")));
            }
            pac.push(row);
        }
        let pac_icon = add_baked(images, "pac_icon");
        let pac_death: Vec<Handle<Image>> = (0..11)
            .map(|i| add_baked(images, &format!("pac_death_{i:02}")))
            .collect();
        let mut ghost: Vec<Vec<Vec<Handle<Image>>>> = Vec::new();
        for kind in 0..4 {
            let mut by_dir = Vec::new();
            for d in GHOST_DIR_TAGS {
                let mut pair = Vec::new();
                for skirt in 0..2 {
                    pair.push(add_baked(images, &format!("ghost_{kind}_{d}_{skirt}")));
                }
                by_dir.push(pair);
            }
            ghost.push(by_dir);
        }
        let fright: Vec<Handle<Image>> = (0..2)
            .map(|s| add_baked(images, &format!("fright_b_{s}")))
            .collect();
        let fright_white: Vec<Handle<Image>> = (0..2)
            .map(|s| add_baked(images, &format!("fright_w_{s}")))
            .collect();
        let eyes: Vec<Handle<Image>> = GHOST_DIR_TAGS
            .iter()
            .map(|d| add_baked(images, &format!("eyes_{d}")))
            .collect();
        let fruit: Vec<Handle<Image>> = (0..8)
            .map(|i| add_baked(images, &format!("fruit_{i}")))
            .collect();
        let mut glyphs: HashMap<char, Handle<Image>> = HashMap::new();
        for c in CHARS.chars() {
            glyphs.insert(c, add_baked(images, &format!("glyph_{:x}", c as u32)));
        }
        let blank = glyphs
            .get(&' ')
            .cloned()
            .unwrap_or_else(|| add_baked(images, "glyph_20"));
        let maze_blue = images.add(decode_png(MAZE_BLUE_PNG));
        let maze_white = images.add(decode_png(MAZE_WHITE_PNG));
        Art {
            pac,
            pac_icon,
            pac_death,
            ghost,
            fright,
            fright_white,
            eyes,
            fruit,
            dot: add_baked(images, "dot"),
            energizer: add_baked(images, "energizer"),
            glyphs,
            blank,
            maze_blue,
            maze_white,
        }
    }

    pub fn glyph(&self, c: char) -> Handle<Image> {
        self.glyphs
            .get(&c)
            .cloned()
            .unwrap_or_else(|| self.blank.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn non_transparent(img: &Image) -> usize {
        img.data
            .as_ref()
            .unwrap()
            .chunks(4)
            .filter(|p| p[3] > 0)
            .count()
    }

    #[test]
    fn all_baked_pngs_decode_with_expected_dimensions() {
        assert!(SPRITES.len() >= 100, "expected the full baked sprite set");
        for sp in SPRITES {
            let img = decode_png(sp.png);
            assert_eq!(img.width(), sp.w * BAKE_SCALE, "{} width", sp.name);
            assert_eq!(img.height(), sp.h * BAKE_SCALE, "{} height", sp.name);
            if sp.name == "glyph_20" {
                assert_eq!(non_transparent(&img), 0, "space glyph must be blank");
            } else {
                assert!(non_transparent(&img) > 0, "{} is blank", sp.name);
            }
        }
    }

    #[test]
    fn maze_backgrounds_have_expected_size_and_walls() {
        for png in [MAZE_BLUE_PNG, MAZE_WHITE_PNG] {
            let img = decode_png(png);
            assert_eq!((img.width(), img.height()), (224 * BAKE_SCALE, 288 * BAKE_SCALE));
            assert!(non_transparent(&img) > 500_000, "maze should be mostly opaque");
        }
    }

    #[test]
    fn every_required_glyph_is_present() {
        for c in CHARS.chars() {
            let name = format!("glyph_{:x}", c as u32);
            let img = decode_png(baked(&name).png);
            if c == ' ' {
                assert_eq!(non_transparent(&img), 0, "space glyph must be blank");
            } else {
                assert!(non_transparent(&img) > 0, "glyph {c:?} is blank");
            }
        }
    }

    #[test]
    fn actor_sprite_cells_are_expected_logical_size() {
        for name in ["pac_r_wide", "ghost_0_r_0", "fright_b_0", "eyes_u", "pac_icon", "pac_r_closed"] {
            let sp = baked(name);
            assert_eq!((sp.w, sp.h), (16, 16), "{name}");
        }
        for i in 0..8 {
            let sp = baked(&format!("fruit_{i}"));
            assert_eq!((sp.w, sp.h), (18, 18), "fruit_{i}");
        }
        for i in 0..11 {
            let sp = baked(&format!("pac_death_{i:02}"));
            assert_eq!((sp.w, sp.h), (18, 18), "pac_death_{i:02}");
        }
    }
}
