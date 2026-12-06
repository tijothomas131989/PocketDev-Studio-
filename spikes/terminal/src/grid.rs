//! A minimal terminal screen fed by the `vte` parser: enough of the protocol
//! for the spike's workloads (printing, CR/LF/BS/TAB, scrolling, SGR colours
//! including 256 and true colour, bold, cursor position, erase). Stage 1
//! chooses the real terminal model; this one exists to drive the renderers.
//!
//! The screen tracks what changed since the renderer last looked: lines
//! scrolled off the top and rows whose cells changed (in screen
//! coordinates after the scroll).

/// An RGB colour.
pub type Rgb = [u8; 3];

/// The standard 16-colour palette (xterm defaults).
pub const ANSI: [Rgb; 16] = [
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
];
pub const DEFAULT_FG: Rgb = [0xd4, 0xd4, 0xd4];
pub const DEFAULT_BG: Rgb = [0x1e, 0x1e, 0x2e];

/// One character cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    pub ch: char,
    pub fg: Rgb,
    pub bg: Rgb,
    pub bold: bool,
}

impl Default for Cell {
    fn default() -> Self {
        Self {
            ch: ' ',
            fg: DEFAULT_FG,
            bg: DEFAULT_BG,
            bold: false,
        }
    }
}

/// What a renderer must redraw.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Damage {
    /// Lines that scrolled off the top since the last take.
    pub scrolled: usize,
    /// Rows to redraw (after applying `scrolled`), ascending.
    pub rows: Vec<usize>,
}

/// The visible screen.
#[derive(Debug, Clone)]
pub struct Screen {
    cols: usize,
    rows: usize,
    cells: Vec<Cell>,
    row: usize,
    col: usize,
    pen: Cell,
    dirty: Vec<bool>,
    scrolled: usize,
}

impl Screen {
    #[must_use]
    pub fn new(cols: usize, rows: usize) -> Self {
        Self {
            cols,
            rows,
            cells: vec![Cell::default(); cols * rows],
            row: 0,
            col: 0,
            pen: Cell::default(),
            dirty: vec![true; rows],
            scrolled: 0,
        }
    }

    #[must_use]
    pub fn cols(&self) -> usize {
        self.cols
    }

    #[must_use]
    pub fn rows(&self) -> usize {
        self.rows
    }

    /// The cells of one row.
    #[must_use]
    pub fn row(&self, r: usize) -> &[Cell] {
        &self.cells[r * self.cols..(r + 1) * self.cols]
    }

    /// The text of one row, trailing spaces removed (for tests).
    #[cfg(test)]
    #[must_use]
    pub fn row_text(&self, r: usize) -> String {
        self.row(r)
            .iter()
            .map(|c| c.ch)
            .collect::<String>()
            .trim_end()
            .to_owned()
    }

    /// Returns and clears what changed.
    pub fn take_damage(&mut self) -> Damage {
        let rows = self
            .dirty
            .iter()
            .enumerate()
            .filter_map(|(i, d)| d.then_some(i))
            .collect();
        self.dirty.fill(false);
        Damage {
            scrolled: std::mem::take(&mut self.scrolled),
            rows,
        }
    }

    fn scroll_up(&mut self) {
        self.cells.copy_within(self.cols.., 0);
        let last = (self.rows - 1) * self.cols;
        let blank = Cell {
            ch: ' ',
            ..self.pen
        };
        self.cells[last..].fill(blank);
        self.dirty.remove(0);
        self.dirty.push(true);
        self.scrolled += 1;
    }

    fn line_feed(&mut self) {
        if self.row + 1 == self.rows {
            self.scroll_up();
        } else {
            self.row += 1;
        }
    }

    fn put(&mut self, ch: char) {
        if self.col >= self.cols {
            self.col = 0;
            self.line_feed();
        }
        let i = self.row * self.cols + self.col;
        let cell = Cell { ch, ..self.pen };
        if self.cells[i] != cell {
            self.cells[i] = cell;
            self.dirty[self.row] = true;
        }
        self.col += 1;
    }

    fn erase(&mut self, from: usize, to: usize) {
        let blank = Cell {
            ch: ' ',
            ..self.pen
        };
        for i in from..to {
            if self.cells[i] != blank {
                self.cells[i] = blank;
                self.dirty[i / self.cols] = true;
            }
        }
    }

    fn sgr(&mut self, params: &vte::Params) {
        let mut it = params.iter().map(|p| p.first().copied().unwrap_or(0));
        let mut any = false;
        while let Some(p) = it.next() {
            any = true;
            match p {
                0 => self.pen = Cell::default(),
                1 => self.pen.bold = true,
                22 => self.pen.bold = false,
                30..=37 => self.pen.fg = ANSI[usize::from(p - 30)],
                90..=97 => self.pen.fg = ANSI[usize::from(p - 90 + 8)],
                39 => self.pen.fg = DEFAULT_FG,
                40..=47 => self.pen.bg = ANSI[usize::from(p - 40)],
                100..=107 => self.pen.bg = ANSI[usize::from(p - 100 + 8)],
                49 => self.pen.bg = DEFAULT_BG,
                38 | 48 => {
                    let colour = match it.next() {
                        Some(5) => it.next().map(xterm_256),
                        Some(2) => match (it.next(), it.next(), it.next()) {
                            (Some(r), Some(g), Some(b)) => Some([byte(r), byte(g), byte(b)]),
                            _ => None,
                        },
                        _ => None,
                    };
                    if let Some(c) = colour {
                        if p == 38 {
                            self.pen.fg = c;
                        } else {
                            self.pen.bg = c;
                        }
                    }
                }
                _ => {}
            }
        }
        if !any {
            self.pen = Cell::default();
        }
    }
}

fn byte(v: u16) -> u8 {
    u8::try_from(v.min(255)).unwrap_or(u8::MAX)
}

/// xterm's 256-colour palette.
fn xterm_256(n: u16) -> Rgb {
    let n = n.min(255);
    match n {
        0..=15 => ANSI[usize::from(n)],
        16..=231 => {
            let i = n - 16;
            let level = |v: u16| if v == 0 { 0 } else { byte(55 + v * 40) };
            [level(i / 36), level((i / 6) % 6), level(i % 6)]
        }
        _ => {
            let g = byte(8 + (n - 232) * 10);
            [g, g, g]
        }
    }
}

impl vte::Perform for Screen {
    fn print(&mut self, c: char) {
        self.put(c);
    }

    fn execute(&mut self, byte: u8) {
        match byte {
            b'\n' => self.line_feed(),
            b'\r' => self.col = 0,
            0x08 => self.col = self.col.saturating_sub(1),
            b'\t' => self.col = ((self.col / 8 + 1) * 8).min(self.cols - 1),
            _ => {}
        }
    }

    fn csi_dispatch(&mut self, params: &vte::Params, _: &[u8], _: bool, action: char) {
        let arg = |i: usize, default: u16| {
            params
                .iter()
                .nth(i)
                .and_then(|p| p.first().copied())
                .filter(|&v| v != 0)
                .unwrap_or(default)
        };
        match action {
            'm' => self.sgr(params),
            'H' | 'f' => {
                self.row = usize::from(arg(0, 1) - 1).min(self.rows - 1);
                self.col = usize::from(arg(1, 1) - 1).min(self.cols - 1);
            }
            'J' => match arg(0, 0) {
                2 | 3 => self.erase(0, self.cells.len()),
                0 => self.erase(self.row * self.cols + self.col, self.cells.len()),
                _ => {}
            },
            'K' => {
                let start = self.row * self.cols;
                match arg(0, 0) {
                    0 => self.erase(start + self.col, start + self.cols),
                    2 => self.erase(start, start + self.cols),
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

/// Parser plus screen.
pub struct Terminal {
    parser: vte::Parser,
    pub screen: Screen,
}

impl Terminal {
    #[must_use]
    pub fn new(cols: usize, rows: usize) -> Self {
        Self {
            parser: vte::Parser::new(),
            screen: Screen::new(cols, rows),
        }
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        self.parser.advance(&mut self.screen, bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prints_wraps_and_scrolls() {
        let mut t = Terminal::new(5, 2);
        t.feed(b"abcdefg");
        assert_eq!(t.screen.row_text(0), "abcde");
        assert_eq!(t.screen.row_text(1), "fg");
        t.screen.take_damage();
        t.feed(b"\r\nxy");
        assert_eq!(t.screen.row_text(0), "fg");
        assert_eq!(t.screen.row_text(1), "xy");
        assert_eq!(
            t.screen.take_damage(),
            Damage {
                scrolled: 1,
                rows: vec![1]
            }
        );
    }

    #[test]
    fn colours_and_bold() {
        let mut t = Terminal::new(10, 1);
        t.feed(b"\x1b[1;31mA\x1b[0mB\x1b[38;5;196mC\x1b[48;2;1;2;3mD");
        let r = t.screen.row(0);
        assert_eq!((r[0].fg, r[0].bold), (ANSI[1], true));
        assert_eq!((r[1].fg, r[1].bold), (DEFAULT_FG, false));
        assert_eq!(r[2].fg, [255, 0, 0]);
        assert_eq!(r[3].bg, [1, 2, 3]);
    }

    #[test]
    fn cursor_position_and_erase() {
        let mut t = Terminal::new(6, 3);
        t.feed(b"aaaaaa\r\nbbbbbb\r\ncccccc");
        t.feed(b"\x1b[2;3HX\x1b[K");
        assert_eq!(t.screen.row_text(1), "bbX");
        t.screen.take_damage();
        t.feed(b"\x1b[2J");
        assert_eq!((0..3).map(|r| t.screen.row_text(r)).collect::<String>(), "");
        assert_eq!(t.screen.take_damage().rows, vec![0, 1, 2]);
    }

    #[test]
    fn unchanged_writes_are_not_damage() {
        let mut t = Terminal::new(4, 2);
        t.feed(b"ab");
        t.screen.take_damage();
        t.feed(b"\x1b[Hab");
        assert_eq!(t.screen.take_damage(), Damage::default());
    }
}
