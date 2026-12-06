//! Renders the workspace demo transcript with the real terminal renderer to
//! a PNG, for review: `cargo run -p pd-ui-slint --example terminal_snapshot -- OUT.png [SCALE] [COLS] [LINES]`.
#![allow(clippy::print_stdout, clippy::print_stderr)]

use std::process::ExitCode;

use pd_terminal::{Palette, Terminal};
use pd_ui_slint::terminal::{DEMO, TerminalRenderer, native_clock};
use slint::Model as _;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(out) = args.first() else {
        eprintln!("usage: terminal_snapshot OUT.png [SCALE] [COLS] [LINES]");
        return ExitCode::from(2);
    };
    let arg = |i: usize, d: f32| args.get(i).and_then(|s| s.parse().ok()).unwrap_or(d);
    let (scale, cols, lines) = (arg(1, 2.0), arg(2, 64.0), arg(3, 10.0));
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let mut t = Terminal::new(cols as usize, lines as usize);
    t.feed(DEMO);
    let colours = (Palette::default(), ([0x26, 0x4f, 0x78], 0xff));
    let mut r = match TerminalRenderer::new(14.0, scale, colours, native_clock) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    r.update(t.screen_mut());
    let model = r.model();
    let m = r.metrics();
    let width = m.cell_w * u32::try_from(t.screen().cols()).unwrap_or(0);
    let mut rgba = Vec::new();
    for i in 0..model.row_count() {
        let Some(buf) = model.row_data(i).and_then(|img| img.to_rgba8()) else {
            eprintln!("row {i} is not an RGBA image");
            return ExitCode::FAILURE;
        };
        rgba.extend_from_slice(buf.as_bytes());
    }
    let height = m.cell_h * u32::try_from(model.row_count()).unwrap_or(0);
    let file = match std::fs::File::create(out) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("{out}: {e}");
            return ExitCode::FAILURE;
        }
    };
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let written = enc
        .write_header()
        .and_then(|mut w| w.write_image_data(&rgba));
    if let Err(e) = written {
        eprintln!("{out}: {e}");
        return ExitCode::FAILURE;
    }
    println!("{out}: {width}x{height}, cell {}x{} px", m.cell_w, m.cell_h);
    ExitCode::SUCCESS
}
