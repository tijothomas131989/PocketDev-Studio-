//! The terminal view: turns a [`pd_terminal::Screen`] into one image per
//! row (renderer C, ADR 0009 and ADR 0011) and redraws only what changed.
//!
//! The renderer owns no session. Whoever owns the [`pd_terminal::Terminal`]
//! (a local PTY, the web gateway, a demo transcript) feeds it and then calls
//! [`TerminalRenderer::update`] on the UI thread.

pub mod console;
pub mod gesture;
pub mod keys;
pub mod presenter;
mod raster;
#[cfg(test)]
mod tests;
pub mod tiles;
pub(crate) mod workspace;

pub use workspace::{DEMO, attach, frame_summary, open_in};

use std::rc::Rc;
use std::time::Duration;

use pd_terminal::{Palette, Rgb, Screen};
use pd_theme_model::{Rgba, ThemeTokens};
use slint::{Image, Model as _, ModelRc, Rgba8Pixel, SharedPixelBuffer, VecModel};

pub use raster::{Fonts, Metrics, Painter, RowCursor, RowExtras};

/// Logical font size of the terminal, in pixels.
pub const DEFAULT_FONT_PX: f32 = 14.0;

/// A monotonic clock for the frame-time probe. Platforms without
/// `std::time::Instant` (the web) pass their own.
pub type Clock = fn() -> Duration;

/// `std::time::Instant` since the first call; zero on the web, where
/// `Instant` is not available (the probe then reports nothing).
#[must_use]
pub fn native_clock() -> Duration {
    #[cfg(not(target_arch = "wasm32"))]
    {
        static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
        START.get_or_init(std::time::Instant::now).elapsed()
    }
    #[cfg(target_arch = "wasm32")]
    {
        Duration::ZERO
    }
}

fn rgb(c: Rgba) -> Rgb {
    [c.r, c.g, c.b]
}

/// The terminal colours of a theme: the model's palette, plus the selection
/// colour and its opacity.
#[must_use]
pub fn palette_from_tokens(t: &ThemeTokens) -> (Palette, (Rgb, u8)) {
    let palette = Palette {
        ansi: [
            rgb(t.ansi_black),
            rgb(t.ansi_red),
            rgb(t.ansi_green),
            rgb(t.ansi_yellow),
            rgb(t.ansi_blue),
            rgb(t.ansi_magenta),
            rgb(t.ansi_cyan),
            rgb(t.ansi_white),
            rgb(t.ansi_bright_black),
            rgb(t.ansi_bright_red),
            rgb(t.ansi_bright_green),
            rgb(t.ansi_bright_yellow),
            rgb(t.ansi_bright_blue),
            rgb(t.ansi_bright_magenta),
            rgb(t.ansi_bright_cyan),
            rgb(t.ansi_bright_white),
        ],
        foreground: rgb(t.terminal_foreground),
        background: rgb(t.terminal_background),
        cursor: rgb(t.terminal_cursor),
        selection: rgb(t.terminal_selection),
    };
    (palette, (rgb(t.terminal_selection), t.terminal_selection.a))
}

/// Frame-time probe: the cost of the last 240 updates that drew something.
#[derive(Debug, Clone, Default)]
pub struct FrameStats {
    samples: Vec<Duration>,
    next: usize,
    /// Rows drawn since the start.
    pub rows_drawn: u64,
}

/// How many updates the probe keeps.
const SAMPLES: usize = 240;
/// One frame at 60 Hz.
pub const FRAME_BUDGET: Duration = Duration::from_micros(16_667);

impl FrameStats {
    fn record(&mut self, d: Duration) {
        if self.samples.len() < SAMPLES {
            self.samples.push(d);
        } else {
            self.samples[self.next] = d;
        }
        self.next = (self.next + 1) % SAMPLES;
    }

    /// The `q`-quantile (0.0–1.0) of the kept samples.
    #[must_use]
    pub fn quantile(&self, q: f64) -> Option<Duration> {
        if self.samples.is_empty() {
            return None;
        }
        let mut s = self.samples.clone();
        s.sort_unstable();
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::cast_precision_loss
        )]
        let i = ((s.len() - 1) as f64 * q.clamp(0.0, 1.0)).round() as usize;
        Some(s[i])
    }

    /// Updates that took longer than one 60 Hz frame.
    #[must_use]
    pub fn over_budget(&self) -> usize {
        self.samples.iter().filter(|&&d| d > FRAME_BUDGET).count()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.samples.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    /// One line for logs and the health report.
    #[must_use]
    pub fn summary(&self) -> String {
        match (self.quantile(0.5), self.quantile(0.95)) {
            (Some(p50), Some(p95)) => format!(
                "terminal draw: p50 {:.2} ms, p95 {:.2} ms, {} of {} over 16.7 ms, {} rows drawn",
                p50.as_secs_f64() * 1e3,
                p95.as_secs_f64() * 1e3,
                self.over_budget(),
                self.len(),
                self.rows_drawn
            ),
            _ => "terminal draw: no frames yet".to_owned(),
        }
    }
}

/// Keeps one image per viewport row in a Slint model.
pub struct TerminalRenderer {
    painter: Painter,
    rows: Rc<VecModel<Image>>,
    cols: usize,
    /// The cursor as last drawn: viewport row and shape.
    drawn_cursor: Option<(usize, RowCursor)>,
    focused: bool,
    blink_on: bool,
    repaint_all: bool,
    clock: Clock,
    stats: FrameStats,
}

impl std::fmt::Debug for TerminalRenderer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TerminalRenderer")
            .field("metrics", &self.painter.metrics())
            .field("cols", &self.cols)
            .field("rows", &self.rows.row_count())
            .finish_non_exhaustive()
    }
}

impl TerminalRenderer {
    /// A renderer for `font_px` logical pixels at the window's `scale`.
    pub fn new(
        font_px: f32,
        scale: f32,
        colours: (Palette, (Rgb, u8)),
        clock: Clock,
    ) -> Result<Self, String> {
        let fonts = Fonts::bundled()?;
        let metrics = Metrics::new(&fonts, font_px, scale)?;
        Ok(Self {
            painter: Painter::new(fonts, metrics, colours.0, colours.1),
            rows: Rc::new(VecModel::default()),
            cols: 0,
            drawn_cursor: None,
            focused: true,
            blink_on: true,
            repaint_all: true,
            clock,
            stats: FrameStats::default(),
        })
    }

    /// The row images, top to bottom.
    #[must_use]
    pub fn model(&self) -> ModelRc<Image> {
        ModelRc::from(self.rows.clone())
    }

    #[must_use]
    pub fn metrics(&self) -> Metrics {
        self.painter.metrics()
    }

    #[must_use]
    pub fn stats(&self) -> &FrameStats {
        &self.stats
    }

    /// The window's scale factor or the font size changed.
    pub fn set_font(&mut self, font_px: f32, scale: f32) -> Result<(), String> {
        let before = self.painter.metrics();
        self.painter.set_font_size(font_px, scale)?;
        if before != self.painter.metrics() {
            self.repaint_all = true;
        }
        Ok(())
    }

    pub fn set_colours(&mut self, colours: (Palette, (Rgb, u8))) {
        self.painter.set_palette(colours.0, colours.1);
        self.repaint_all = true;
    }

    /// Draw everything on the next update (another screen is shown).
    pub fn invalidate(&mut self) {
        self.repaint_all = true;
        self.drawn_cursor = None;
    }

    pub fn set_focused(&mut self, focused: bool) {
        self.focused = focused;
    }

    /// The blink phase: `false` hides a blinking cursor.
    pub fn set_blink_on(&mut self, on: bool) {
        self.blink_on = on;
    }

    fn wanted_cursor(&self, screen: &Screen) -> Option<(usize, RowCursor)> {
        let c = screen.cursor_view()?;
        if c.blinking && !self.blink_on && self.focused {
            return None;
        }
        Some((
            c.row,
            RowCursor {
                col: c.col,
                shape: c.shape,
                wide: c.wide,
                focused: self.focused,
            },
        ))
    }

    fn row_image(
        &mut self,
        screen: &Screen,
        v: usize,
        cursor: Option<(usize, RowCursor)>,
    ) -> Image {
        let m = self.painter.metrics();
        let cols = screen.cols();
        let width = u32::try_from(cols)
            .unwrap_or(u32::MAX)
            .saturating_mul(m.cell_w);
        let mut buf = SharedPixelBuffer::<Rgba8Pixel>::new(width, m.cell_h);
        let extras = RowExtras {
            selected: screen.selected_span(v),
            cursor: cursor.filter(|(r, _)| *r == v).map(|(_, c)| c),
            reverse_video: screen.modes().reverse_video,
        };
        self.painter
            .paint_row(screen.visible_row(v), cols, extras, buf.make_mut_slice());
        self.stats.rows_drawn += 1;
        Image::from_rgba8(buf)
    }

    /// Takes the screen's damage and redraws the rows that changed (and the
    /// rows the cursor left or entered). Returns the number of rows drawn.
    pub fn update(&mut self, screen: &mut Screen) -> usize {
        let started = (self.clock)();
        let damage = screen.take_damage();
        let lines = screen.lines();
        let cursor = self.wanted_cursor(screen);
        let full = damage.full
            || self.repaint_all
            || damage.scrolled >= lines
            || self.cols != screen.cols()
            || self.rows.row_count() != lines;
        let drawn = if full {
            self.repaint_all = false;
            self.cols = screen.cols();
            let images: Vec<Image> = (0..lines)
                .map(|v| self.row_image(screen, v, cursor))
                .collect();
            self.rows.set_vec(images);
            lines
        } else {
            let mut todo = damage.rows;
            if damage.scrolled > 0 {
                for _ in 0..damage.scrolled {
                    self.rows.remove(0);
                    self.rows.push(Image::default());
                }
                self.drawn_cursor = self
                    .drawn_cursor
                    .and_then(|(r, c)| r.checked_sub(damage.scrolled).map(|r| (r, c)));
            }
            if self.drawn_cursor != cursor {
                todo.extend(self.drawn_cursor.map(|(r, _)| r));
                todo.extend(cursor.map(|(r, _)| r));
            }
            todo.sort_unstable();
            todo.dedup();
            todo.retain(|&v| v < lines);
            for &v in &todo {
                let image = self.row_image(screen, v, cursor);
                self.rows.set_row_data(v, image);
            }
            todo.len()
        };
        self.drawn_cursor = cursor;
        if drawn > 0 {
            let elapsed = (self.clock)().saturating_sub(started);
            if !elapsed.is_zero() {
                self.stats.record(elapsed);
            }
        }
        drawn
    }
}
