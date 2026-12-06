//! The two candidate renderers. Both take the screen's damage and update
//! only what changed.

use std::collections::HashMap;
use std::rc::Rc;

use ab_glyph::{Font, FontRef, ScaleFont, point};
use slint::{
    Color, Image, Model as _, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, VecModel,
};

use crate::grid::{Cell, DEFAULT_BG, Damage, Rgb, Screen};
use crate::ui::{Run, TermRow};

const REGULAR: &[u8] = include_bytes!("../assets/JetBrainsMono-Regular.ttf");
const BOLD: &[u8] = include_bytes!("../assets/JetBrainsMono-Bold.ttf");

/// Cell geometry for a font size, from the font's own metrics, so both
/// renderers use the same grid.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Metrics {
    /// Font size in pixels (em size, as Slint's `font-size`).
    pub font_px: f32,
    pub cell_w: u32,
    pub cell_h: u32,
    /// The font's own advance; usually fractional, so text drawn as a run
    /// drifts off the cell grid unless spacing corrects it.
    pub advance: f32,
    /// Baseline offset from the top of a cell.
    pub baseline: f32,
}

impl Metrics {
    /// # Errors
    /// When the bundled font cannot be read (never, unless the file is
    /// damaged).
    pub fn new(font_px: f32) -> Result<Self, String> {
        let font = FontRef::try_from_slice(REGULAR).map_err(|e| e.to_string())?;
        let scale = em_scale(&font, font_px).ok_or("font has no units per em")?;
        let f = font.as_scaled(scale);
        let line = f.ascent() - f.descent() + f.line_gap();
        let cell_h = line.ceil();
        let advance = f.h_advance(f.glyph_id('M'));
        Ok(Self {
            font_px,
            advance,
            cell_w: px(advance.round()),
            cell_h: px(cell_h),
            // Centre the font's line box in the cell, as Slint's
            // `vertical-alignment: center` does.
            baseline: (cell_h - (f.ascent() - f.descent())) / 2.0 + f.ascent(),
        })
    }
}

/// The scale at which one em is `em_px` pixels (Slint's `font-size`).
/// `ab_glyph`'s scale is the font's ascent-to-descent height instead.
fn em_scale(font: &FontRef<'_>, em_px: f32) -> Option<ab_glyph::PxScale> {
    let upem = font.units_per_em()?;
    Some(ab_glyph::PxScale::from(
        em_px * font.height_unscaled() / upem,
    ))
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn px(v: f32) -> u32 {
    v.max(0.0) as u32
}

fn colour(c: Rgb) -> Color {
    Color::from_rgb_u8(c[0], c[1], c[2])
}

/// Splits a row into runs of cells with the same style. Blank cells on
/// the default background are left out (the window background shows).
#[must_use]
pub fn runs(row: &[Cell]) -> Vec<Run> {
    let mut out = Vec::new();
    let mut start = 0;
    while start < row.len() {
        let style = (row[start].fg, row[start].bg, row[start].bold);
        let mut end = start + 1;
        while end < row.len() && (row[end].fg, row[end].bg, row[end].bold) == style {
            end += 1;
        }
        let text: String = row[start..end].iter().map(|c| c.ch).collect();
        if !text.trim().is_empty() || style.1 != DEFAULT_BG {
            out.push(Run {
                col: int(start),
                cols: int(end - start),
                text: SharedString::from(text),
                fg: colour(style.0),
                bg: colour(style.1),
                bold: style.2,
            });
        }
        start = end;
    }
    out
}

fn int(v: usize) -> i32 {
    i32::try_from(v).unwrap_or(i32::MAX)
}

fn term_row(row: &[Cell]) -> TermRow {
    TermRow {
        runs: ModelRc::new(VecModel::from(runs(row))),
    }
}

/// Renderer A: a model of rows; Slint draws each run with `Text`.
pub struct RowsRenderer {
    model: Rc<VecModel<TermRow>>,
}

impl RowsRenderer {
    #[must_use]
    pub fn new(screen: &Screen) -> Self {
        let model = Rc::new(VecModel::from(
            (0..screen.rows())
                .map(|r| term_row(screen.row(r)))
                .collect::<Vec<_>>(),
        ));
        Self { model }
    }

    #[must_use]
    pub fn model(&self) -> ModelRc<TermRow> {
        ModelRc::from(self.model.clone())
    }

    /// Scrolls by moving rows (the repeater keeps the other instances), then
    /// replaces changed rows.
    pub fn apply(&self, screen: &Screen, damage: &Damage) {
        if damage.scrolled >= screen.rows() {
            self.model.set_vec(
                (0..screen.rows())
                    .map(|r| term_row(screen.row(r)))
                    .collect::<Vec<_>>(),
            );
            return;
        }
        for _ in 0..damage.scrolled {
            self.model.remove(0);
            self.model.push(TermRow::default());
        }
        for &r in &damage.rows {
            if r < self.model.row_count() {
                self.model.set_row_data(r, term_row(screen.row(r)));
            }
        }
    }
}

/// A rasterized glyph: coverage (0–255) over one cell.
struct Glyph {
    coverage: Vec<u8>,
}

/// Fonts plus a cache of rasterized glyphs, shared by renderers B and C.
pub struct Glyphs {
    regular: FontRef<'static>,
    bold: FontRef<'static>,
    m: Metrics,
    cache: HashMap<(char, bool), Glyph>,
}

impl Glyphs {
    /// # Errors
    /// When the bundled fonts cannot be read.
    pub fn new(m: Metrics) -> Result<Self, String> {
        Ok(Self {
            regular: FontRef::try_from_slice(REGULAR).map_err(|e| e.to_string())?,
            bold: FontRef::try_from_slice(BOLD).map_err(|e| e.to_string())?,
            m,
            cache: HashMap::new(),
        })
    }

    /// Glyphs rasterized so far.
    #[cfg(test)]
    #[must_use]
    pub fn glyph_count(&self) -> usize {
        self.cache.len()
    }

    // Pixel coordinates are small (one cell), so the float/integer casts
    // cannot lose anything that matters.
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss
    )]
    fn ensure(&mut self, ch: char, bold: bool) {
        let metrics = self.m;
        let font = if bold { &self.bold } else { &self.regular };
        self.cache.entry((ch, bold)).or_insert_with(|| {
            let (width, height) = (metrics.cell_w as usize, metrics.cell_h as usize);
            let mut coverage = vec![0u8; width * height];
            if let Some(scale) = em_scale(font, metrics.font_px) {
                let glyph = font
                    .glyph_id(ch)
                    .with_scale_and_position(scale, point(0.0, metrics.baseline));
                if let Some(outline) = font.outline_glyph(glyph) {
                    let bounds = outline.px_bounds();
                    outline.draw(|gx, gy, amount| {
                        let px = bounds.min.x + gx as f32;
                        let py = bounds.min.y + gy as f32;
                        if px >= 0.0 && py >= 0.0 && (px as usize) < width && (py as usize) < height
                        {
                            let value = (amount.clamp(0.0, 1.0) * 255.0).round() as u8;
                            let index = py as usize * width + px as usize;
                            coverage[index] = coverage[index].max(value);
                        }
                    });
                }
            }
            Glyph { coverage }
        });
    }

    /// Draws one screen row into `pixels` (row-major, `stride` pixels per
    /// line), starting at pixel line `top`.
    fn draw_row(&mut self, cells: &[Cell], pixels: &mut [Rgba8Pixel], stride: usize, top: usize) {
        for cell in cells {
            if cell.ch != ' ' {
                self.ensure(cell.ch, cell.bold);
            }
        }
        let (cw, ch) = (self.m.cell_w as usize, self.m.cell_h as usize);
        for (col, cell) in cells.iter().enumerate() {
            let coverage = self
                .cache
                .get(&(cell.ch, cell.bold))
                .map(|g| g.coverage.as_slice());
            for y in 0..ch {
                let base = (top + y) * stride + col * cw;
                for x in 0..cw {
                    let a = coverage
                        .and_then(|c| c.get(y * cw + x))
                        .copied()
                        .unwrap_or(0);
                    pixels[base + x] = blend(cell.bg, cell.fg, a);
                }
            }
        }
    }
}

/// Renderer B: Rust draws cells into one pixel buffer with a glyph cache;
/// Slint shows it as one image.
pub struct RasterRenderer {
    glyphs: Glyphs,
    rows: usize,
    buf: SharedPixelBuffer<Rgba8Pixel>,
}

impl RasterRenderer {
    /// # Errors
    /// When the bundled fonts cannot be read.
    pub fn new(screen: &Screen, m: Metrics) -> Result<Self, String> {
        let w = m.cell_w * u32::try_from(screen.cols()).map_err(|e| e.to_string())?;
        let h = m.cell_h * u32::try_from(screen.rows()).map_err(|e| e.to_string())?;
        let mut r = Self {
            glyphs: Glyphs::new(m)?,
            rows: screen.rows(),
            buf: SharedPixelBuffer::new(w, h),
        };
        for row in 0..screen.rows() {
            r.draw_row(screen, row);
        }
        Ok(r)
    }

    /// The current frame.
    #[must_use]
    pub fn image(&self) -> Image {
        Image::from_rgba8(self.buf.clone())
    }

    /// Glyphs rasterized so far.
    #[cfg(test)]
    #[must_use]
    pub fn cached_glyphs(&self) -> usize {
        self.glyphs.glyph_count()
    }

    /// Moves pixels up for scrolled lines, redraws changed rows.
    pub fn apply(&mut self, screen: &Screen, damage: &Damage) -> Image {
        if damage.scrolled >= self.rows {
            for row in 0..self.rows {
                self.draw_row(screen, row);
            }
        } else if damage.scrolled > 0 {
            let row_px = (self.glyphs.m.cell_h * self.buf.width()) as usize;
            let shift = row_px * damage.scrolled;
            let pixels = self.buf.make_mut_slice();
            pixels.copy_within(shift.., 0);
        }
        if damage.scrolled < self.rows {
            for &row in &damage.rows {
                self.draw_row(screen, row);
            }
        }
        self.image()
    }

    fn draw_row(&mut self, screen: &Screen, row: usize) {
        let stride = self.buf.width() as usize;
        let top = row * self.glyphs.m.cell_h as usize;
        let pixels = self.buf.make_mut_slice();
        self.glyphs.draw_row(screen.row(row), pixels, stride, top);
    }
}

/// Renderer C: one raster image per screen row. Like B, every pixel is
/// ours (exact grid, no ligatures); like A, only changed rows are redrawn
/// and uploaded, and scrolling moves rows in the model.
pub struct RowImagesRenderer {
    glyphs: Glyphs,
    model: Rc<VecModel<Image>>,
}

impl RowImagesRenderer {
    /// # Errors
    /// When the bundled fonts cannot be read.
    pub fn new(screen: &Screen, m: Metrics) -> Result<Self, String> {
        let mut glyphs = Glyphs::new(m)?;
        let images: Vec<Image> = (0..screen.rows())
            .map(|r| row_image(&mut glyphs, screen.row(r)))
            .collect();
        Ok(Self {
            glyphs,
            model: Rc::new(VecModel::from(images)),
        })
    }

    #[must_use]
    pub fn model(&self) -> ModelRc<Image> {
        ModelRc::from(self.model.clone())
    }

    pub fn apply(&mut self, screen: &Screen, damage: &Damage) {
        if damage.scrolled >= screen.rows() {
            let images: Vec<Image> = (0..screen.rows())
                .map(|r| row_image(&mut self.glyphs, screen.row(r)))
                .collect();
            self.model.set_vec(images);
            return;
        }
        for _ in 0..damage.scrolled {
            self.model.remove(0);
            self.model.push(Image::default());
        }
        for &r in &damage.rows {
            if r < self.model.row_count() {
                self.model
                    .set_row_data(r, row_image(&mut self.glyphs, screen.row(r)));
            }
        }
    }
}

fn row_image(glyphs: &mut Glyphs, cells: &[Cell]) -> Image {
    let width = glyphs.m.cell_w * u32::try_from(cells.len()).unwrap_or(0);
    let mut buf = SharedPixelBuffer::<Rgba8Pixel>::new(width, glyphs.m.cell_h);
    glyphs.draw_row(cells, buf.make_mut_slice(), width as usize, 0);
    Image::from_rgba8(buf)
}

fn blend(bg: Rgb, fg: Rgb, a: u8) -> Rgba8Pixel {
    let mix = |b: u8, f: u8| {
        let v = (u16::from(b) * u16::from(255 - a) + u16::from(f) * u16::from(a) + 127) / 255;
        u8::try_from(v).unwrap_or(u8::MAX)
    };
    Rgba8Pixel::new(mix(bg[0], fg[0]), mix(bg[1], fg[1]), mix(bg[2], fg[2]), 255)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grid::Terminal;

    #[test]
    fn runs_group_styles_and_skip_blank_default_background() {
        let mut t = Terminal::new(12, 1);
        t.feed(b"ab\x1b[31mcd\x1b[0m  \x1b[44m  \x1b[0m x");
        let r = runs(t.screen.row(0));
        let texts: Vec<(&str, i32)> = r.iter().map(|r| (r.text.as_str(), r.col)).collect();
        // "ab", red "cd", two blank default cells (dropped), two blue
        // background cells (kept), then " x" up to the end.
        assert_eq!(texts, [("ab", 0), ("cd", 2), ("  ", 6), (" x  ", 8)]);
    }

    #[test]
    fn metrics_are_a_sensible_monospace_cell() {
        let m = Metrics::new(14.0).unwrap();
        assert!((7..=10).contains(&m.cell_w), "{m:?}");
        assert!((15..=20).contains(&m.cell_h), "{m:?}");
    }

    #[test]
    fn raster_scroll_moves_pixels_and_redraws_the_new_row() {
        let m = Metrics::new(14.0).unwrap();
        let mut t = Terminal::new(4, 2);
        t.feed(b"AAAA\r\nBBBB");
        let mut r = RasterRenderer::new(&t.screen, m).unwrap();
        t.screen.take_damage();
        let before_row1: Vec<Rgba8Pixel> = row_pixels(&r, 1);
        t.feed(b"\r\nCCCC");
        let d = t.screen.take_damage();
        r.apply(&t.screen, &d);
        // What was row 1 ("BBBB") is now row 0.
        assert_eq!(row_pixels(&r, 0), before_row1);
        assert_ne!(row_pixels(&r, 1), before_row1);
        assert_eq!(r.cached_glyphs(), 3);
    }

    fn row_pixels(r: &RasterRenderer, row: usize) -> Vec<Rgba8Pixel> {
        let n = (r.glyphs.m.cell_h * r.buf.width()) as usize;
        r.buf.as_slice()[row * n..(row + 1) * n].to_vec()
    }
}
