# ADR 0011: The terminal renderer

- Status: Accepted (Stage 1.2)
- Context: ADR 0009 chose renderer C (one raster image per row). ADR 0010 gives the model's
  reading API (`visible_row`, `cursor_view`, `selected_span`, `take_damage`). Stage 1.2 turns
  the spike into the product renderer, `pd_ui_slint::terminal`.

## Decision

1. **Physical pixels.** Cells are sized from the font size times the window's scale factor.
   Each row image is shown at `1phx` per pixel with `image-rendering: pixelated`, so text is
   never resampled. A scale change redraws everything at the new size.
2. **Rasteriser.**
   - Backgrounds: one fill per run of cells.
   - Glyphs: cached per (character, bold, wide), cropped to their ink, and blended only where
     they have ink. The cache is bounded (4,096 glyphs).
   - Decorations: underline, strike-through, dim, inverse, hidden, DECSCNM reverse video and
     the selection (theme colour at its alpha).
   - Missing glyphs are drawn as an outlined box at the model's cell width. This includes CJK
     characters, which JetBrains Mono lacks.
3. **Cursor.**
   - Shapes: block, underline and bar (DECSCUSR).
   - The block is drawn inverted; without focus it is an outline.
   - Blinking redraws one row, and a cursor move redraws only the rows it left and entered.
4. **Damage.**
   - A scroll moves images in the Slint model; it does not redraw them.
   - Only damaged rows are re-rasterised.
   - Theme, palette, scale and size changes redraw everything.
5. **Colours come from the theme tokens** (`palette_from_tokens`). The terminal follows every
   step of a theme transition, like the rest of the UI.
6. **Font.** JetBrains Mono Regular and Bold are bundled; see
   `crates/presentation/pd-ui-slint/assets/fonts/FONT-LICENSE.md`.
   - Fallback fonts (CJK, emoji) and italics are left for later. Italic text is drawn upright.
7. **Frame-time probe.**
   - `TerminalRenderer::stats()` keeps the cost of the last 240 drawing updates.
   - The workspace terminal logs a summary every 240 updates (`pd::terminal`, "terminal draw:
     p50 …, p95 …, n over 16.7 ms").
   - On the web, `std::time::Instant` is unavailable, so the clock is injected
     (`native_clock` returns zero there and the probe stays empty).
8. **Accessibility.** The grid exposes the screen text as its accessible label. The images
   themselves are not readable by screen readers.

## Verification

- Pixel tests (`src/terminal/tests.rs`):
  - ink stays inside its cell;
  - palette colours, inverse, selection and reverse video;
  - each cursor shape, focused and unfocused;
  - underline and strike-through span the cell;
  - a missing wide glyph spans two cells;
  - the glyph cache stays bounded;
  - the scale factor doubles the cell size;
  - damage handling (rows drawn per update), blinking, theme and scale changes.
- `docs/evidence/stage1.2-renderer-benchmark.md`: 2.0–4.2× faster than the spike's renderer C
  on the same workloads.
- Visual review:
  - `docs/evidence/stage1.2-terminal-2x.png` (the renderer alone at 2×);
  - `docs/evidence/stage1.2-workspace-1024.png` (the workspace screen).
