use std::time::Duration;

use pd_terminal::{CursorShape, Palette, SelectionKind, Terminal};
use slint::{Image, Model as _, Rgba8Pixel, SharedPixelBuffer};

use super::raster::{Fonts, Metrics, Painter, RowCursor, RowExtras};
use super::{FrameStats, TerminalRenderer, palette_from_tokens};

fn painter() -> Painter {
    let fonts = Fonts::bundled().unwrap();
    let m = Metrics::new(&fonts, 14.0, 1.0).unwrap();
    Painter::new(fonts, m, Palette::default(), ([0, 0, 255], 128))
}

/// Paints the first row of `t` and returns the pixels and the stride.
fn paint(p: &mut Painter, t: &Terminal, extras: RowExtras) -> (Vec<Rgba8Pixel>, usize) {
    let m = p.metrics();
    let cols = t.screen().cols();
    let stride = cols * m.cell_w as usize;
    let mut px = vec![Rgba8Pixel::default(); stride * m.cell_h as usize];
    p.paint_row(t.screen().visible_row(0), cols, extras, &mut px);
    (px, stride)
}

fn rgb(p: Rgba8Pixel) -> [u8; 3] {
    [p.r, p.g, p.b]
}

/// Pixels of cell `col` (all lines).
fn cell_pixels(px: &[Rgba8Pixel], stride: usize, m: Metrics, col: usize) -> Vec<[u8; 3]> {
    let cw = m.cell_w as usize;
    (0..m.cell_h as usize)
        .flat_map(|y| {
            px[y * stride + col * cw..y * stride + (col + 1) * cw]
                .iter()
                .map(|&p| rgb(p))
        })
        .collect()
}

fn feed(cols: usize, bytes: &[u8]) -> Terminal {
    let mut t = Terminal::new(cols, 2);
    t.feed(bytes);
    t
}

#[test]
fn cells_double_at_twice_the_scale() {
    let fonts = Fonts::bundled().unwrap();
    let one = Metrics::new(&fonts, 14.0, 1.0).unwrap();
    let two = Metrics::new(&fonts, 14.0, 2.0).unwrap();
    assert_eq!((one.cell_w, one.cell_h), (8, 19), "JetBrains Mono at 14 px");
    assert!(two.cell_w.abs_diff(2 * one.cell_w) <= 1, "{two:?}");
    assert!(two.cell_h.abs_diff(2 * one.cell_h) <= 1, "{two:?}");
    assert_eq!(one.grid_for(800.0, 190.0), (100, 10));
    assert_eq!(one.grid_for(-5.0, 7.0), (0, 0));
}

#[test]
fn glyphs_stay_inside_their_cells() {
    let mut p = painter();
    let m = p.metrics();
    let bg = Palette::default().background;
    // "W" and "@" are the widest ASCII glyphs; neighbours must stay clean.
    let t = feed(5, b" W @ ");
    let (px, stride) = paint(&mut p, &t, RowExtras::default());
    for col in [0, 2, 4] {
        assert!(
            cell_pixels(&px, stride, m, col).iter().all(|&c| c == bg),
            "ink leaked into cell {col}"
        );
    }
    for col in [1, 3] {
        assert!(cell_pixels(&px, stride, m, col).iter().any(|&c| c != bg));
    }
}

#[test]
fn colours_come_from_the_palette() {
    let mut p = painter();
    let m = p.metrics();
    let pal = Palette::default();
    let t = feed(3, b"\x1b[31;42m\xe2\x96\x88\x1b[0m \x1b[7mx");
    let (px, stride) = paint(&mut p, &t, RowExtras::default());
    // U+2588 FULL BLOCK fills its cell with the foreground.
    let block = cell_pixels(&px, stride, m, 0);
    let red = block.iter().filter(|&&c| c == pal.ansi[1]).count();
    assert!(
        red * 2 > block.len(),
        "mostly red: {red} of {}",
        block.len()
    );
    // Inverse: the background is the default foreground.
    assert!(cell_pixels(&px, stride, m, 2).contains(&pal.foreground));
}

#[test]
fn selection_and_reverse_video_change_the_background() {
    let mut p = painter();
    let m = p.metrics();
    let pal = Palette::default();
    let t = feed(3, b"   ");
    let extras = RowExtras {
        selected: Some((1, 2)),
        ..RowExtras::default()
    };
    let (px, stride) = paint(&mut p, &t, extras);
    let mixed = super::raster::tests_support::mix(pal.background, [0, 0, 255], 128);
    assert!(cell_pixels(&px, stride, m, 1).iter().all(|&c| c == mixed));
    assert!(
        cell_pixels(&px, stride, m, 0)
            .iter()
            .all(|&c| c == pal.background)
    );
    let extras = RowExtras {
        reverse_video: true,
        ..RowExtras::default()
    };
    let (px, stride) = paint(&mut p, &t, extras);
    assert!(
        cell_pixels(&px, stride, m, 0)
            .iter()
            .all(|&c| c == pal.foreground)
    );
}

#[test]
fn cursor_shapes() {
    let mut p = painter();
    let m = p.metrics();
    let pal = Palette::default();
    let t = feed(3, b"a  ");
    let mut cursor = RowCursor {
        col: 0,
        shape: CursorShape::Block,
        wide: false,
        focused: true,
    };
    let with = |c: RowCursor| RowExtras {
        cursor: Some(c),
        ..RowExtras::default()
    };
    // Focused block: the cell is filled with the cursor colour, and the glyph
    // is drawn in the background colour.
    let (px, stride) = paint(&mut p, &t, with(cursor));
    let cell = cell_pixels(&px, stride, m, 0);
    assert!(cell.contains(&pal.cursor) && cell.contains(&pal.background));
    // Unfocused block: an outline; the middle of the cell keeps its background.
    cursor.focused = false;
    let (px, stride) = paint(&mut p, &t, with(cursor));
    let cell = cell_pixels(&px, stride, m, 0);
    let cw = m.cell_w as usize;
    assert_eq!(cell[0], pal.cursor);
    assert_eq!(cell[cw + cw / 2], pal.background);
    // Bar: the left edge only.
    cursor = RowCursor {
        col: 1,
        shape: CursorShape::Bar,
        ..cursor
    };
    let (px, stride) = paint(&mut p, &t, with(cursor));
    let cell = cell_pixels(&px, stride, m, 1);
    assert_eq!(cell[0], pal.cursor);
    assert_eq!(cell[cw - 1], pal.background);
    // Underline: the bottom lines only.
    cursor.shape = CursorShape::Underline;
    let (px, stride) = paint(&mut p, &t, with(cursor));
    let cell = cell_pixels(&px, stride, m, 1);
    assert_eq!(cell[0], pal.background);
    assert_eq!(*cell.last().unwrap(), pal.cursor);
}

#[test]
fn underline_and_strike_span_the_cell() {
    let mut p = painter();
    let m = p.metrics();
    let pal = Palette::default();
    let t = feed(2, b"\x1b[4;9m ");
    let (px, stride) = paint(&mut p, &t, RowExtras::default());
    let cell = cell_pixels(&px, stride, m, 0);
    let cw = m.cell_w as usize;
    let full_lines = cell
        .chunks(cw)
        .filter(|line| line.iter().all(|&c| c == pal.foreground))
        .count();
    assert!(full_lines >= 2, "underline and strike lines: {full_lines}");
}

#[test]
fn a_missing_wide_glyph_is_a_box_across_two_cells() {
    let mut p = painter();
    let m = p.metrics();
    let bg = Palette::default().background;
    let t = feed(4, "漢x".as_bytes());
    let (px, stride) = paint(&mut p, &t, RowExtras::default());
    assert!(cell_pixels(&px, stride, m, 0).iter().any(|&c| c != bg));
    assert!(cell_pixels(&px, stride, m, 1).iter().any(|&c| c != bg));
}

#[test]
fn the_glyph_cache_is_bounded() {
    let mut p = painter();
    let mut t = Terminal::new(100, 1);
    for block in 0..50u32 {
        let s: String = (0..100)
            .filter_map(|i| char::from_u32(0x4e00 + block * 100 + i))
            .collect();
        t.feed(format!("\r{s}").as_bytes());
        let _ = paint(&mut p, &t, RowExtras::default());
        assert!(p.cached_glyphs() <= 4096);
    }
}

fn image_pixels(i: &Image) -> SharedPixelBuffer<Rgba8Pixel> {
    i.to_rgba8().expect("row images are RGBA")
}

fn renderer() -> TerminalRenderer {
    TerminalRenderer::new(
        14.0,
        1.0,
        (Palette::default(), ([0, 0, 255], 128)),
        super::native_clock,
    )
    .unwrap()
}

#[test]
fn the_renderer_draws_only_what_changed() {
    let mut r = renderer();
    let mut t = Terminal::new(20, 4);
    t.feed(b"$ ");
    assert_eq!(r.update(t.screen_mut()), 4, "first frame: every row");
    let model = r.model();
    assert_eq!(model.row_count(), 4);
    let first = model.row_data(0).unwrap();
    assert_eq!((first.size().width, first.size().height), (160, 19));
    assert_eq!(r.update(t.screen_mut()), 0, "nothing changed");
    t.feed(b"l");
    assert_eq!(r.update(t.screen_mut()), 1, "typing redraws one row");
    t.feed(b"s\r\n");
    assert_eq!(r.update(t.screen_mut()), 2, "the cursor's old and new rows");
    t.feed(b"a\r\nb\r\nc\r\nd");
    assert_eq!(r.update(t.screen_mut()), 4, "every row now holds new text");
    // Two more lines scroll the screen by two: the two rows that moved are
    // not redrawn; the two new ones are, and so is the row the cursor left
    // (it moved up with the scroll).
    t.feed(b"\r\ne\r\nf");
    assert_eq!(r.update(t.screen_mut()), 3);
    assert_eq!(model.row_count(), 4);
}

#[test]
fn the_cursor_blinks_by_redrawing_its_row() {
    let mut r = renderer();
    let mut t = Terminal::new(10, 3);
    t.feed(b"\x1b[1 q");
    r.update(t.screen_mut());
    let on = image_pixels(&r.model().row_data(0).unwrap());
    r.set_blink_on(false);
    assert_eq!(r.update(t.screen_mut()), 1);
    let off = image_pixels(&r.model().row_data(0).unwrap());
    assert_ne!(on.as_bytes(), off.as_bytes());
    r.set_blink_on(true);
    assert_eq!(r.update(t.screen_mut()), 1);
    // A steady cursor ignores the blink phase.
    t.feed(b"\x1b[2 q");
    r.set_blink_on(false);
    assert_eq!(r.update(t.screen_mut()), 0);
}

#[test]
fn new_colours_and_scale_redraw_everything() {
    let mut r = renderer();
    let mut t = Terminal::new(10, 3);
    r.update(t.screen_mut());
    let tokens = crate::theme::tokens(pd_theme_model::Appearance::new(
        pd_theme_model::ThemeFamily::ALL[1],
        pd_theme_model::ThemeMode::Light,
    ));
    r.set_colours(palette_from_tokens(tokens));
    assert_eq!(r.update(t.screen_mut()), 3);
    r.set_font(14.0, 2.0).unwrap();
    assert_eq!(r.update(t.screen_mut()), 3);
    let img = r.model().row_data(0).unwrap();
    assert_eq!(img.size().width, 10 * r.metrics().cell_w);
    r.set_font(14.0, 2.0).unwrap();
    assert_eq!(r.update(t.screen_mut()), 0, "same scale: nothing to redraw");
}

#[test]
fn selection_redraws_and_shows() {
    let mut r = renderer();
    let mut t = Terminal::new(10, 3);
    t.feed(b"hello");
    r.update(t.screen_mut());
    let before = image_pixels(&r.model().row_data(0).unwrap());
    t.screen_mut().start_selection(0, 0, SelectionKind::Word);
    assert_eq!(r.update(t.screen_mut()), 3);
    let after = image_pixels(&r.model().row_data(0).unwrap());
    assert_ne!(before.as_bytes(), after.as_bytes());
}

#[test]
fn theme_palettes_map_every_ansi_colour() {
    for family in pd_theme_model::ThemeFamily::ALL {
        for mode in [
            pd_theme_model::ThemeMode::Dark,
            pd_theme_model::ThemeMode::Light,
        ] {
            let t = crate::theme::tokens(pd_theme_model::Appearance::new(family, mode));
            let (p, (sel, alpha)) = palette_from_tokens(t);
            assert_eq!(p.ansi[1], [t.ansi_red.r, t.ansi_red.g, t.ansi_red.b]);
            assert_eq!(
                p.background,
                [
                    t.terminal_background.r,
                    t.terminal_background.g,
                    t.terminal_background.b
                ]
            );
            assert_eq!((sel, alpha), (p.selection, t.terminal_selection.a));
        }
    }
}

#[test]
fn frame_stats() {
    let mut s = FrameStats::default();
    assert!(s.quantile(0.5).is_none());
    assert_eq!(s.summary(), "terminal draw: no frames yet");
    for ms in 1..=300u64 {
        s.record(Duration::from_millis(ms));
    }
    assert_eq!(s.len(), 240, "bounded");
    assert_eq!(s.quantile(0.0), Some(Duration::from_millis(61)));
    assert_eq!(s.quantile(1.0), Some(Duration::from_millis(300)));
    assert_eq!(s.over_budget(), 240);
    assert!(s.summary().starts_with("terminal draw: p50"));
}
