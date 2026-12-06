//! Stage 1.2: the product renderer (`pd_ui_slint::terminal`) against the
//! spike's renderer C, on identical output. Measures only the work of
//! turning damage into row images (no Slint painting), so the difference is
//! the rasteriser: per-run background fills and ink-only blending against
//! per-pixel blending.
//!
//! `cargo run --release -p pd-spike-terminal --bin compare`
#![allow(clippy::print_stdout, clippy::print_stderr)]

use std::fmt::Write as _;
use std::time::{Duration, Instant};

use pd_spike_terminal::grid;
use pd_spike_terminal::render::{Metrics, RowImagesRenderer};
use pd_terminal::{Palette, Terminal};
use pd_ui_slint::terminal::{TerminalRenderer, native_clock};

const FRAMES: usize = 240;
const WARMUP: usize = 20;

#[derive(Clone, Copy)]
enum Workload {
    Typing,
    Stream,
    FullRedraw,
}

impl Workload {
    fn name(self) -> &'static str {
        match self {
            Self::Typing => "typing, 1 char/frame",
            Self::Stream => "log stream, 40 lines/frame",
            Self::FullRedraw => "full-screen redraw",
        }
    }

    /// The bytes written in frame `f`.
    fn frame(self, f: usize, cols: usize, rows: usize) -> Vec<u8> {
        match self {
            Self::Typing => {
                let c = char::from(b'a' + u8::try_from(f % 26).unwrap_or(0));
                if f % 60 == 59 {
                    format!("{c}\r\n").into_bytes()
                } else {
                    c.to_string().into_bytes()
                }
            }
            Self::Stream => {
                let mut s = String::new();
                for i in 0..40 {
                    let n = f * 40 + i;
                    let colour = 31 + n % 6;
                    let line = format!(
                        "\x1b[{colour}mINFO\x1b[0m request {n} served in {}ms by worker {}",
                        n % 97,
                        n % 8
                    );
                    let line: String = line.chars().take(cols + 9).collect();
                    let _ = write!(s, "{line}\r\n");
                }
                s.into_bytes()
            }
            Self::FullRedraw => {
                let mut s = String::from("\x1b[H");
                for r in 0..rows {
                    let colour = 31 + (r + f) % 7;
                    let text: String = (0..cols.saturating_sub(1))
                        .map(|c| char::from(b'!' + u8::try_from((c + r + f) % 90).unwrap_or(0)))
                        .collect();
                    let _ = write!(s, "\x1b[{};1H\x1b[{colour}m{text}", r + 1);
                }
                s.into_bytes()
            }
        }
    }
}

fn p95(mut v: Vec<Duration>) -> f64 {
    v.sort_unstable();
    let i = (v.len() * 95).div_ceil(100).saturating_sub(1);
    v[i].as_secs_f64() * 1e3
}

fn spike(w: Workload, cols: usize, rows: usize) -> Result<f64, String> {
    let m = Metrics::new(14.0)?;
    let mut t = grid::Terminal::new(cols, rows);
    let mut r = RowImagesRenderer::new(&t.screen, m)?;
    let mut times = Vec::new();
    for f in 0..FRAMES + WARMUP {
        t.feed(&w.frame(f, cols, rows));
        let start = Instant::now();
        let damage = t.screen.take_damage();
        r.apply(&t.screen, &damage);
        if f >= WARMUP {
            times.push(start.elapsed());
        }
    }
    Ok(p95(times))
}

fn product(w: Workload, cols: usize, rows: usize) -> Result<f64, String> {
    let colours = (Palette::default(), ([0x26, 0x4f, 0x78], 0xff));
    let mut r = TerminalRenderer::new(14.0, 1.0, colours, native_clock)?;
    let mut t = Terminal::new(cols, rows);
    r.update(t.screen_mut());
    let mut times = Vec::new();
    for f in 0..FRAMES + WARMUP {
        t.feed(&w.frame(f, cols, rows));
        let start = Instant::now();
        r.update(t.screen_mut());
        if f >= WARMUP {
            times.push(start.elapsed());
        }
    }
    Ok(p95(times))
}

fn main() -> Result<(), String> {
    println!("| Grid | Workload | spike C p95 (ms) | product p95 (ms) | speed-up |");
    println!("|---|---|---|---|---|");
    for (cols, rows) in [(80, 24), (120, 40), (200, 60)] {
        for w in [Workload::Typing, Workload::Stream, Workload::FullRedraw] {
            let a = spike(w, cols, rows)?;
            let b = product(w, cols, rows)?;
            println!(
                "| {cols}×{rows} | {} | {a:.3} | {b:.3} | {:.1}× |",
                w.name(),
                a / b
            );
        }
    }
    Ok(())
}
