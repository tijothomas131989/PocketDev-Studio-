//! Cells, their attributes, and rows of cells.

use crate::color::Color;

/// Cell attributes, as a small bit set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct Flags(u16);

impl Flags {
    pub const BOLD: Self = Self(1);
    pub const DIM: Self = Self(1 << 1);
    pub const ITALIC: Self = Self(1 << 2);
    pub const UNDERLINE: Self = Self(1 << 3);
    pub const BLINK: Self = Self(1 << 4);
    pub const INVERSE: Self = Self(1 << 5);
    pub const HIDDEN: Self = Self(1 << 6);
    pub const STRIKE: Self = Self(1 << 7);
    /// The first cell of a double-width character.
    pub const WIDE: Self = Self(1 << 8);
    /// The second cell of a double-width character; draws nothing itself.
    pub const WIDE_SPACER: Self = Self(1 << 9);

    #[must_use]
    pub const fn empty() -> Self {
        Self(0)
    }

    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    pub fn insert(&mut self, other: Self) {
        self.0 |= other.0;
    }

    pub fn remove(&mut self, other: Self) {
        self.0 &= !other.0;
    }

    pub fn set(&mut self, other: Self, on: bool) {
        if on {
            self.insert(other);
        } else {
            self.remove(other);
        }
    }

    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

/// The attributes new text is written with (SGR state).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Pen {
    pub fg: Color,
    pub bg: Color,
    pub flags: Flags,
}

/// One character cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    pub ch: char,
    pub fg: Color,
    pub bg: Color,
    pub flags: Flags,
}

impl Default for Cell {
    fn default() -> Self {
        Self::blank(Color::Default)
    }
}

impl Cell {
    /// An empty cell with the given background (erase uses the pen's
    /// background, as xterm does).
    #[must_use]
    pub const fn blank(bg: Color) -> Self {
        Self {
            ch: ' ',
            fg: Color::Default,
            bg,
            flags: Flags::empty(),
        }
    }

    #[must_use]
    pub const fn is_spacer(&self) -> bool {
        self.flags.contains(Flags::WIDE_SPACER)
    }

    #[must_use]
    pub const fn is_wide(&self) -> bool {
        self.flags.contains(Flags::WIDE)
    }
}

/// One line of cells. Rows in the scrollback keep the width they had when
/// they scrolled off, so a row may be shorter or longer than the screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub(crate) cells: Vec<Cell>,
    /// The line continues on the next row (it was wrapped automatically).
    pub(crate) wrapped: bool,
}

impl Row {
    pub(crate) fn blank(cols: usize, bg: Color) -> Self {
        Self {
            cells: vec![Cell::blank(bg); cols],
            wrapped: false,
        }
    }

    #[must_use]
    pub fn cells(&self) -> &[Cell] {
        &self.cells
    }

    /// The cell at `col`, or a blank one past the row's end.
    #[must_use]
    pub fn cell(&self, col: usize) -> Cell {
        self.cells.get(col).copied().unwrap_or_default()
    }

    #[must_use]
    pub fn wrapped(&self) -> bool {
        self.wrapped
    }

    /// The row's text with trailing spaces removed (wide-character spacers
    /// are skipped).
    #[must_use]
    pub fn text(&self) -> String {
        self.text_range(0, self.cells.len())
    }

    /// The text of columns `from..to`, trailing spaces removed.
    #[must_use]
    pub fn text_range(&self, from: usize, to: usize) -> String {
        let to = to.min(self.cells.len());
        let from = from.min(to);
        let s: String = self.cells[from..to]
            .iter()
            .filter(|c| !c.is_spacer())
            .map(|c| c.ch)
            .collect();
        s.trim_end_matches(' ').to_owned()
    }

    pub(crate) fn resize(&mut self, cols: usize, bg: Color) {
        self.cells.resize(cols, Cell::blank(bg));
        if let Some(last) = self.cells.last_mut()
            && last.is_wide()
        {
            // Its spacer was cut off.
            *last = Cell::blank(last.bg);
        }
    }

    /// Breaks up a wide character that `col` is part of, so a write at `col`
    /// never leaves half of one behind.
    pub(crate) fn clear_wide(&mut self, col: usize) {
        let Some(cell) = self.cells.get(col).copied() else {
            return;
        };
        if cell.is_wide() {
            self.cells[col] = Cell::blank(cell.bg);
            if let Some(next) = self.cells.get_mut(col + 1)
                && next.is_spacer()
            {
                *next = Cell::blank(next.bg);
            }
        } else if cell.is_spacer() {
            self.cells[col] = Cell::blank(cell.bg);
            if col > 0 && self.cells[col - 1].is_wide() {
                self.cells[col - 1] = Cell::blank(self.cells[col - 1].bg);
            }
        }
    }

    /// Erases columns `from..to`.
    pub(crate) fn erase(&mut self, from: usize, to: usize, blank: Cell) {
        let to = to.min(self.cells.len());
        if from >= to {
            return;
        }
        self.clear_wide(from);
        self.clear_wide(to - 1);
        self.cells[from..to].fill(blank);
    }

    /// Inserts `n` blanks at `at`, pushing the rest right (cells past the end
    /// are lost).
    pub(crate) fn insert_blanks(&mut self, at: usize, n: usize, blank: Cell) {
        let cols = self.cells.len();
        if at >= cols {
            return;
        }
        self.clear_wide(at);
        let n = n.min(cols - at);
        self.cells.truncate(cols - n);
        self.cells
            .splice(at..at, std::iter::repeat_n(blank, n))
            .for_each(drop);
        if self.cells[cols - 1].is_wide() {
            self.cells[cols - 1] = Cell::blank(self.cells[cols - 1].bg);
        }
    }

    /// Deletes `n` cells at `at`, pulling the rest left and filling the end
    /// with blanks.
    pub(crate) fn delete(&mut self, at: usize, n: usize, blank: Cell) {
        let cols = self.cells.len();
        if at >= cols {
            return;
        }
        let n = n.min(cols - at);
        self.clear_wide(at);
        self.clear_wide(at + n - 1);
        self.cells.drain(at..at + n);
        self.cells.extend(std::iter::repeat_n(blank, n));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(text: &str) -> Row {
        Row {
            cells: text
                .chars()
                .map(|ch| Cell {
                    ch,
                    ..Cell::default()
                })
                .collect(),
            wrapped: false,
        }
    }

    fn wide_at(r: &mut Row, col: usize, ch: char) {
        r.cells[col] = Cell {
            ch,
            flags: Flags::WIDE,
            ..Cell::default()
        };
        r.cells[col + 1] = Cell {
            flags: Flags::WIDE_SPACER,
            ..Cell::default()
        };
    }

    #[test]
    fn flags_are_a_bit_set() {
        let mut f = Flags::BOLD.union(Flags::ITALIC);
        assert!(f.contains(Flags::BOLD) && f.contains(Flags::ITALIC));
        f.remove(Flags::BOLD);
        assert!(!f.contains(Flags::BOLD));
        f.set(Flags::STRIKE, true);
        assert!(f.contains(Flags::STRIKE));
    }

    #[test]
    fn erasing_half_of_a_wide_character_erases_all_of_it() {
        let mut r = row("ab  cd");
        wide_at(&mut r, 2, '漢');
        assert_eq!(r.text(), "ab漢cd");
        r.erase(3, 4, Cell::default());
        assert_eq!(r.text(), "ab  cd");
        assert!(r.cells.iter().all(|c| !c.is_wide() && !c.is_spacer()));
    }

    #[test]
    fn insert_and_delete_shift_cells() {
        let mut r = row("abcdef");
        r.insert_blanks(1, 2, Cell::default());
        assert_eq!(r.text(), "a  bcd");
        r.delete(1, 2, Cell::default());
        assert_eq!(r.text(), "abcd");
        assert_eq!(r.cells.len(), 6);
        r.delete(4, 99, Cell::default());
        assert_eq!(r.cells.len(), 6);
    }

    #[test]
    fn a_wide_character_pushed_off_the_end_is_removed() {
        let mut r = row("abcd  ");
        wide_at(&mut r, 4, '字');
        r.insert_blanks(0, 1, Cell::default());
        assert!(!r.cells[5].is_wide());
        let mut r = row("abc  ");
        wide_at(&mut r, 3, '字');
        r.resize(4, Color::Default);
        assert_eq!(r.text(), "abc");
    }

    #[test]
    fn text_range_skips_spacers_and_trailing_spaces() {
        let mut r = row("x   y ");
        wide_at(&mut r, 1, '日');
        assert_eq!(r.text_range(0, 4), "x日");
        assert_eq!(r.text(), "x日 y");
        assert_eq!(r.cell(99), Cell::default());
    }
}
