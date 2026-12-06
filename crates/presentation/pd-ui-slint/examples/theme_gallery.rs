//! Renders all 20 appearances to PNG for the human-eye theme review
//! (roadmap checklist: "20-Appearance Theme Audit").
//!
//! Run through `cargo xtask theme-gallery [OUT_DIR]`. Writes one PNG per
//! appearance plus `contact-sheet.png` (Light row-pair on top, Dark below).
//! Each image shows three Compact screens side by side: Home (cards A/B,
//! primary button, text field, status pills, bottom navigation), Workspace
//! (code and terminal surfaces) and Themes (swatches and switches).
#![allow(clippy::print_stdout)] // command-line tool output

#[path = "../tests/support/mod.rs"]
mod support;

use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};

use pd_app::AppCommand;
use pd_core::Route;
use pd_theme_model::{Appearance, ThemeFamily, ThemeMode};
use pd_ui_slint::launch;
use slint::ComponentHandle as _;
use support::{Frame, Screen};

/// One screen; three screens make one gallery image.
const SCREEN_W: u32 = 440;
const W: u32 = 3 * SCREEN_W;
const H: u32 = 960;
const SCREENS: [Route; 3] = [Route::Home, Route::Workspace, Route::Appearance];
/// Contact-sheet thumbnails are W/3 × H/3.
const SCALE: usize = 3;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let out = std::env::args_os()
        .nth(1)
        .map_or_else(|| PathBuf::from("target/theme-gallery"), PathBuf::from);
    std::fs::create_dir_all(&out)?;

    let screen = Screen::install()?;
    let (app, controller) = launch(support::controller)?;
    app.show()?;
    controller.dispatch(AppCommand::SetReducedMotion(true));
    screen.pump();

    let (tw, th) = (W as usize / SCALE, H as usize / SCALE);
    let cols = 5;
    let mut sheet = vec![0u8; cols * tw * 4 * th * 3];
    let sheet_w = cols * tw;

    for (i, appearance) in sheet_order().enumerate() {
        controller.dispatch(AppCommand::SetThemeFamily(appearance.family));
        controller.dispatch(AppCommand::SetThemeMode(appearance.mode));
        screen.pump();
        let frame = triptych(&screen, &controller);
        let name = format!(
            "{}-{}.png",
            appearance.family.slug(),
            appearance.mode.name().to_lowercase()
        );
        write_png(&out.join(&name), W, H, &frame.rgb_bytes())?;
        paste_thumbnail(
            &mut sheet,
            sheet_w,
            &frame,
            (i % cols) * tw,
            (i / cols) * th,
        );
        println!("rendered {:<28} -> {name}", appearance.to_string());
    }
    let sheet_path = out.join("contact-sheet.png");
    write_png(
        &sheet_path,
        u32::try_from(sheet_w)?,
        u32::try_from(4 * th)?,
        &sheet,
    )?;
    println!("contact sheet: {}", sheet_path.display());
    app.hide()?;
    Ok(())
}

/// Renders the three screens and places them side by side.
fn triptych(screen: &Screen, controller: &pd_app::AppController) -> Frame {
    let mut pixels = vec![slint::Rgb8Pixel::default(); (W * H) as usize];
    for (i, route) in SCREENS.into_iter().enumerate() {
        controller.dispatch(AppCommand::Navigate(route));
        screen.pump();
        screen.render(SCREEN_W, H); // lay out the new screen first
        let part = screen.render(SCREEN_W, H);
        for y in 0..H as usize {
            let src = &part.pixels[y * SCREEN_W as usize..(y + 1) * SCREEN_W as usize];
            let at = y * W as usize + i * SCREEN_W as usize;
            pixels[at..at + SCREEN_W as usize].copy_from_slice(src);
        }
    }
    Frame {
        width: W as usize,
        height: H as usize,
        pixels,
    }
}

/// Light families 1–10 (two rows), then Dark families 1–10.
fn sheet_order() -> impl Iterator<Item = Appearance> {
    ThemeMode::ALL.into_iter().flat_map(|m| {
        ThemeFamily::ALL
            .into_iter()
            .map(move |f| Appearance::new(f, m))
    })
}

/// Box-filter downscale by `SCALE` into the sheet at (`x0`, `y0`).
fn paste_thumbnail(sheet: &mut [u8], sheet_w: usize, frame: &Frame, x0: usize, y0: usize) {
    let n = u32::try_from(SCALE * SCALE).unwrap_or(1);
    for y in 0..frame.height / SCALE {
        for x in 0..frame.width / SCALE {
            let mut acc = [0u32; 3];
            for dy in 0..SCALE {
                for dx in 0..SCALE {
                    let p = frame.at(x * SCALE + dx, y * SCALE + dy);
                    acc[0] += u32::from(p.r);
                    acc[1] += u32::from(p.g);
                    acc[2] += u32::from(p.b);
                }
            }
            let i = ((y0 + y) * sheet_w + x0 + x) * 3;
            for (c, sum) in acc.into_iter().enumerate() {
                sheet[i + c] = u8::try_from(sum / n).unwrap_or(u8::MAX);
            }
        }
    }
}

fn write_png(path: &Path, w: u32, h: u32, rgb: &[u8]) -> Result<(), Box<dyn std::error::Error>> {
    let mut encoder = png::Encoder::new(BufWriter::new(File::create(path)?), w, h);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header()?.write_image_data(rgb)?;
    Ok(())
}
