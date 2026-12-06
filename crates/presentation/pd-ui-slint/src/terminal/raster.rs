//! Draws terminal rows into pixel buffers (renderer C, ADR 0009).
//!
//! Everything here works in *physical* pixels: the cell size comes from the
//! font size times the window's scale factor, so text is sharp on high-DPI
//! screens. One call draws one row:
//! 1. each run of cells with the same background is filled with one slice
//!    fill per pixel line;
//! 2. glyphs are blended on top, touching only the pixels a glyph covers
//!    (the cache stores each glyph cropped to its ink);
//! 3. underline, strike-through, the selection and the cursor are drawn.

use std::collections::HashMap;

use ab_glyph::{Font as _, FontRef, PxScale, ScaleFont as _, point};
use pd_terminal::{Cell, CursorShape, Flags, Palette, Rgb, Row};
use slint::Rgba8Pixel;

const REGULAR: &[u8] = include_bytes!("../../assets/fonts/JetBrainsMono-Regular.ttf");
const BOLD: &[u8] = include_bytes!("../../assets/fonts/JetBrainsMono-Bold.ttf");

/// Glyphs kept before the cache is emptied (bounded memory).
const MAX_GLYPHS: usize = 4096;

/// Cell geometry in physical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Metrics {
    /// Font size in physical pixels (logical size × scale factor).
    pub font_px: f32,
    pub cell_w: u32,
    pub cell_h: u32,
    /// Distance from the cell top to the baseline.
    pub baseline: f32,
    /// Line thickness for underline, strike-through and the bar cursor.
    pub stroke: u32,
}

/// The fonts the terminal draws with.
pub struct Fonts {
    regular: FontRef<'static>,
    bold: FontRef<'static>,
}

impl std::fmt::Debug for Fonts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Fonts(JetBrains Mono)")
    }
}

impl Fonts {
    /// The bundled terminal font, regular and bold (`JetBrains Mono`).
    pub fn bundled() -> Result<Self, String> {
        Ok(Self {
            regular: FontRef::try_from_slice(REGULAR).map_err(|e| e.to_string())?,
            bold: FontRef::try_from_slice(BOLD).map_err(|e| e.to_string())?,
        })
    }

    fn font(&self, bold: bool) -> &FontRef<'static> {
        if bold { &self.bold } else { &self.regular }
    }
}

/// The scale that makes the font's em `em_px` tall, as Slint and browsers
/// size text (`ab_glyph`'s own `PxScale` is the ascent-to-descent height).
fn em_scale(font: &FontRef<'_>, em_px: f32) -> Option<PxScale> {
    let upem = font.units_per_em()?;
    Some(PxScale::from(em_px * font.height_unscaled() / upem))
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn to_px(v: f32) -> u32 {
    v.max(0.0).round() as u32
}

impl Metrics {
    /// Metrics for `font_px` logical pixels at `scale` (the window's scale
    /// factor).
    pub fn new(fonts: &Fonts, font_px: f32, scale: f32) -> Result<Self, String> {
        let font_px = (font_px * scale.max(0.25)).clamp(4.0, 400.0);
        let font = &fonts.regular;
        let s = em_scale(font, font_px).ok_or("the font has no units per em")?;
        let f = font.as_scaled(s);
        let line = (f.ascent() - f.descent() + f.line_gap()).ceil();
        let advance = f.h_advance(f.glyph_id('M'));
        Ok(Self {
            font_px,
            cell_w: to_px(advance).max(1),
            cell_h: to_px(line).max(1),
            baseline: ((line - (f.ascent() - f.descent())) / 2.0 + f.ascent()).round(),
            stroke: to_px(font_px / 14.0).max(1),
        })
    }

    /// Columns and lines that fit in a `width` × `height` physical-pixel area.
    #[must_use]
    pub fn grid_for(&self, width: f32, height: f32) -> (usize, usize) {
        let fit = |avail: f32, cell: u32| -> usize {
            #[allow(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                clippy::cast_precision_loss
            )]
            let n = (avail.max(0.0) / cell as f32).floor() as usize;
            n
        };
        (fit(width, self.cell_w), fit(height, self.cell_h))
    }
}

/// A glyph's ink, cropped: `w` × `h` coverage values placed at (`x`, `y`)
/// inside its cell (or two cells for a wide character).
#[derive(Debug, Default)]
struct Glyph {
    x: usize,
    y: usize,
    w: usize,
    coverage: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct GlyphKey {
    ch: char,
    bold: bool,
    wide: bool,
}

/// What [`Painter::paint_row`] needs to know beyond the row's cells.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RowExtras {
    /// Selected columns (`start..end`).
    pub selected: Option<(usize, usize)>,
    /// The cursor on this row, if it is drawn now.
    pub cursor: Option<RowCursor>,
    /// The whole screen is inverted (DECSCNM).
    pub reverse_video: bool,
}

/// The cursor as drawn on one row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowCursor {
    pub col: usize,
    pub shape: CursorShape,
    pub wide: bool,
    /// Without focus, a block cursor is drawn as an outline.
    pub focused: bool,
}

/// Rasterises rows with a glyph cache.
#[derive(Debug)]
pub struct Painter {
    fonts: Fonts,
    metrics: Metrics,
    palette: Palette,
    /// Selection colour and its opacity over the cell background.
    selection: (Rgb, u8),
    cache: HashMap<GlyphKey, Glyph>,
}

/// `a` → `b` by `t`/255.
pub(crate) fn mix(a: Rgb, b: Rgb, t: u8) -> Rgb {
    let t = u16::from(t);
    let ch = |x: u8, y: u8| {
        let v = (u16::from(x) * (255 - t) + u16::from(y) * t + 127) / 255;
        u8::try_from(v).unwrap_or(u8::MAX)
    };
    [ch(a[0], b[0]), ch(a[1], b[1]), ch(a[2], b[2])]
}

fn pixel(c: Rgb) -> Rgba8Pixel {
    Rgba8Pixel {
        r: c[0],
        g: c[1],
        b: c[2],
        a: 255,
    }
}

impl Painter {
    pub fn new(fonts: Fonts, metrics: Metrics, palette: Palette, selection: (Rgb, u8)) -> Self {
        Self {
            fonts,
            metrics,
            palette,
            selection,
            cache: HashMap::new(),
        }
    }

    #[must_use]
    pub fn metrics(&self) -> Metrics {
        self.metrics
    }

    /// New colours; cached glyphs stay valid (they hold coverage only).
    pub fn set_palette(&mut self, palette: Palette, selection: (Rgb, u8)) {
        self.palette = palette;
        self.selection = selection;
    }

    /// A new size or scale factor; the glyph cache is rebuilt.
    pub fn set_font_size(&mut self, font_px: f32, scale: f32) -> Result<(), String> {
        let m = Metrics::new(&self.fonts, font_px, scale)?;
        if m != self.metrics {
            self.metrics = m;
            self.cache.clear();
        }
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn cached_glyphs(&self) -> usize {
        self.cache.len()
    }

    /// The colours a cell is drawn with: (foreground, background, glyph shown).
    fn colours(&self, cell: &Cell, selected: bool, reverse: bool) -> (Rgb, Rgb, bool) {
        let p = &self.palette;
        let bold = cell.flags.contains(Flags::BOLD);
        let mut fg = p.foreground(cell.fg, bold);
        let mut bg = p.background(cell.bg);
        if cell.flags.contains(Flags::INVERSE) != reverse {
            std::mem::swap(&mut fg, &mut bg);
        }
        if cell.flags.contains(Flags::DIM) {
            fg = mix(bg, fg, 170);
        }
        if selected {
            bg = mix(bg, self.selection.0, self.selection.1);
        }
        let visible = !cell.flags.contains(Flags::HIDDEN) && cell.ch != ' ';
        (fg, bg, visible)
    }

    fn glyph(&mut self, key: GlyphKey) -> &Glyph {
        if self.cache.len() >= MAX_GLYPHS && !self.cache.contains_key(&key) {
            self.cache.clear();
        }
        let m = self.metrics;
        let font = self.fonts.font(key.bold);
        self.cache
            .entry(key)
            .or_insert_with(|| rasterise(font, m, key))
    }

    /// Draws `row` (`cols` cells wide) into `pixels`, a `cols × cell_w` by
    /// `cell_h` buffer. Cells past the row's end are blank.
    #[allow(clippy::too_many_lines)]
    pub fn paint_row(
        &mut self,
        row: &Row,
        cols: usize,
        extras: RowExtras,
        pixels: &mut [Rgba8Pixel],
    ) {
        let (cw, ch) = (self.metrics.cell_w as usize, self.metrics.cell_h as usize);
        let stride = cols * cw;
        debug_assert_eq!(pixels.len(), stride * ch);
        let is_selected = |col: usize| extras.selected.is_some_and(|(a, b)| (a..b).contains(&col));
        let cells: Vec<(Cell, Rgb, Rgb, bool)> = (0..cols)
            .map(|col| {
                let cell = row.cell(col);
                let (fg, bg, visible) = self.colours(&cell, is_selected(col), extras.reverse_video);
                (cell, fg, bg, visible)
            })
            .collect();

        // 1. Backgrounds, one fill per run and pixel line.
        let mut start = 0;
        while start < cols {
            let bg = cells[start].2;
            let mut end = start + 1;
            while end < cols && cells[end].2 == bg {
                end += 1;
            }
            let px = pixel(bg);
            for y in 0..ch {
                let line = y * stride;
                pixels[line + start * cw..line + end * cw].fill(px);
            }
            start = end;
        }

        // 2. Glyphs, then 3. decorations.
        let stroke = self.metrics.stroke as usize;
        let baseline = self.metrics.baseline;
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let underline_y = ((baseline as usize) + stroke).min(ch - stroke);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let strike_y = ((baseline * 0.62) as usize).min(ch - stroke);
        for (col, &(cell, fg, bg, visible)) in cells.iter().enumerate() {
            if cell.is_spacer() {
                continue;
            }
            let wide = cell.is_wide();
            let width_cells = if wide { 2 } else { 1 };
            let x0 = col * cw;
            if visible {
                let key = GlyphKey {
                    ch: cell.ch,
                    bold: cell.flags.contains(Flags::BOLD),
                    wide,
                };
                let max_w = (stride - x0).min(cw * width_cells);
                let g = self.glyph(key);
                blend_glyph(pixels, stride, x0, max_w, g, fg, bg);
            }
            let span = (cw * width_cells).min(stride - x0);
            if cell.flags.contains(Flags::UNDERLINE) {
                hline(pixels, stride, x0, span, underline_y, stroke, fg);
            }
            if cell.flags.contains(Flags::STRIKE) {
                hline(pixels, stride, x0, span, strike_y, stroke, fg);
            }
        }

        if let Some(cur) = extras.cursor
            && cur.col < cols
        {
            let x0 = cur.col * cw;
            let span = (cw * if cur.wide { 2 } else { 1 }).min(stride - x0);
            let colour = self.palette.cursor;
            match cur.shape {
                CursorShape::Block if cur.focused => {
                    // Redraw the cell inverted: cursor colour behind the glyph
                    // in the cell's background colour.
                    let (cell, _, bg, visible) = cells[cur.col];
                    for y in 0..ch {
                        pixels[y * stride + x0..y * stride + x0 + span].fill(pixel(colour));
                    }
                    if visible {
                        let key = GlyphKey {
                            ch: cell.ch,
                            bold: cell.flags.contains(Flags::BOLD),
                            wide: cur.wide,
                        };
                        let g = self.glyph(key);
                        blend_glyph(pixels, stride, x0, span, g, bg, colour);
                    }
                }
                CursorShape::Block => {
                    hline(pixels, stride, x0, span, 0, stroke, colour);
                    hline(pixels, stride, x0, span, ch - stroke, stroke, colour);
                    vline(pixels, stride, x0, ch, stroke, colour);
                    vline(
                        pixels,
                        stride,
                        x0 + span - stroke.min(span),
                        ch,
                        stroke,
                        colour,
                    );
                }
                CursorShape::Underline => {
                    hline(
                        pixels,
                        stride,
                        x0,
                        span,
                        ch - 2 * stroke,
                        2 * stroke,
                        colour,
                    );
                }
                CursorShape::Bar => vline(pixels, stride, x0, ch, 2 * stroke, colour),
            }
        }
    }
}

fn hline(px: &mut [Rgba8Pixel], stride: usize, x0: usize, w: usize, y0: usize, h: usize, c: Rgb) {
    let rows = px.len() / stride;
    for y in y0..(y0 + h).min(rows) {
        px[y * stride + x0..y * stride + x0 + w].fill(pixel(c));
    }
}

fn vline(px: &mut [Rgba8Pixel], stride: usize, x0: usize, h: usize, w: usize, c: Rgb) {
    let w = w.min(stride - x0);
    for y in 0..h {
        px[y * stride + x0..y * stride + x0 + w].fill(pixel(c));
    }
}

/// Blends `fg` over `bg` by the glyph's coverage, only where it has ink.
fn blend_glyph(
    px: &mut [Rgba8Pixel],
    stride: usize,
    x0: usize,
    max_w: usize,
    g: &Glyph,
    fg: Rgb,
    bg: Rgb,
) {
    if g.w == 0 {
        return;
    }
    let rows = px.len() / stride;
    let full = pixel(fg);
    for (gy, line) in g.coverage.chunks_exact(g.w).enumerate() {
        let y = g.y + gy;
        if y >= rows {
            break;
        }
        let base = y * stride + x0;
        for (gx, &a) in line.iter().enumerate() {
            let x = g.x + gx;
            if a == 0 || x >= max_w {
                continue;
            }
            px[base + x] = if a == 255 {
                full
            } else {
                pixel(mix(bg, fg, a))
            };
        }
    }
}

/// Rasterises one glyph into its cell box and crops it to its ink.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    clippy::many_single_char_names
)]
fn rasterise(font: &FontRef<'_>, m: Metrics, key: GlyphKey) -> Glyph {
    let cells = if key.wide { 2 } else { 1 };
    let (w, h) = (m.cell_w as usize * cells, m.cell_h as usize);
    let mut canvas = vec![0u8; w * h];
    let id = font.glyph_id(key.ch);
    if id.0 == 0 {
        // Not in the font: an outlined box, so the gap is visible and sized.
        let inset = (m.cell_w as usize / 6).max(1);
        let stroke = m.stroke as usize;
        let (x0, x1) = (inset, w.saturating_sub(inset));
        let (y0, y1) = (h / 5, h.saturating_sub(h / 6));
        for y in y0..y1 {
            for x in x0..x1 {
                let edge =
                    x < x0 + stroke || x + stroke >= x1 || y < y0 + stroke || y + stroke >= y1;
                if edge {
                    canvas[y * w + x] = 255;
                }
            }
        }
    } else if let Some(scale) = em_scale(font, m.font_px) {
        // Wide characters are centred in their two cells.
        let advance = font.as_scaled(scale).h_advance(id);
        let x_off = ((w as f32 - advance) / 2.0).max(0.0);
        let glyph = id.with_scale_and_position(scale, point(x_off, m.baseline));
        if let Some(outline) = font.outline_glyph(glyph) {
            let b = outline.px_bounds();
            outline.draw(|gx, gy, amount| {
                let x = b.min.x + gx as f32;
                let y = b.min.y + gy as f32;
                if x >= 0.0 && y >= 0.0 && (x as usize) < w && (y as usize) < h {
                    let v = (amount.clamp(0.0, 1.0) * 255.0).round() as u8;
                    let i = y as usize * w + x as usize;
                    canvas[i] = canvas[i].max(v);
                }
            });
        }
    }
    crop(&canvas, w, h)
}

fn crop(canvas: &[u8], w: usize, h: usize) -> Glyph {
    let mut bounds: Option<(usize, usize, usize, usize)> = None;
    for y in 0..h {
        for x in 0..w {
            if canvas[y * w + x] != 0 {
                let b = bounds.get_or_insert((x, y, x, y));
                b.0 = b.0.min(x);
                b.1 = b.1.min(y);
                b.2 = b.2.max(x);
                b.3 = b.3.max(y);
            }
        }
    }
    let Some((x0, y0, x1, y1)) = bounds else {
        return Glyph::default();
    };
    let gw = x1 - x0 + 1;
    let coverage = (y0..=y1)
        .flat_map(|y| canvas[y * w + x0..=y * w + x1].iter().copied())
        .collect();
    Glyph {
        x: x0,
        y: y0,
        w: gw,
        coverage,
    }
}

#[cfg(test)]
pub(crate) mod tests_support {
    pub(crate) use super::mix;
}
