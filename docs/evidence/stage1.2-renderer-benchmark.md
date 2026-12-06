# Stage 1.2: product renderer against the spike's renderer C

`cargo run --release -p pd-spike-terminal --bin compare` (2026-12-06, the same 4-core 2.1 GHz
Xeon VM as S1.2). The numbers are p95 times in ms over 240 frames, after 20 warm-up frames,
with JetBrains Mono at 14 px and scale factor 1.

They measure only the work of turning a frame's damage into row images, not Slint's painting.
Both renderers get the same bytes each frame. The product renderer also draws the cursor and
the selection, and resolves the theme palette.

| Grid | Workload | spike C p95 (ms) | product p95 (ms) | speed-up |
|---|---|---|---|---|
| 80×24 | typing, 1 char/frame | 0.069 | 0.020 | 3.4× |
| 80×24 | log stream, 40 lines/frame | 1.526 | 0.498 | 3.1× |
| 80×24 | full-screen redraw | 1.499 | 0.623 | 2.4× |
| 120×40 | typing, 1 char/frame | 0.110 | 0.027 | 4.0× |
| 120×40 | log stream, 40 lines/frame | 4.749 | 1.323 | 3.6× |
| 120×40 | full-screen redraw | 4.574 | 1.892 | 2.4× |
| 200×60 | typing, 1 char/frame | 0.158 | 0.042 | 3.7× |
| 200×60 | log stream, 40 lines/frame | 8.329 | 1.999 | 4.2× |
| 200×60 | full-screen redraw | 13.160 | 6.624 | 2.0× |

**Where the speed comes from.**
- Backgrounds: one slice fill per run of same-coloured cells and pixel line, not one blend per
  pixel.
- Glyphs: cached cropped to their ink, and only covered pixels are blended. Pixels that are
  fully covered are copied, not blended.

Typing (the latency path) costs 20–42 µs per frame. The slowest case, a full 200×60 redraw, is
6.6 ms, inside a 60 Hz frame. A phone at 3× scale draws about 9× the pixels per cell, so the
on-device probe (logged as `pd::terminal` `terminal draw: …`) is what will tell us the real
phone numbers.
