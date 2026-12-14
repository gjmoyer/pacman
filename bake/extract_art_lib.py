#!/usr/bin/env python3
"""Extract the Pac-Man-mode drawing code (GPLv3 HTML5 remake) into a standalone
JS library for baking sprite textures. Usage: extract_art_lib.py <pacman.orig.js> <out bake_lib.js>"""
import sys

def block(src, start_marker, end_marker):
    i = src.index(start_marker)
    j = src.index(end_marker, i + len(start_marker))
    return src[i:j]

def main():
    src_path, out_path = sys.argv[1], sys.argv[2]
    src = open(src_path).read()
    parts = [
        block(src, '//@line 1 "src/direction.js"\n', '//@line 1 "src/Map.js"\n'),
        block(src, '//@line 1 "src/Map.js"\n', '//@line 1 "src/colors.js"\n'),
        block(src, '//@line 1 "src/sprites.js"\n', '//@line 1 "src/Actor.js"\n'),
        # Pac-Man (1980) maze only
        block(src, 'var mapPacman = new Map(28, 36, (\n', '// Levels are grouped into'),
    ]
    lib = "\n".join(parts)
    # Standalone stubs for globals referenced only by unused helpers
    prefix = "var gameMode = 0; var map = null;\n"
    open(out_path, "w").write(prefix + lib + "\n")
    print(f"wrote {out_path} ({len(lib)} bytes)")

if __name__ == "__main__":
    main()
