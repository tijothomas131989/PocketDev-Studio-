//! The terminal model (domain layer).
//!
//! [`Terminal`] parses program output with `vte` and keeps a [`Screen`]:
//! the primary and alternate grids, a bounded scrollback, the cursor and the
//! modes, plus *damage* (what changed) so a renderer redraws only changed
//! rows. [`input`] turns keys, pastes and mouse events into the bytes the
//! program expects. Pure: no I/O, no threads, no UI; it builds for every
//! target, the web included.
//!
//! Colours are stored as the program asked for them ([`Color`]); a theme's
//! [`Palette`] turns them into RGB at draw time, so a theme change never
//! touches the screen.
#![forbid(unsafe_code)]

mod cell;
mod color;
pub mod input;
mod screen;
mod selection;
mod terminal;

pub use cell::{Cell, Flags, Pen, Row};
pub use color::{Color, Palette, Rgb, xterm_256};
pub use screen::{
    CursorShape, CursorView, DEFAULT_SCROLLBACK, Damage, Found, MAX_COLS, MAX_LINES, Modes,
    MouseMode, Screen,
};
pub use selection::{Point, Selection, SelectionKind};
pub use terminal::Terminal;

#[cfg(test)]
mod tests;
