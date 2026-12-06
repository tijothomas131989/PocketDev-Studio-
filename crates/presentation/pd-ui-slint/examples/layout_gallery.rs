//! Renders the adaptive shell at every window size class, at 200% text and
//! with the quick-actions overlay open, for the human-eye layout review.
//!
//! Run through `cargo xtask layout-gallery [OUT_DIR]` (a debug build: the
//! overlay shot taps the real button, located by accessibility label).
#![allow(clippy::print_stdout)] // command-line tool output

#[path = "../tests/support/mod.rs"]
mod support;

use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};

use pd_app::AppCommand;
use pd_core::Route;
use pd_ui_slint::launch;
use slint::ComponentHandle as _;
use support::Screen;

struct Shot {
    name: &'static str,
    width: u32,
    height: u32,
    route: Route,
    /// Platform default font size to simulate (0 = none reported).
    font_px: f32,
    overlay: bool,
    /// The terminal was touched: the extra-keys row shows (Ctrl latched).
    touched: bool,
}

const fn shot(name: &'static str, width: u32, height: u32, route: Route) -> Shot {
    Shot {
        name,
        width,
        height,
        route,
        font_px: 0.0,
        overlay: false,
        touched: false,
    }
}

const SHOTS: [Shot; 12] = [
    shot("compact-360-home", 360, 780, Route::Home),
    shot("compact-360-workspace", 360, 780, Route::Workspace),
    Shot {
        touched: true,
        ..shot("compact-360-workspace-touch", 360, 780, Route::Workspace)
    },
    shot("compact-360-themes", 360, 780, Route::Appearance),
    shot("compact-360-health", 360, 780, Route::Diagnostics),
    shot("compact-360-about", 360, 780, Route::About),
    Shot {
        font_px: 28.0,
        ..shot("compact-360-home-text-200", 360, 780, Route::Home)
    },
    Shot {
        overlay: true,
        ..shot("compact-360-quick-actions", 360, 780, Route::Home)
    },
    shot("medium-720-home", 720, 900, Route::Home),
    shot("expanded-1024-workspace", 1024, 768, Route::Workspace),
    shot("large-1366-themes", 1366, 860, Route::Appearance),
    shot("extra-large-1920-workspace", 1920, 1080, Route::Workspace),
];

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let out = std::env::args_os()
        .nth(1)
        .map_or_else(|| PathBuf::from("target/layout-gallery"), PathBuf::from);
    std::fs::create_dir_all(&out)?;

    let screen = Screen::install()?;
    let (app, controller) = launch(support::controller)?;
    app.show()?;
    controller.dispatch(AppCommand::SetReducedMotion(true));
    screen.pump();

    for s in &SHOTS {
        app.set_font_size_override(s.font_px);
        app.set_terminal_extra_keys(s.touched);
        app.set_terminal_ctrl_latched(s.touched);
        controller.dispatch(AppCommand::Navigate(s.route));
        screen.render(s.width, s.height);
        if s.overlay {
            support::tap(&app, "Quick actions")?;
        }
        screen.render(s.width, s.height);
        let frame = screen.render(s.width, s.height);
        let path = out.join(format!("{}.png", s.name));
        write_png(&path, s.width, s.height, &frame.rgb_bytes())?;
        println!("rendered {:<28} {}x{}", s.name, s.width, s.height);
        if s.overlay {
            // Close it again: overlays never outlive their moment.
            screen.render(s.width + 400, s.height);
        }
    }
    app.hide()?;
    Ok(())
}

fn write_png(path: &Path, w: u32, h: u32, rgb: &[u8]) -> Result<(), Box<dyn std::error::Error>> {
    let mut encoder = png::Encoder::new(BufWriter::new(File::create(path)?), w, h);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header()?.write_image_data(rgb)?;
    Ok(())
}
