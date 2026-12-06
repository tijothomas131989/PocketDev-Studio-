//! Headless measurement harness.

use std::cell::RefCell;
use std::fmt::Write as _;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter};
use slint::{ComponentHandle as _, PhysicalSize, PlatformError, Rgb8Pixel};

use pd_spike_terminal::grid::{DEFAULT_BG, Damage, Screen, Terminal};
use pd_spike_terminal::render::{Metrics, RasterRenderer, RowImagesRenderer, RowsRenderer};
use pd_spike_terminal::ui::{RasterView, RowImagesView, RowsView};

const FONT_PX: f32 = 14.0;
const FRAMES: usize = 240;
const WARMUP: usize = 20;
/// One frame at 60 Hz.
const BUDGET: Duration = Duration::from_micros(16_667);

struct Headless {
    latest: Rc<RefCell<Option<Rc<MinimalSoftwareWindow>>>>,
    start: Instant,
}

impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        // Partial repaint: only regions that changed are redrawn into the
        // reused buffer, as on a real screen.
        let w = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
        *self.latest.borrow_mut() = Some(w.clone());
        Ok(w)
    }
    fn duration_since_start(&self) -> Duration {
        self.start.elapsed()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Which {
    Rows,
    Raster,
    RowImages,
}

impl Which {
    const ALL: [Self; 3] = [Self::Rows, Self::Raster, Self::RowImages];

    fn name(self) -> &'static str {
        match self {
            Self::Rows => "A: rows of Text",
            Self::Raster => "B: one raster image",
            Self::RowImages => "C: raster image per row",
        }
    }
}

/// One renderer and the component it drives. The component is held only
/// to keep it alive while measuring.
#[allow(dead_code)]
enum Driver {
    Rows(RowsView, RowsRenderer),
    Raster(RasterView, RasterRenderer),
    RowImages(RowImagesView, RowImagesRenderer),
}

/// A view of one renderer, driven frame by frame.
struct View {
    window: Rc<MinimalSoftwareWindow>,
    pixels: Vec<Rgb8Pixel>,
    width: usize,
    driver: Driver,
}

impl View {
    #[allow(clippy::cast_precision_loss)] // cell sizes are a few pixels
    fn new(
        which: Which,
        screen: &Screen,
        m: Metrics,
        latest: &RefCell<Option<Rc<MinimalSoftwareWindow>>>,
    ) -> Result<Self, String> {
        let width = m.cell_w as usize * screen.cols();
        let height = m.cell_h as usize * screen.rows();
        let bg = slint::Color::from_rgb_u8(DEFAULT_BG[0], DEFAULT_BG[1], DEFAULT_BG[2]);
        let driver = match which {
            Which::Rows => {
                let ui = RowsView::new().map_err(|e| e.to_string())?;
                let r = RowsRenderer::new(screen);
                ui.set_rows(r.model());
                ui.set_cell_w(m.cell_w as f32);
                ui.set_cell_h(m.cell_h as f32);
                ui.set_font_px(m.font_px);
                ui.set_letter_spacing(m.cell_w as f32 - m.advance);
                ui.set_screen_bg(bg);
                ui.show().map_err(|e| e.to_string())?;
                Driver::Rows(ui, r)
            }
            Which::Raster => {
                let ui = RasterView::new().map_err(|e| e.to_string())?;
                let r = RasterRenderer::new(screen, m)?;
                ui.set_frame(r.image());
                ui.set_screen_bg(bg);
                ui.show().map_err(|e| e.to_string())?;
                Driver::Raster(ui, r)
            }
            Which::RowImages => {
                let ui = RowImagesView::new().map_err(|e| e.to_string())?;
                let r = RowImagesRenderer::new(screen, m)?;
                ui.set_rows(r.model());
                ui.set_cell_h(m.cell_h as f32);
                ui.set_screen_bg(bg);
                ui.show().map_err(|e| e.to_string())?;
                Driver::RowImages(ui, r)
            }
        };
        let window = latest.borrow().clone().ok_or("no window was created")?;
        window.set_size(PhysicalSize::new(
            u32::try_from(width).map_err(|e| e.to_string())?,
            u32::try_from(height).map_err(|e| e.to_string())?,
        ));
        let mut v = Self {
            window,
            pixels: vec![Rgb8Pixel::default(); width * height],
            width,
            driver,
        };
        v.draw();
        Ok(v)
    }

    fn apply(&mut self, screen: &Screen, damage: &Damage) {
        match &mut self.driver {
            Driver::Rows(_, r) => r.apply(screen, damage),
            Driver::Raster(ui, r) => ui.set_frame(r.apply(screen, damage)),
            Driver::RowImages(_, r) => r.apply(screen, damage),
        }
    }

    fn draw(&mut self) {
        slint::platform::update_timers_and_animations();
        let (pixels, width) = (&mut self.pixels, self.width);
        self.window.draw_if_needed(|renderer| {
            renderer.render(pixels, width);
        });
    }
}

/// Per-frame byte chunks for one workload.
struct Workload {
    name: &'static str,
    frames: Vec<Vec<u8>>,
}

fn log_line(i: usize) -> String {
    format!(
        "\x1b[32m12:{:02}:{:02}.{:03}\x1b[0m \x1b[1;34mINFO\x1b[0m worker-{}: \
         processed request {i} for /api/items/{} in \x1b[33m{} ms\x1b[0m\r\n",
        (i / 60) % 60,
        i % 60,
        (i * 7) % 1000,
        i % 8,
        i * 31 % 10_000,
        i % 97
    )
}

fn workloads(cols: usize, rows: usize) -> Vec<Workload> {
    let total = FRAMES + WARMUP;
    let stream = Workload {
        name: "log stream, 40 lines/frame",
        frames: (0..total)
            .map(|f| {
                (0..40)
                    .map(|l| log_line(f * 40 + l))
                    .collect::<String>()
                    .into_bytes()
            })
            .collect(),
    };
    let redraw = Workload {
        name: "full-screen redraw (top-like)",
        frames: (0..total)
            .map(|f| {
                let mut s = String::from("\x1b[H");
                for r in 0..rows {
                    let cpu = (f * 13 + r * 7) % 100;
                    let mut line = format!(
                        "\x1b[1;37;44m{:>6}\x1b[0m \x1b[{}m{cpu:>3}%\x1b[0m {:<12} ",
                        1000 + r,
                        if cpu > 80 { 31 } else { 32 },
                        format!("proc-{}", (r + f) % 50)
                    );
                    let fill: String = (0..cols.saturating_sub(26))
                        .map(|c| char::from(b'a' + u8::try_from((c + f + r) % 26).unwrap_or(0)))
                        .collect();
                    line.push_str(&fill);
                    s.push_str(&line);
                    if r + 1 < rows {
                        s.push_str("\r\n");
                    }
                }
                s.into_bytes()
            })
            .collect(),
    };
    let typing = Workload {
        name: "typing, 1 char/frame",
        frames: (0..total)
            .map(|f| {
                if f % 60 == 59 {
                    b"\r\n$ ".to_vec()
                } else {
                    vec![b'a' + u8::try_from(f % 26).unwrap_or(0)]
                }
            })
            .collect(),
    };
    vec![stream, redraw, typing]
}

#[derive(Default)]
struct Stats {
    update: Vec<Duration>,
    render: Vec<Duration>,
    total: Vec<Duration>,
}

fn pct(v: &[Duration], p: f64) -> Duration {
    let mut s = v.to_vec();
    s.sort_unstable();
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss
    )]
    let i = ((s.len() as f64 - 1.0) * p).round() as usize;
    s.get(i).copied().unwrap_or_default()
}

fn ms(d: Duration) -> String {
    format!("{:.2}", d.as_secs_f64() * 1000.0)
}

fn measure(
    which: Which,
    (cols, rows): (usize, usize),
    w: &Workload,
    m: Metrics,
    latest: &RefCell<Option<Rc<MinimalSoftwareWindow>>>,
) -> Result<Stats, String> {
    let mut term = Terminal::new(cols, rows);
    for i in 0..rows {
        term.feed(log_line(i).as_bytes());
    }
    term.screen.take_damage();
    let mut view = View::new(which, &term.screen, m, latest)?;
    let mut stats = Stats::default();
    for (f, chunk) in w.frames.iter().enumerate() {
        let t0 = Instant::now();
        term.feed(chunk);
        let damage = term.screen.take_damage();
        view.apply(&term.screen, &damage);
        let t1 = Instant::now();
        view.draw();
        let t2 = Instant::now();
        if f >= WARMUP {
            stats.update.push(t1 - t0);
            stats.render.push(t2 - t1);
            stats.total.push(t2 - t0);
        }
    }
    Ok(stats)
}

/// The sample screen used for the visual comparison.
fn sample(cols: usize, rows: usize) -> Terminal {
    let mut t = Terminal::new(cols, rows);
    t.feed(b"\x1b[1;32muser@pocketdev\x1b[0m:\x1b[1;34m~/project\x1b[0m$ cargo build\r\n");
    t.feed(b"   \x1b[1;32mCompiling\x1b[0m pd-core v0.1.0\r\n");
    t.feed(b"\x1b[1;31merror[E0308]\x1b[0m: mismatched types\r\n");
    t.feed(b"  \x1b[1;34m-->\x1b[0m src/lib.rs:12:5  {}[]()<>=;:'\"|\\/?!@#$%^&*~`\r\n");
    t.feed(b"\x1b[30;47m black on white \x1b[0m \x1b[38;5;208m256-colour\x1b[0m \x1b[38;2;120;200;255mtrue colour\x1b[0m\r\n");
    for i in 0..rows.saturating_sub(6) {
        t.feed(log_line(i).as_bytes());
    }
    t
}

fn write_png(path: &Path, v: &View, height: usize) -> Result<(), String> {
    let file = std::fs::File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut enc = png::Encoder::new(
        std::io::BufWriter::new(file),
        u32::try_from(v.width).map_err(|e| e.to_string())?,
        u32::try_from(height).map_err(|e| e.to_string())?,
    );
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    let bytes: Vec<u8> = v.pixels.iter().flat_map(|p| [p.r, p.g, p.b]).collect();
    enc.write_header()
        .and_then(|mut w| w.write_image_data(&bytes))
        .map_err(|e| e.to_string())
}

/// Share of cells where both renderers agree on whether there is ink.
fn ink_agreement(a: &View, b: &View, cols: usize, rows: usize, m: Metrics) -> f64 {
    let ink = |v: &View, c: usize, r: usize| {
        let (cw, ch) = (m.cell_w as usize, m.cell_h as usize);
        let bg = v.pixels[r * ch * v.width + c * cw];
        (0..ch).any(|y| {
            (0..cw).any(|x| {
                let p = v.pixels[(r * ch + y) * v.width + c * cw + x];
                p.r.abs_diff(bg.r) + p.g.abs_diff(bg.g) + p.b.abs_diff(bg.b) > 96
            })
        })
    };
    let same = (0..rows)
        .flat_map(|r| (0..cols).map(move |c| (c, r)))
        .filter(|&(c, r)| ink(a, c, r) == ink(b, c, r))
        .count();
    #[allow(clippy::cast_precision_loss)]
    let ratio = same as f64 / (cols * rows) as f64;
    ratio
}

/// Runs everything and prints the report.
pub fn run(out: &Path) -> Result<(), String> {
    let latest = Rc::new(RefCell::new(None));
    slint::platform::set_platform(Box::new(Headless {
        latest: latest.clone(),
        start: Instant::now(),
    }))
    .map_err(|e| e.to_string())?;
    let m = Metrics::new(FONT_PX)?;
    let mut report = String::new();
    let _ = writeln!(
        report,
        "Font {FONT_PX} px, cell {}x{} px; {FRAMES} measured frames after {WARMUP} warm-up; \
         software renderer, partial repaint.\n",
        m.cell_w, m.cell_h
    );
    let _ = writeln!(
        report,
        "| Grid | Workload | Renderer | Update p50 / p95 ms | Render p50 / p95 ms | Frame p95 ms | Max ms | Frames over 16.7 ms |"
    );
    let _ = writeln!(report, "|---|---|---|---|---|---|---|---|");
    for size in [(80, 24), (120, 40), (200, 60)] {
        for w in workloads(size.0, size.1) {
            for which in Which::ALL {
                let s = measure(which, size, &w, m, &latest)?;
                let over = s.total.iter().filter(|d| **d > BUDGET).count();
                let _ = writeln!(
                    report,
                    "| {}x{} | {} | {} | {} / {} | {} / {} | {} | {} | {over} |",
                    size.0,
                    size.1,
                    w.name,
                    which.name(),
                    ms(pct(&s.update, 0.5)),
                    ms(pct(&s.update, 0.95)),
                    ms(pct(&s.render, 0.5)),
                    ms(pct(&s.render, 0.95)),
                    ms(pct(&s.total, 0.95)),
                    ms(pct(&s.total, 1.0)),
                );
            }
        }
    }

    // Visual comparison: the same screen, both renderers.
    std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let (cols, rows) = (80, 24);
    let t = sample(cols, rows);
    let height = m.cell_h as usize * rows;
    let reference = View::new(Which::Raster, &t.screen, m, &latest)?;
    for which in Which::ALL {
        let v = View::new(which, &t.screen, m, &latest)?;
        let file = match which {
            Which::Rows => "s1.2-renderer-a-rows.png",
            Which::Raster => "s1.2-renderer-b-raster.png",
            Which::RowImages => "s1.2-renderer-c-row-images.png",
        };
        write_png(&out.join(file), &v, height)?;
        let _ = writeln!(
            report,
            "\n{}: on the same 80x24 screen, {:.1}% of cells agree with B on having ink ({file}).",
            which.name(),
            ink_agreement(&v, &reference, cols, rows, m) * 100.0,
        );
    }
    #[allow(clippy::print_stdout)]
    {
        println!("{report}");
    }
    Ok(())
}
