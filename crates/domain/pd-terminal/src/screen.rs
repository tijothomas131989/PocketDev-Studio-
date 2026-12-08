//! The screen: two grids (primary and alternate), the scrollback ring, the
//! cursor, modes, and what changed since the renderer last looked.
//!
//! Coordinates:
//! - *grid rows* index the active grid (`0..lines`);
//! - *viewport rows* are what is on screen: with the view scrolled back by
//!   `display_offset` lines, the top rows show scrollback;
//! - *absolute lines* ([`Point::line`]) number every line the primary screen
//!   has ever shown, so a selection stays on its text while output scrolls.
//!   `absolute = pushed + viewport_row − display_offset`, where `pushed`
//!   counts the lines that have scrolled into the history.

use std::collections::VecDeque;

use crate::cell::{Cell, Flags, Pen, Row};
use crate::color::Color;
use crate::selection::{Point, Selection, SelectionKind};

/// Largest accepted size; larger requests are clamped so a hostile or broken
/// resize cannot allocate without bound.
pub const MAX_COLS: usize = 1000;
pub const MAX_LINES: usize = 500;
/// Scrollback lines kept by default.
pub const DEFAULT_SCROLLBACK: usize = 10_000;
/// Longest window title kept, in characters.
pub(crate) const MAX_TITLE_CHARS: usize = 256;
/// Bytes of replies (device status, attributes) kept for the host to send.
const MAX_RESPONSE_BYTES: usize = 4096;

/// How the cursor is drawn (DECSCUSR).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CursorShape {
    #[default]
    Block,
    Underline,
    Bar,
}

/// Which mouse events the program asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MouseMode {
    #[default]
    Off,
    /// Presses and releases (1000).
    Click,
    /// Plus motion while a button is held (1002).
    Drag,
    /// Plus all motion (1003).
    Motion,
}

/// Terminal modes set by the program.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // Each is an independent DEC/ANSI mode.
pub struct Modes {
    /// DECAWM: wrap at the right margin.
    pub autowrap: bool,
    /// DECOM: cursor addressing is relative to the scroll region.
    pub origin: bool,
    /// IRM: printing inserts instead of overwriting.
    pub insert: bool,
    /// DECTCEM.
    pub cursor_visible: bool,
    pub cursor_blink: bool,
    /// DECCKM: arrow keys send `ESC O x`.
    pub app_cursor: bool,
    /// DECKPAM.
    pub app_keypad: bool,
    /// 2004: pasted text is wrapped in `ESC [200~ … ESC [201~`.
    pub bracketed_paste: bool,
    /// LNM: line feed also returns the carriage; Enter sends CR LF.
    pub newline: bool,
    /// DECSCNM: the whole screen is drawn inverted.
    pub reverse_video: bool,
    pub mouse: MouseMode,
    /// 1006: mouse reports use the SGR encoding.
    pub sgr_mouse: bool,
    /// 1004: focus in/out reports.
    pub focus_events: bool,
    /// 2026: the program is mid-update; a renderer may hold the frame.
    pub sync_output: bool,
}

impl Default for Modes {
    fn default() -> Self {
        Self {
            autowrap: true,
            origin: false,
            insert: false,
            cursor_visible: true,
            cursor_blink: false,
            app_cursor: false,
            app_keypad: false,
            bracketed_paste: false,
            newline: false,
            reverse_video: false,
            mouse: MouseMode::Off,
            sgr_mouse: false,
            focus_events: false,
            sync_output: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Charset {
    #[default]
    Ascii,

    /// DEC special graphics (line drawing), selected by `ESC ( 0`.
    DecSpecial,
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Cursor {
    pub(crate) row: usize,
    pub(crate) col: usize,
    pub(crate) pen: Pen,
    /// The last column was written; the next character wraps first.
    pub(crate) pending_wrap: bool,
    pub(crate) charsets: [Charset; 2],
    /// 0 = G0 (SI), 1 = G1 (SO).
    pub(crate) active_charset: usize,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Saved {
    cursor: Cursor,
    origin: bool,
}

/// A match of [`Screen::find`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Found {
    /// The line in the history and screen, 0 being the oldest kept.
    pub line: usize,
    pub col: usize,
    /// Columns it covers.
    pub width: usize,
}

/// Where the cursor is drawn, in viewport coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CursorView {
    pub row: usize,
    pub col: usize,
    pub shape: CursorShape,
    pub blinking: bool,
    /// The cursor is on a double-width character (draw it two cells wide).
    pub wide: bool,
}

/// What a renderer must redraw, in viewport rows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Damage {
    /// Redraw everything; ignore the other fields.
    pub full: bool,
    /// The whole viewport moved up by this many rows (apply first).
    pub scrolled: usize,
    /// Rows to redraw after applying `scrolled`, ascending.
    pub rows: Vec<usize>,
}

impl Damage {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        !self.full && self.scrolled == 0 && self.rows.is_empty()
    }
}

/// The screen state. Fed by [`crate::Terminal`]; read by renderers.
#[derive(Debug, Clone)]
#[allow(clippy::struct_excessive_bools)] // Independent pieces of state.
pub struct Screen {
    pub(crate) cols: usize,
    pub(crate) lines: usize,
    primary: Vec<Row>,
    alternate: Vec<Row>,
    pub(crate) alt_active: bool,
    history: VecDeque<Row>,
    history_limit: usize,
    /// Lines ever moved into the history (see the module docs).
    pushed: u64,
    display_offset: usize,
    pub(crate) cursor: Cursor,
    saved_primary: Option<Saved>,
    saved_alternate: Option<Saved>,
    /// Scroll region, inclusive.
    pub(crate) top: usize,
    pub(crate) bottom: usize,
    pub(crate) modes: Modes,
    pub(crate) cursor_shape: CursorShape,
    /// The user's cursor (Terminal settings); a program's `CSI 0 SP q`
    /// returns to it.
    pub(crate) default_cursor_shape: CursorShape,
    tabs: Vec<bool>,
    pub(crate) title: String,
    pub(crate) title_changed: bool,
    pub(crate) bell: bool,
    responses: Vec<u8>,
    pub(crate) last_printed: Option<char>,
    selection: Option<Selection>,
    dirty: Vec<bool>,
    scrolled: usize,
    full: bool,
}

fn clamp_size(cols: usize, lines: usize) -> (usize, usize) {
    (cols.clamp(2, MAX_COLS), lines.clamp(1, MAX_LINES))
}

fn tab_stops(cols: usize) -> Vec<bool> {
    (0..cols).map(|c| c > 0 && c % 8 == 0).collect()
}

impl Screen {
    pub(crate) fn new(cols: usize, lines: usize, scrollback: usize) -> Self {
        let (cols, lines) = clamp_size(cols, lines);
        let blank = || vec![Row::blank(cols, Color::Default); lines];
        Self {
            cols,
            lines,
            primary: blank(),
            alternate: blank(),
            alt_active: false,
            history: VecDeque::new(),
            history_limit: scrollback,
            pushed: 0,
            display_offset: 0,
            cursor: Cursor::default(),
            saved_primary: None,
            saved_alternate: None,
            top: 0,
            bottom: lines - 1,
            modes: Modes::default(),
            cursor_shape: CursorShape::default(),
            default_cursor_shape: CursorShape::default(),
            tabs: tab_stops(cols),
            title: String::new(),
            title_changed: false,
            bell: false,
            responses: Vec::new(),
            last_printed: None,
            selection: None,
            dirty: vec![true; lines],
            scrolled: 0,
            full: true,
        }
    }

    // ---- Reading (renderers, the application layer) -----------------------

    #[must_use]
    pub fn cols(&self) -> usize {
        self.cols
    }

    #[must_use]
    pub fn lines(&self) -> usize {
        self.lines
    }

    #[must_use]
    pub fn modes(&self) -> Modes {
        self.modes
    }

    #[must_use]
    pub fn title(&self) -> &str {
        &self.title
    }

    /// True while a full-screen program uses the alternate screen.
    #[must_use]
    pub fn alternate_screen(&self) -> bool {
        self.alt_active
    }

    /// Lines in the scrollback.
    #[must_use]
    pub fn history_len(&self) -> usize {
        self.history.len()
    }

    /// How far the view is scrolled back into the history (0 = live).
    #[must_use]
    pub fn display_offset(&self) -> usize {
        self.display_offset
    }

    /// The row shown at viewport row `v` (`v < lines`). Scrollback rows may
    /// be shorter or longer than [`Self::cols`]; use [`Row::cell`] to read past
    /// the end.
    #[must_use]
    pub fn visible_row(&self, v: usize) -> &Row {
        let v = v.min(self.lines - 1);
        if v < self.display_offset {
            &self.history[self.history.len() - self.display_offset + v]
        } else {
            &self.grid()[v - self.display_offset]
        }
    }

    /// The text on screen, one line per viewport row (for tests and copying
    /// the whole screen).
    #[must_use]
    pub fn visible_text(&self) -> String {
        (0..self.lines)
            .map(|v| self.visible_row(v).text())
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Sets the user's cursor shape. A program that chose its own keeps it.
    pub fn set_default_cursor_shape(&mut self, shape: CursorShape) {
        if self.cursor_shape == self.default_cursor_shape {
            self.cursor_shape = shape;
            self.full = true;
        }
        self.default_cursor_shape = shape;
    }

    /// Keeps at most `lines` lines of scrollback from now on (older ones
    /// are dropped at once).
    pub fn set_scrollback(&mut self, lines: usize) {
        self.history_limit = lines;
        while self.history.len() > lines {
            self.history.pop_front();
        }
        self.display_offset = self.display_offset.min(self.history.len());
        self.full = true;
    }

    /// The cursor, if it is visible and inside the viewport.
    #[must_use]
    pub fn cursor_view(&self) -> Option<CursorView> {
        if !self.modes.cursor_visible {
            return None;
        }
        let row = self.cursor.row + self.display_offset;
        if row >= self.lines {
            return None;
        }
        Some(CursorView {
            row,
            col: self.cursor.col,
            shape: self.cursor_shape,
            blinking: self.modes.cursor_blink,
            wide: self.grid()[self.cursor.row].cell(self.cursor.col).is_wide(),
        })
    }

    /// The cursor in grid coordinates (row, column), visible or not.
    #[must_use]
    pub fn cursor_position(&self) -> (usize, usize) {
        (self.cursor.row, self.cursor.col)
    }

    /// Returns and clears what changed since the last call.
    pub fn take_damage(&mut self) -> Damage {
        let full = std::mem::take(&mut self.full);
        let scrolled = std::mem::take(&mut self.scrolled);
        let offset = self.display_offset;
        let rows = if full {
            Vec::new()
        } else {
            self.dirty
                .iter()
                .enumerate()
                .filter(|&(_, &d)| d)
                .map(|(r, _)| r + offset)
                .filter(|&v| v < self.lines)
                .collect()
        };
        self.dirty.fill(false);
        Damage {
            full,
            scrolled: if full { 0 } else { scrolled },
            rows,
        }
    }

    /// Replies the program asked for (cursor position, device attributes),
    /// to be written back to it. Bounded; cleared by the call.
    pub fn take_responses(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.responses)
    }

    /// True once after the title changed.
    pub fn take_title_change(&mut self) -> bool {
        std::mem::take(&mut self.title_changed)
    }

    /// True once after a bell.
    pub fn take_bell(&mut self) -> bool {
        std::mem::take(&mut self.bell)
    }

    // ---- Viewport -----------------------------------------------------------

    /// Scrolls the view: positive `delta` goes back into the history.
    pub fn scroll_display(&mut self, delta: isize) {
        if self.alt_active {
            return;
        }
        let max = self.history.len();
        let target = if delta >= 0 {
            self.display_offset.saturating_add(delta.unsigned_abs())
        } else {
            self.display_offset.saturating_sub(delta.unsigned_abs())
        }
        .min(max);
        if target != self.display_offset {
            self.display_offset = target;
            self.full = true;
        }
    }

    /// Returns the view to the live screen.
    pub fn scroll_to_bottom(&mut self) {
        if self.display_offset != 0 {
            self.display_offset = 0;
            self.full = true;
        }
    }

    // ---- Selection ----------------------------------------------------------

    fn absolute(&self, v: usize) -> u64 {
        self.pushed + v as u64 - self.display_offset as u64
    }

    fn row_at(&self, line: u64) -> Option<&Row> {
        let oldest = self.pushed - self.history.len() as u64;
        if line >= self.pushed {
            usize::try_from(line - self.pushed)
                .ok()
                .and_then(|r| self.grid().get(r))
        } else if line >= oldest {
            usize::try_from(line - oldest)
                .ok()
                .and_then(|i| self.history.get(i))
        } else {
            None
        }
    }

    /// Starts a selection at viewport row `v`, column `col`.
    pub fn start_selection(&mut self, v: usize, col: usize, kind: SelectionKind) {
        let point = Point {
            line: self.absolute(v.min(self.lines - 1)),
            col: col.min(self.cols - 1),
        };
        self.selection = Some(Selection::new(point, kind));
        self.full = true;
    }

    /// Moves the selection's moving end to viewport row `v`, column `col`.
    pub fn extend_selection(&mut self, v: usize, col: usize) {
        let point = Point {
            line: self.absolute(v.min(self.lines - 1)),
            col: col.min(self.cols - 1),
        };
        if let Some(s) = &mut self.selection {
            s.head = point;
            self.full = true;
        }
    }

    pub fn clear_selection(&mut self) {
        if self.selection.take().is_some() {
            self.full = true;
        }
    }

    #[must_use]
    pub fn has_selection(&self) -> bool {
        self.selection.is_some()
    }

    /// The selected columns of viewport row `v` (`start..end`), if any.
    #[must_use]
    pub fn selected_span(&self, v: usize) -> Option<(usize, usize)> {
        let s = self.selection.as_ref()?;
        let (start, end) = s.bounds(|line| self.row_at(line), self.cols);
        let line = self.absolute(v);
        if line < start.line || line > end.line {
            return None;
        }
        let from = if line == start.line { start.col } else { 0 };
        let to = if line == end.line {
            end.col + 1
        } else {
            self.cols
        };
        (from < to).then_some((from, to))
    }

    /// The selected text. Wrapped lines are joined; other lines end with `\n`.
    #[must_use]
    pub fn selection_text(&self) -> Option<String> {
        let s = self.selection.as_ref()?;
        let (start, end) = s.bounds(|line| self.row_at(line), self.cols);
        let mut out = String::new();
        let mut line = start.line;
        while line <= end.line {
            let Some(row) = self.row_at(line) else {
                line += 1;
                continue;
            };
            let from = if line == start.line { start.col } else { 0 };
            let to = if line == end.line {
                end.col + 1
            } else {
                row.cells.len()
            };
            out.push_str(&row.text_range(from, to));
            if line != end.line && !row.wrapped {
                out.push('\n');
            }
            line += 1;
        }
        Some(out)
    }

    // ---- The whole buffer (U4: copy all, search) ------------------------------

    /// Every line, the history then the screen, as text: wrapped lines are
    /// joined, trailing blank lines dropped. The main screen's history is
    /// included even while a full-screen program shows the alternate one.
    #[must_use]
    pub fn all_text(&self) -> String {
        let mut out = String::new();
        let rows = self.history.iter().chain(self.grid().iter());
        for row in rows {
            out.push_str(&row.text());
            if !row.wrapped {
                out.push('\n');
            }
        }
        let trimmed = out.trim_end_matches(['\n', ' ']).len();
        out.truncate(trimmed);
        out
    }

    /// Lines in [`Self::all_text`] before trimming: the history and the
    /// screen's rows.
    #[must_use]
    pub fn line_count(&self) -> usize {
        self.history.len() + self.lines
    }

    /// Where `query` appears (ignoring case), oldest first: each match's
    /// line in the history and screen (0 = the oldest kept line), its
    /// first column, and its width in columns. A match does not cross rows.
    #[must_use]
    pub fn find(&self, query: &str) -> Vec<Found> {
        let needle: Vec<char> = query.chars().flat_map(char::to_lowercase).collect();
        if needle.is_empty() {
            return Vec::new();
        }
        let mut found = Vec::new();
        for (index, row) in self.history.iter().chain(self.grid().iter()).enumerate() {
            // The row's characters, each with its column.
            let chars: Vec<(usize, char)> = row
                .cells
                .iter()
                .enumerate()
                .filter(|(_, c)| !c.is_spacer())
                .flat_map(|(col, c)| c.ch.to_lowercase().map(move |l| (col, l)))
                .collect();
            if chars.len() < needle.len() {
                continue;
            }
            for start in 0..=chars.len() - needle.len() {
                if chars[start..start + needle.len()]
                    .iter()
                    .map(|(_, c)| *c)
                    .eq(needle.iter().copied())
                {
                    let col = chars[start].0;
                    let last = chars[start + needle.len() - 1].0;
                    let width = if row.cells.get(last).is_some_and(Cell::is_wide) {
                        last + 2 - col
                    } else {
                        last + 1 - col
                    };
                    found.push(Found {
                        line: index,
                        col,
                        width,
                    });
                }
            }
        }
        found
    }

    /// Scrolls `found` into view and selects it (the selection is how the
    /// renderer highlights it). Returns `false` if it is no longer kept.
    pub fn reveal(&mut self, found: Found) -> bool {
        if found.line >= self.line_count() {
            return false;
        }
        let history = self.history.len();
        // Lines from the bottom of the screen to the match.
        if found.line < history {
            // Into the history: put the match on the top row.
            let offset = history - found.line;
            let delta = isize::try_from(offset).unwrap_or(isize::MAX)
                - isize::try_from(self.display_offset).unwrap_or(isize::MAX);
            self.scroll_display(delta);
        } else {
            self.scroll_to_bottom();
        }
        let v = found.line + self.display_offset - history;
        if v >= self.lines {
            return false;
        }
        self.start_selection(v, found.col, SelectionKind::Simple);
        self.extend_selection(v, found.col + found.width.max(1) - 1);
        true
    }

    // ---- Writing (used by the parser) ---------------------------------------

    pub(crate) fn grid(&self) -> &[Row] {
        if self.alt_active {
            &self.alternate
        } else {
            &self.primary
        }
    }

    fn grid_mut(&mut self) -> &mut Vec<Row> {
        if self.alt_active {
            &mut self.alternate
        } else {
            &mut self.primary
        }
    }

    pub(crate) fn blank(&self) -> Cell {
        Cell::blank(self.cursor.pen.bg)
    }

    fn blank_row(&self) -> Row {
        Row::blank(self.cols, self.cursor.pen.bg)
    }

    /// Marks a grid row changed. A selection over changed text is dropped,
    /// because it would no longer show what the user selected.
    pub(crate) fn touch(&mut self, r: usize) {
        self.dirty[r] = true;
        if let Some(s) = &self.selection {
            let line = self.pushed + r as u64;
            let (a, b) = s.line_range();
            if (a..=b).contains(&line) {
                self.selection = None;
                self.full = true;
            }
        }
    }

    fn touch_range(&mut self, from: usize, to_inclusive: usize) {
        for r in from..=to_inclusive.min(self.lines - 1) {
            self.touch(r);
        }
    }

    pub(crate) fn respond(&mut self, bytes: &[u8]) {
        if self.responses.len() + bytes.len() <= MAX_RESPONSE_BYTES {
            self.responses.extend_from_slice(bytes);
        }
    }

    fn push_history(&mut self, row: Row) {
        self.pushed += 1;
        if self.history_limit == 0 {
            return;
        }
        if self.history.len() == self.history_limit {
            self.history.pop_front();
            if self.display_offset == self.history_limit {
                // The view is pinned to the oldest line, which just went.
                self.full = true;
            }
        }
        self.history.push_back(row);
        if self.display_offset > 0 {
            self.display_offset = (self.display_offset + 1).min(self.history.len());
        }
    }

    /// Scrolls rows `top..=bottom` up by `n`; blank rows enter at the bottom.
    pub(crate) fn scroll_up_in(&mut self, top: usize, bottom: usize, n: usize) {
        if top > bottom || bottom >= self.lines {
            return;
        }
        let n = n.min(bottom - top + 1);
        if n == 0 {
            return;
        }
        let whole = top == 0 && bottom == self.lines - 1;
        let blank = self.blank_row();
        let moved: Vec<Row> = {
            let grid = self.grid_mut();
            let out: Vec<Row> = grid.drain(top..top + n).collect();
            for i in 0..n {
                grid.insert(bottom + 1 - n + i, blank.clone());
            }
            out
        };
        if whole {
            if !self.alt_active {
                for row in moved {
                    self.push_history(row);
                }
            }
            self.dirty.drain(0..n);
            self.dirty.extend(std::iter::repeat_n(false, n));
            if self.display_offset == 0 {
                self.scrolled += n;
            }
            self.touch_range(self.lines - n, self.lines - 1);
        } else {
            self.touch_range(top, bottom);
        }
    }

    /// Scrolls rows `top..=bottom` down by `n`; blank rows enter at the top.
    pub(crate) fn scroll_down_in(&mut self, top: usize, bottom: usize, n: usize) {
        if top > bottom || bottom >= self.lines {
            return;
        }
        let n = n.min(bottom - top + 1);
        let blank = self.blank_row();
        let grid = self.grid_mut();
        grid.drain(bottom + 1 - n..=bottom);
        for _ in 0..n {
            grid.insert(top, blank.clone());
        }
        self.touch_range(top, bottom);
    }

    /// LF / IND: move down, scrolling at the bottom of the region.
    pub(crate) fn index(&mut self) {
        if self.cursor.row == self.bottom {
            self.scroll_up_in(self.top, self.bottom, 1);
        } else if self.cursor.row + 1 < self.lines {
            self.cursor.row += 1;
        }
    }

    /// RI: move up, scrolling at the top of the region.
    pub(crate) fn reverse_index(&mut self) {
        if self.cursor.row == self.top {
            self.scroll_down_in(self.top, self.bottom, 1);
        } else if self.cursor.row > 0 {
            self.cursor.row -= 1;
        }
    }

    pub(crate) fn print(&mut self, c: char) {
        let c = match self.cursor.charsets[self.cursor.active_charset] {
            Charset::Ascii => c,
            Charset::DecSpecial => dec_special(c),
        };
        let width = unicode_width::UnicodeWidthChar::width(c).unwrap_or(0);
        if width == 0 {
            // Combining marks and zero-width joiners are not stored yet;
            // the base character stays as it is.
            return;
        }
        if self.cursor.pending_wrap && self.modes.autowrap {
            let r = self.cursor.row;
            self.grid_mut()[r].wrapped = true;
            self.cursor.col = 0;
            self.cursor.pending_wrap = false;
            self.index();
        }
        if width == 2 && self.cursor.col + 1 >= self.cols {
            if !self.modes.autowrap {
                return;
            }
            // A wide character does not fit in the last column: leave it
            // blank and wrap first, as xterm does.
            let (r, c0) = (self.cursor.row, self.cursor.col);
            let blank = self.blank();
            let row = &mut self.grid_mut()[r];
            row.erase(c0, c0 + 1, blank);
            row.wrapped = true;
            self.touch(r);
            self.cursor.col = 0;
            self.index();
        }
        let (r, col) = (self.cursor.row, self.cursor.col);
        let pen = self.cursor.pen;
        let insert = self.modes.insert;
        let blank = self.blank();
        let row = &mut self.grid_mut()[r];
        if insert {
            row.insert_blanks(col, width, blank);
        }
        row.clear_wide(col);
        let mut flags = pen.flags;
        flags.remove(Flags::WIDE.union(Flags::WIDE_SPACER));
        if width == 2 {
            row.clear_wide(col + 1);
            flags.insert(Flags::WIDE);
            row.cells[col + 1] = Cell {
                ch: ' ',
                fg: pen.fg,
                bg: pen.bg,
                flags: Flags::WIDE_SPACER,
            };
        }
        row.cells[col] = Cell {
            ch: c,
            fg: pen.fg,
            bg: pen.bg,
            flags,
        };
        self.touch(r);
        self.last_printed = Some(c);
        let next = col + width;
        if next >= self.cols {
            self.cursor.col = self.cols - 1;
            self.cursor.pending_wrap = self.modes.autowrap;
        } else {
            self.cursor.col = next;
        }
    }

    pub(crate) fn set_cursor(&mut self, row: usize, col: usize) {
        let (min_row, max_row) = if self.modes.origin {
            (self.top, self.bottom)
        } else {
            (0, self.lines - 1)
        };
        let base = if self.modes.origin { self.top } else { 0 };
        self.cursor.row = (base + row).clamp(min_row, max_row);
        self.cursor.col = col.min(self.cols - 1);
        self.cursor.pending_wrap = false;
    }

    /// The cursor row as the program addresses it (origin mode aware).
    pub(crate) fn addressed_row(&self) -> usize {
        if self.modes.origin {
            self.cursor.row.saturating_sub(self.top)
        } else {
            self.cursor.row
        }
    }

    pub(crate) fn move_up(&mut self, n: usize) {
        let limit = if self.cursor.row >= self.top {
            self.top
        } else {
            0
        };
        self.cursor.row = self.cursor.row.saturating_sub(n).max(limit);
        self.cursor.pending_wrap = false;
    }

    pub(crate) fn move_down(&mut self, n: usize) {
        let limit = if self.cursor.row <= self.bottom {
            self.bottom
        } else {
            self.lines - 1
        };
        self.cursor.row = (self.cursor.row + n).min(limit);
        self.cursor.pending_wrap = false;
    }

    pub(crate) fn move_col(&mut self, col: usize) {
        self.cursor.col = col.min(self.cols - 1);
        self.cursor.pending_wrap = false;
    }

    pub(crate) fn tab(&mut self, n: usize) {
        for _ in 0..n {
            let next = (self.cursor.col + 1..self.cols).find(|&c| self.tabs[c]);
            self.cursor.col = next.unwrap_or(self.cols - 1);
        }
        self.cursor.pending_wrap = false;
    }

    pub(crate) fn back_tab(&mut self, n: usize) {
        for _ in 0..n {
            let prev = (0..self.cursor.col).rev().find(|&c| self.tabs[c]);
            self.cursor.col = prev.unwrap_or(0);
        }
        self.cursor.pending_wrap = false;
    }

    pub(crate) fn set_tab(&mut self) {
        self.tabs[self.cursor.col] = true;
    }

    pub(crate) fn clear_tab(&mut self, all: bool) {
        if all {
            self.tabs.fill(false);
        } else {
            self.tabs[self.cursor.col] = false;
        }
    }

    /// EL: 0 = cursor to end, 1 = start to cursor, 2 = whole line.
    pub(crate) fn erase_line(&mut self, mode: u16) {
        let (r, c) = (self.cursor.row, self.cursor.col);
        let (from, to) = match mode {
            0 => (c, self.cols),
            1 => (0, c + 1),
            2 => (0, self.cols),
            _ => return,
        };
        let blank = self.blank();
        self.grid_mut()[r].erase(from, to, blank);
        if mode != 1 {
            self.grid_mut()[r].wrapped = false;
        }
        self.touch(r);
    }

    /// ED: 0 = cursor to end, 1 = start to cursor, 2 = screen, 3 = history.
    pub(crate) fn erase_display(&mut self, mode: u16) {
        let (r, c) = (self.cursor.row, self.cursor.col);
        let blank = self.blank();
        match mode {
            0 => {
                self.erase_line(0);
                for row in r + 1..self.lines {
                    self.grid_mut()[row] = Row::blank(self.cols, blank.bg);
                    self.touch(row);
                }
            }
            1 => {
                for row in 0..r {
                    self.grid_mut()[row] = Row::blank(self.cols, blank.bg);
                    self.touch(row);
                }
                self.grid_mut()[r].erase(0, c + 1, blank);
                self.touch(r);
            }
            2 => {
                for row in 0..self.lines {
                    self.grid_mut()[row] = Row::blank(self.cols, blank.bg);
                    self.touch(row);
                }
            }
            3 => {
                self.history.clear();
                self.display_offset = 0;
                self.selection = None;
                self.full = true;
            }
            _ => {}
        }
    }

    /// ECH: blank `n` cells from the cursor.
    pub(crate) fn erase_chars(&mut self, n: usize) {
        let (r, c) = (self.cursor.row, self.cursor.col);
        let blank = self.blank();
        self.grid_mut()[r].erase(c, c + n, blank);
        self.touch(r);
    }

    pub(crate) fn insert_chars(&mut self, n: usize) {
        let (r, c) = (self.cursor.row, self.cursor.col);
        let blank = self.blank();
        self.grid_mut()[r].insert_blanks(c, n, blank);
        self.touch(r);
    }

    pub(crate) fn delete_chars(&mut self, n: usize) {
        let (r, c) = (self.cursor.row, self.cursor.col);
        let blank = self.blank();
        self.grid_mut()[r].delete(c, n, blank);
        self.touch(r);
    }

    /// IL: only inside the scroll region.
    pub(crate) fn insert_lines(&mut self, n: usize) {
        let r = self.cursor.row;
        if (self.top..=self.bottom).contains(&r) {
            self.scroll_down_in(r, self.bottom, n);
            self.cursor.col = 0;
            self.cursor.pending_wrap = false;
        }
    }

    /// DL: only inside the scroll region.
    pub(crate) fn delete_lines(&mut self, n: usize) {
        let r = self.cursor.row;
        if (self.top..=self.bottom).contains(&r) {
            // Never into the history, even when the region is the screen.
            let blank = self.blank_row();
            let n = n.min(self.bottom - r + 1);
            let bottom = self.bottom;
            let grid = self.grid_mut();
            grid.drain(r..r + n);
            for _ in 0..n {
                grid.insert(bottom + 1 - n, blank.clone());
            }
            self.touch_range(r, bottom);
            self.cursor.col = 0;
            self.cursor.pending_wrap = false;
        }
    }

    /// DECSTBM. Invalid regions are ignored; the cursor goes home.
    pub(crate) fn set_scroll_region(&mut self, top: usize, bottom: usize) {
        let bottom = bottom.min(self.lines - 1);
        if top < bottom {
            self.top = top;
            self.bottom = bottom;
            self.set_cursor(0, 0);
        }
    }

    pub(crate) fn save_cursor(&mut self) {
        let saved = Saved {
            cursor: self.cursor,
            origin: self.modes.origin,
        };
        if self.alt_active {
            self.saved_alternate = Some(saved);
        } else {
            self.saved_primary = Some(saved);
        }
    }

    pub(crate) fn restore_cursor(&mut self) {
        let saved = if self.alt_active {
            self.saved_alternate
        } else {
            self.saved_primary
        };
        if let Some(s) = saved {
            self.cursor = s.cursor;
            self.modes.origin = s.origin;
            self.cursor.row = self.cursor.row.min(self.lines - 1);
            self.cursor.col = self.cursor.col.min(self.cols - 1);
        } else {
            self.cursor.row = 0;
            self.cursor.col = 0;
            self.cursor.pending_wrap = false;
            self.modes.origin = false;
        }
    }

    /// Switches to (`true`) or from the alternate screen. `clear` erases it on
    /// entry (1047, 1049).
    pub(crate) fn set_alternate(&mut self, on: bool, clear: bool) {
        if on == self.alt_active {
            return;
        }
        self.alt_active = on;
        if on {
            self.display_offset = 0;
            if clear {
                let blank = self.blank_row();
                self.alternate.fill(blank);
            }
        }
        self.selection = None;
        self.full = true;
    }

    pub(crate) fn set_reverse_video(&mut self, on: bool) {
        if self.modes.reverse_video != on {
            self.modes.reverse_video = on;
            self.full = true;
        }
    }

    /// DECALN: fill the screen with `E` (alignment test).
    pub(crate) fn alignment_test(&mut self) {
        let cell = Cell {
            ch: 'E',
            ..Cell::default()
        };
        for r in 0..self.lines {
            self.grid_mut()[r].cells.fill(cell);
            self.touch(r);
        }
        self.top = 0;
        self.bottom = self.lines - 1;
        self.set_cursor(0, 0);
    }

    /// DECSTR: soft reset (modes and pen; the screen is kept).
    pub(crate) fn soft_reset(&mut self) {
        self.modes = Modes {
            mouse: self.modes.mouse,
            sgr_mouse: self.modes.sgr_mouse,
            bracketed_paste: self.modes.bracketed_paste,
            reverse_video: self.modes.reverse_video,
            ..Modes::default()
        };
        self.cursor.pen = Pen::default();
        self.cursor.charsets = [Charset::Ascii; 2];
        self.cursor.active_charset = 0;
        self.cursor.pending_wrap = false;
        self.top = 0;
        self.bottom = self.lines - 1;
        self.saved_primary = None;
        self.saved_alternate = None;
    }

    /// RIS: everything back to the start, history included.
    pub(crate) fn full_reset(&mut self) {
        let limit = self.history_limit;
        let pushed = self.pushed;
        *self = Self::new(self.cols, self.lines, limit);
        // Keep absolute line numbers increasing.
        self.pushed = pushed;
    }

    pub(crate) fn set_title(&mut self, title: String) {
        if self.title != title {
            self.title = title;
            self.title_changed = true;
        }
    }

    /// Changes the size. A new width re-wraps the main screen and its
    /// history; a new height alone moves the top rows into the history
    /// (shrinking) or pulls them back (growing). The alternate screen is
    /// cut or padded: its programs redraw it.
    pub fn resize(&mut self, cols: usize, lines: usize) {
        let (cols, lines) = clamp_size(cols, lines);
        if cols == self.cols && lines == self.lines {
            return;
        }
        let bg = Color::Default;
        let reflowed = cols != self.cols;
        // The text flows to the new width, so nothing is cut off and
        // turning the phone back restores it.
        let pending = reflowed && self.reflow_primary(cols, lines);
        for row in self.primary.iter_mut().chain(self.alternate.iter_mut()) {
            row.resize(cols, bg);
        }
        self.cols = cols;

        // Primary screen.
        let mut cursor_shift: isize = 0;
        if reflowed {
            // Done by the reflow.
        } else if lines < self.lines {
            let mut excess = self.lines - lines;
            let cursor_row = if self.alt_active {
                self.saved_primary.map_or(0, |s| s.cursor.row)
            } else {
                self.cursor.row
            };
            // Drop empty rows below the cursor first.
            while excess > 0
                && self.primary.len() > cursor_row + 1
                && self.primary.last().is_some_and(|r| r.text().is_empty())
            {
                self.primary.pop();
                excess -= 1;
            }
            for _ in 0..excess {
                let row = self.primary.remove(0);
                self.push_history(row);
                cursor_shift -= 1;
            }
            self.primary.truncate(lines);
        } else {
            let mut missing = lines - self.lines;
            while missing > 0 && !self.alt_active {
                let Some(row) = self.history.pop_back() else {
                    break;
                };
                let mut row = row;
                row.resize(cols, bg);
                self.primary.insert(0, row);
                self.pushed -= 1;
                cursor_shift += 1;
                missing -= 1;
            }
            self.primary.resize(lines, Row::blank(cols, bg));
        }
        self.alternate.resize(lines, Row::blank(cols, bg));
        self.alternate.truncate(lines);

        let shift =
            |row: usize| -> usize { row.saturating_add_signed(cursor_shift).min(lines - 1) };
        if self.alt_active {
            if let Some(s) = &mut self.saved_primary {
                s.cursor.row = shift(s.cursor.row);
            }
        } else {
            self.cursor.row = shift(self.cursor.row);
        }
        self.lines = lines;
        self.cursor.row = self.cursor.row.min(lines - 1);
        self.cursor.col = self.cursor.col.min(cols - 1);
        self.cursor.pending_wrap = pending;
        for s in [&mut self.saved_primary, &mut self.saved_alternate]
            .into_iter()
            .flatten()
        {
            s.cursor.row = s.cursor.row.min(lines - 1);
            s.cursor.col = s.cursor.col.min(cols - 1);
        }
        self.top = 0;
        self.bottom = lines - 1;
        self.tabs = tab_stops(cols);
        self.display_offset = self.display_offset.min(self.history.len());
        self.selection = None;
        self.dirty = vec![true; lines];
        self.full = true;
    }
}

/// DEC special graphics: the line-drawing set used by `ESC ( 0`.
fn dec_special(c: char) -> char {
    match c {
        '`' => '◆',
        'a' => '▒',
        'f' => '°',
        'g' => '±',
        'j' => '┘',
        'k' => '┐',
        'l' => '┌',
        'm' => '└',
        'n' => '┼',
        'o' => '⎺',
        'p' => '⎻',
        'q' => '─',
        'r' => '⎼',
        's' => '⎽',
        't' => '├',
        'u' => '┤',
        'v' => '┴',
        'w' => '┬',
        'x' => '│',
        'y' => '≤',
        'z' => '≥',
        '{' => 'π',
        '|' => '≠',
        '}' => '£',
        '~' => '·',
        other => other,
    }
}

impl Screen {
    /// Re-wraps the main screen's lines, history included, at `cols`, and
    /// fits the result into `lines` rows with the cursor's line on screen.
    fn reflow_primary(&mut self, cols: usize, lines: usize) -> bool {
        let blank = Cell::blank(Color::Default);
        let saved = self.alt_active;
        let cursor = if saved {
            self.saved_primary.map_or((0, 0), |s| {
                (
                    s.cursor.row,
                    s.cursor.col + usize::from(s.cursor.pending_wrap),
                )
            })
        } else {
            (
                self.cursor.row,
                self.cursor.col + usize::from(self.cursor.pending_wrap),
            )
        };
        let old_history = self.history.len();
        let last = self
            .primary
            .iter()
            .rposition(|r| r.cells.iter().any(|c| *c != blank))
            .map_or(cursor.0, |l| l.max(cursor.0));
        let rows: Vec<Row> = self
            .history
            .drain(..)
            .chain(self.primary.drain(..).take(last + 1))
            .collect();
        let cursor_row = old_history + cursor.0;

        let mut out: Vec<Row> = Vec::new();
        let mut at = (0, 0, false);
        let mut line: Vec<Cell> = Vec::new();
        let mut mark: Option<usize> = None;
        let count = rows.len();
        let mut after_wrap = false;
        for (i, row) in rows.into_iter().enumerate() {
            // A wide character that did not fit left a blank before it.
            if after_wrap
                && row.cells.first().is_some_and(Cell::is_wide)
                && line.last() == Some(&blank)
            {
                line.pop();
            }
            if i == cursor_row {
                mark = Some(line.len() + cursor.1);
            }
            let wrapped = row.wrapped && i + 1 < count;
            after_wrap = wrapped;
            line.extend(row.cells);
            if !wrapped
                && let Some(p) = rewrap(&mut out, std::mem::take(&mut line), cols, mark.take())
            {
                at = p;
            }
        }

        let start = out.len().saturating_sub(lines).min(at.0);
        let screen: Vec<Row> = out.split_off(start);
        let kept = if self.history_limit == 0 {
            0
        } else {
            out.len().min(self.history_limit)
        };
        let dropped = out.len() - kept;
        self.history = out.into_iter().skip(dropped).collect();
        self.pushed = (self.pushed + start as u64).saturating_sub(old_history as u64);
        self.primary = screen;
        self.primary.truncate(lines);
        self.primary.resize(lines, Row::blank(cols, Color::Default));
        let row = at.0 - start;
        let col = at.1.min(cols - 1);
        if saved {
            if let Some(s) = &mut self.saved_primary {
                s.cursor.row = row;
                s.cursor.col = col;
                s.cursor.pending_wrap = at.2;
            }
            false
        } else {
            self.cursor.row = row;
            self.cursor.col = col;
            at.2
        }
    }
}

/// Wraps one logical line into rows of `cols` cells, appended to `out`.
/// `mark` is the cursor's cell in the line; its new (row, column) in `out`
/// is returned, with whether it sits after a full row (pending wrap).
/// Trailing blank cells are dropped (up to the cursor), and a
/// wide character never splits across rows.
fn rewrap(
    out: &mut Vec<Row>,
    mut line: Vec<Cell>,
    cols: usize,
    mark: Option<usize>,
) -> Option<(usize, usize, bool)> {
    let blank = Cell::blank(Color::Default);
    let mut len = line.len();
    while len > 0 && line[len - 1] == blank {
        len -= 1;
    }
    if let Some(m) = mark {
        len = len.max(m);
    }
    line.resize(len, blank);
    let mut found = None;
    let mut row: Vec<Cell> = Vec::with_capacity(cols);
    let mut i = 0;
    while i < line.len() {
        let cell = line[i];
        let width = if cell.is_wide() { 2 } else { 1 };
        if row.len() + width > cols {
            row.resize(cols, blank);
            out.push(Row {
                cells: std::mem::replace(&mut row, Vec::with_capacity(cols)),
                wrapped: true,
            });
        }
        if mark == Some(i) {
            found = Some((out.len(), row.len(), false));
        }
        row.push(cell);
        if width == 2 {
            let spacer = line.get(i + 1).copied().filter(Cell::is_spacer);
            row.push(spacer.unwrap_or(blank));
            i += usize::from(spacer.is_some());
        }
        i += 1;
    }
    if mark.is_some() && found.is_none() {
        found = Some(if row.len() >= cols {
            (out.len(), cols - 1, true)
        } else {
            (out.len(), row.len(), false)
        });
    }
    row.resize(cols, blank);
    out.push(Row {
        cells: row,
        wrapped: false,
    });
    found
}

#[cfg(test)]
mod tests {
    #[test]
    fn dec_special_maps_line_drawing() {
        assert_eq!(super::dec_special('q'), '─');
        assert_eq!(super::dec_special('x'), '│');
        assert_eq!(super::dec_special('A'), 'A');
    }
}
