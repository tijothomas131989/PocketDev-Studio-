//! Text selection, in absolute line coordinates (see [`crate::Screen`]), so
//! it stays on its text while new output scrolls the screen.

use crate::cell::Row;

/// A position: an absolute line and a column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Point {
    pub line: u64,
    pub col: usize,
}

/// How a selection grows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SelectionKind {
    /// Cell by cell (press and drag).
    #[default]
    Simple,
    /// Whole words (double tap or click).
    Word,
    /// Whole lines (triple tap or click).
    Line,
}

/// A selection: where it started and where its moving end is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selection {
    pub anchor: Point,
    pub head: Point,
    pub kind: SelectionKind,
}

/// Characters that end a word, besides whitespace.
const WORD_DELIMITERS: &str = "\"'`()[]{}<>|,;";

fn is_word_char(c: char) -> bool {
    !c.is_whitespace() && !WORD_DELIMITERS.contains(c)
}

impl Selection {
    #[must_use]
    pub fn new(at: Point, kind: SelectionKind) -> Self {
        Self {
            anchor: at,
            head: at,
            kind,
        }
    }

    /// The first and last line it touches.
    #[must_use]
    pub fn line_range(&self) -> (u64, u64) {
        let (a, b) = self.ordered();
        (a.line, b.line)
    }

    fn ordered(&self) -> (Point, Point) {
        if self.anchor <= self.head {
            (self.anchor, self.head)
        } else {
            (self.head, self.anchor)
        }
    }

    /// The selected range, both ends inclusive, after expanding to words or
    /// lines. `row_at` gives the row on an absolute line.
    pub fn bounds<'a>(
        &self,
        row_at: impl Fn(u64) -> Option<&'a Row>,
        cols: usize,
    ) -> (Point, Point) {
        let (mut start, mut end) = self.ordered();
        match self.kind {
            SelectionKind::Simple => {}
            SelectionKind::Line => {
                start.col = 0;
                end.col = cols.saturating_sub(1);
            }
            SelectionKind::Word => {
                if let Some(row) = row_at(start.line) {
                    start.col = word_start(row, start.col);
                }
                if let Some(row) = row_at(end.line) {
                    end.col = word_end(row, end.col);
                }
            }
        }
        (start, end)
    }
}

/// Part of a word: a word character, or the second half of a wide one.
fn wordy(row: &Row, col: usize) -> bool {
    let cell = row.cell(col);
    cell.is_spacer() || is_word_char(cell.ch)
}

fn word_start(row: &Row, col: usize) -> usize {
    if !wordy(row, col) {
        return col;
    }
    let mut c = col;
    while c > 0 && wordy(row, c - 1) {
        c -= 1;
    }
    c
}

fn word_end(row: &Row, col: usize) -> usize {
    if !wordy(row, col) {
        return col;
    }
    let mut c = col;
    while c + 1 < row.cells().len() && wordy(row, c + 1) {
        c += 1;
    }
    c
}
