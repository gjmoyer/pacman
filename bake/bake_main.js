// Bakes high-resolution Pac-Man (1980) sprites/maze/font from the GPLv3 HTML5
// remake's drawing routines (Pac-Man mode only). Called from run_bake.mjs.
(function () {
    const SCALE = 6;

    function makeCanvas(wLogical, hLogical) {
        const c = document.createElement('canvas');
        c.width = Math.round(wLogical * SCALE);
        c.height = Math.round(hLogical * SCALE);
        const ctx = c.getContext('2d');
        ctx.setTransform(SCALE, 0, 0, SCALE, 0, 0);
        return { c, ctx };
    }

    function alphaBounds(c) {
        const ctx = c.getContext('2d');
        const w = c.width, h = c.height;
        const d = ctx.getImageData(0, 0, w, h).data;
        let x0 = w, y0 = h, x1 = -1, y1 = -1;
        for (let y = 0; y < h; y++) {
            for (let x = 0; x < w; x++) {
                if (d[(y * w + x) * 4 + 3] > 0) {
                    if (x < x0) x0 = x;
                    if (x > x1) x1 = x;
                    if (y < y0) y0 = y;
                    if (y > y1) y1 = y;
                }
            }
        }
        if (x1 < 0) return null;
        return [x0 / SCALE, y0 / SCALE, (x1 + 1) / SCALE, (y1 + 1) / SCALE];
    }

    function pngBase64(c) {
        return c.toDataURL('image/png').split(',')[1];
    }

    function bakeSprite(w, h, drawFn) {
        const { c, ctx } = makeCanvas(w, h);
        ctx.save();
        drawFn(ctx);
        ctx.restore();
        return { w, h, bounds: alphaBounds(c), png: pngBase64(c) };
    }

    const DIRS = [
        ['r', DIR_RIGHT],
        ['u', DIR_UP],
        ['l', DIR_LEFT],
        ['d', DIR_DOWN],
    ];

    window.bakeAll = function () {
        const out = { sprites: {}, maze: {} };
        const sprites = out.sprites;

        // --- Pac-Man animation frames: [dir][wide(60deg), half(30deg), closed] ---
        // (35/17 deg in the original Rust art; the remake uses PI/3 and PI/6)
        for (const [dn, d] of DIRS) {
            sprites[`pac_${dn}_wide`] = bakeSprite(16, 16, (ctx) => drawPacmanSprite(ctx, 8, 8, d, Math.PI / 3));
            sprites[`pac_${dn}_half`] = bakeSprite(16, 16, (ctx) => drawPacmanSprite(ctx, 8, 8, d, Math.PI / 6));
            sprites[`pac_${dn}_closed`] = bakeSprite(16, 16, (ctx) => drawPacmanSprite(ctx, 8, 8, d, 0));
        }

        // Spare-life icon (same as the remake's HUD: left-facing, 0.85 scale)
        sprites['pac_icon'] = bakeSprite(16, 16, (ctx) => {
            ctx.translate(8, 8);
            ctx.scale(0.85, 0.85);
            drawPacmanSprite(ctx, 0, 0, DIR_LEFT, Math.PI / 6);
        });

        // Death animation: 8 mouth-opening frames (facing up) + 3 exploding frames
        const openTs = [0.12, 0.25, 0.38, 0.50, 0.62, 0.75, 0.87, 0.96];
        let di = 0;
        for (const t of openTs) {
            sprites[`pac_death_${String(di++).padStart(2, '0')}`] = bakeSprite(18, 18, (ctx) => {
                drawPacmanSprite(ctx, 9, 9, DIR_UP, t * Math.PI, 4 * t);
            });
        }
        for (const t of [0.35, 0.62, 0.88]) {
            sprites[`pac_death_${String(di++).padStart(2, '0')}`] = bakeSprite(18, 18, (ctx) => {
                drawPacmanSprite(ctx, 9, 9, DIR_UP, 0, 0, t, -3, 1 - t);
            });
        }

        // --- Ghosts ---
        const ghostColors = ['#FF0000', '#FFB8FF', '#00FFFF', '#FFB851'];
        for (let kind = 0; kind < 4; kind++) {
            for (const [dn, d] of DIRS) {
                for (let skirt = 0; skirt < 2; skirt++) {
                    sprites[`ghost_${kind}_${dn}_${skirt}`] = bakeSprite(16, 16, (ctx) => {
                        drawGhostSprite(ctx, 8, 8, skirt, d, false, false, false, ghostColors[kind]);
                    });
                }
            }
        }
        for (let skirt = 0; skirt < 2; skirt++) {
            sprites[`fright_b_${skirt}`] = bakeSprite(16, 16, (ctx) => {
                drawGhostSprite(ctx, 8, 8, skirt, DIR_UP, true, false, false, '#fff');
            });
            sprites[`fright_w_${skirt}`] = bakeSprite(16, 16, (ctx) => {
                drawGhostSprite(ctx, 8, 8, skirt, DIR_UP, true, true, false, '#fff');
            });
        }
        for (const [dn, d] of DIRS) {
            sprites[`eyes_${dn}`] = bakeSprite(16, 16, (ctx) => {
                drawGhostSprite(ctx, 8, 8, 0, d, false, false, true, '#fff');
            });
        }

        // --- Pac-Man (1980) fruit set ---
        const fruitFns = [drawCherry, drawStrawberry, drawOrange, drawApple, drawMelon, drawGalaxian, drawBell, drawKey];
        fruitFns.forEach((fn, i) => {
            sprites[`fruit_${i}`] = bakeSprite(18, 18, (ctx) => fn(ctx, 9, 9));
        });

        // --- Dots and energizers ---
        sprites['dot'] = bakeSprite(8, 8, (ctx) => {
            ctx.fillStyle = '#ffb8ae';
            ctx.fillRect(3, 3, 2, 2);
        });
        sprites['energizer'] = bakeSprite(8, 8, (ctx) => {
            ctx.fillStyle = '#ffb8ae';
            ctx.beginPath();
            ctx.arc(4, 4, 4, 0, Math.PI * 2);
            ctx.fill();
        });

        // --- ArcadeR glyphs (8x8 logical cells, white on transparent) ---
        const chars = "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789!. '-/";
        for (const ch of chars) {
            const code = ch.codePointAt(0).toString(16);
            sprites[`glyph_${code}`] = bakeSprite(8, 8, (ctx) => {
                if (ch === ' ') return;
                ctx.font = '8px ArcadeR';
                ctx.textBaseline = 'top';
                ctx.textAlign = 'left';
                ctx.fillStyle = '#ffffff';
                ctx.fillText(ch, 0, 0);
            });
        }

        // --- Maze background (224x288 logical -> 1344x1728 px) ---
        for (const [name, stroke] of [['maze_blue', '#2121ff'], ['maze_white', '#ffffff']]) {
            const { c, ctx } = makeCanvas(224, 288);
            ctx.fillStyle = '#000';
            ctx.fillRect(0, 0, 224, 288);

            // Ghost house door
            let i = 0;
            for (let y = 0; y < mapPacman.numRows; y++) {
                for (let x = 0; x < mapPacman.numCols; x++) {
                    if (mapPacman.currentTiles[i] === '-' && mapPacman.currentTiles[i + 1] === '-') {
                        ctx.fillStyle = '#ffb8de';
                        ctx.fillRect(x * tileSize, y * tileSize + tileSize - 2, tileSize * 2, 2);
                    }
                    i++;
                }
            }
            // Walls (same path code as the remake's ArcadeRenderer.drawMap)
            ctx.fillStyle = '#000';
            ctx.strokeStyle = stroke;
            for (let p = 0; p < mapPacman.paths.length; p++) {
                const path = mapPacman.paths[p];
                ctx.beginPath();
                ctx.moveTo(path[0].x, path[0].y);
                let j;
                for (j = 1; j < path.length; j++) {
                    if (path[j].cx !== undefined) {
                        ctx.quadraticCurveTo(path[j].cx, path[j].cy, path[j].x, path[j].y);
                    } else {
                        ctx.lineTo(path[j].x, path[j].y);
                    }
                }
                ctx.quadraticCurveTo(path[j - 1].x, path[0].y, path[0].x, path[0].y);
                ctx.fill();
                ctx.stroke();
            }
            out.maze[name] = { w: 224, h: 288, png: pngBase64(c) };
        }

        return out;
    };

    window.fontReady = async function () {
        await document.fonts.load('8px ArcadeR');
        await document.fonts.ready;
        return document.fonts.check('8px ArcadeR');
    };
})();
