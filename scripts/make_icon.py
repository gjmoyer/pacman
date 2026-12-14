#!/usr/bin/env python3
"""Generates app/icon.png (1024x1024) from the baked sprite assets."""
from PIL import Image, ImageDraw
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SPRITES = ROOT / "assets" / "sprites"
S = 1024

# Rounded-square background (standard macOS icon margins: 100px inset).
grad = Image.new("RGBA", (S, S), (0, 0, 0, 0))
gd = ImageDraw.Draw(grad)
for y in range(S):
    t = y / (S - 1)
    gd.line([(0, y), (S, y)], fill=(int(10 + 8 * t), int(10 + 10 * t), int(34 + 30 * t), 255))
mask = Image.new("L", (S, S), 0)
ImageDraw.Draw(mask).rounded_rectangle([100, 100, S - 100, S - 100], radius=185, fill=255)
bg = Image.composite(grad, Image.new("RGBA", (S, S), (0, 0, 0, 0)), mask)

# Subtle blue maze frame lines inside the tile.
maze = Image.new("RGBA", (S, S), (0, 0, 0, 0))
mzd = ImageDraw.Draw(maze)
blue = (36, 36, 255, 150)
mzd.rounded_rectangle([150, 150, S - 150, S - 150], radius=140, outline=blue, width=14)
mzd.line([(150, 300), (330, 300)], fill=blue, width=12)
mzd.line([(S - 330, 300), (S - 150, 300)], fill=blue, width=12)
mzd.line([(150, 724), (330, 724)], fill=blue, width=12)
mzd.line([(S - 330, 724), (S - 150, 724)], fill=blue, width=12)
maze.putalpha(Image.composite(maze.getchannel("A"), Image.new("L", (S, S), 0), mask))
bg = Image.alpha_composite(bg, maze)


def load(name, size):
    sp = Image.open(SPRITES / name).convert("RGBA")
    return sp.resize((size, size), Image.LANCZOS)


# Ghosts across the top: Blinky, Pinky, Inky, Clyde.
for name, cx, cy in [
    ("ghost_0_r_0.png", 178, 262),
    ("ghost_1_r_0.png", 388, 222),
    ("ghost_2_r_0.png", 598, 222),
    ("ghost_3_r_0.png", 810, 262),
]:
    g = load(name, 210)
    bg.alpha_composite(g, (cx - 105, cy - 105))

# Large Pac-Man facing right toward the dots.
bg.alpha_composite(load("pac_r_wide.png", 460), (150, 470))

# Dot trail.
for i, x in enumerate([590, 670, 750]):
    dot = load("dot.png", 68)
    bg.alpha_composite(dot, (x, 632 + i * 3))

out = Image.new("RGBA", (S, S), (0, 0, 0, 0))
out.paste(bg, (0, 0), mask)
out.save(ROOT / "app" / "icon.png")
print("wrote app/icon.png")
