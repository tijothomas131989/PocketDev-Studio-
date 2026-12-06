//! Colours as the terminal model stores them, and the palette that turns them
//! into RGB. The model never stores theme colours: a theme change only swaps
//! the [`Palette`], so the screen does not have to be rewritten.

/// An RGB colour.
pub type Rgb = [u8; 3];

/// A cell colour as the program asked for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Color {
    /// The theme's default foreground or background.
    #[default]
    Default,
    /// One of the 256 indexed colours; 0–15 come from the theme.
    Indexed(u8),
    /// A true colour (`38;2;r;g;b`).
    Rgb(u8, u8, u8),
}

/// The colours a theme supplies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Palette {
    /// ANSI colours 0–15 (black, red, …, bright white).
    pub ansi: [Rgb; 16],
    pub foreground: Rgb,
    pub background: Rgb,
    pub cursor: Rgb,
    pub selection: Rgb,
}

impl Default for Palette {
    /// xterm's defaults on a dark background (used by tests and headless tools).
    fn default() -> Self {
        Self {
            ansi: [
                [0x00, 0x00, 0x00],
                [0xcd, 0x31, 0x31],
                [0x0d, 0xbc, 0x79],
                [0xe5, 0xe5, 0x10],
                [0x24, 0x72, 0xc8],
                [0xbc, 0x3f, 0xbc],
                [0x11, 0xa8, 0xcd],
                [0xe5, 0xe5, 0xe5],
                [0x66, 0x66, 0x66],
                [0xf1, 0x4c, 0x4c],
                [0x23, 0xd1, 0x8b],
                [0xf5, 0xf5, 0x43],
                [0x3b, 0x8e, 0xea],
                [0xd6, 0x70, 0xd6],
                [0x29, 0xb8, 0xdb],
                [0xff, 0xff, 0xff],
            ],
            foreground: [0xd4, 0xd4, 0xd4],
            background: [0x1e, 0x1e, 0x2e],
            cursor: [0xd4, 0xd4, 0xd4],
            selection: [0x26, 0x4f, 0x78],
        }
    }
}

impl Palette {
    /// The RGB value of a foreground colour. Bold text in colours 0–7 uses
    /// the bright variant, as most terminals do.
    #[must_use]
    pub fn foreground(&self, color: Color, bold: bool) -> Rgb {
        match color {
            Color::Default => self.foreground,
            Color::Indexed(n) if bold && n < 8 => self.ansi[usize::from(n) + 8],
            other => self.resolve(other, self.foreground),
        }
    }

    /// The RGB value of a background colour.
    #[must_use]
    pub fn background(&self, color: Color) -> Rgb {
        self.resolve(color, self.background)
    }

    fn resolve(&self, color: Color, default: Rgb) -> Rgb {
        match color {
            Color::Default => default,
            Color::Indexed(n) if n < 16 => self.ansi[usize::from(n)],
            Color::Indexed(n) => xterm_256(n),
            Color::Rgb(r, g, b) => [r, g, b],
        }
    }
}

/// xterm's fixed colours 16–255 (the 6×6×6 cube and the grey ramp). Colours
/// 0–15 belong to the theme; for them this returns xterm's defaults.
#[must_use]
pub fn xterm_256(n: u8) -> Rgb {
    match n {
        0..=15 => Palette::default().ansi[usize::from(n)],
        16..=231 => {
            let i = n - 16;
            let level = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
            [level(i / 36), level((i / 6) % 6), level(i % 6)]
        }
        _ => {
            let g = 8 + (n - 232) * 10;
            [g, g, g]
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indexed_colours_follow_xterm() {
        assert_eq!(xterm_256(16), [0, 0, 0]);
        assert_eq!(xterm_256(196), [255, 0, 0]);
        assert_eq!(xterm_256(231), [255, 255, 255]);
        assert_eq!(xterm_256(232), [8, 8, 8]);
        assert_eq!(xterm_256(255), [238, 238, 238]);
    }

    #[test]
    fn the_palette_supplies_the_first_sixteen_and_the_defaults() {
        let mut p = Palette::default();
        p.ansi[1] = [1, 2, 3];
        p.ansi[9] = [4, 5, 6];
        assert_eq!(p.foreground(Color::Indexed(1), false), [1, 2, 3]);
        assert_eq!(p.foreground(Color::Indexed(1), true), [4, 5, 6]);
        assert_eq!(p.background(Color::Indexed(1)), [1, 2, 3]);
        assert_eq!(p.foreground(Color::Default, false), p.foreground);
        assert_eq!(p.background(Color::Default), p.background);
        assert_eq!(p.background(Color::Rgb(9, 8, 7)), [9, 8, 7]);
    }
}
