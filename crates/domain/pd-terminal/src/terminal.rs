//! The parser glue: `vte` turns bytes into actions, and this module applies
//! them to the [`Screen`].
//!
//! Supported: C0 controls; cursor movement and addressing (CUU…CUP, HVP,
//! VPA, HPA, CNL/CPL); erase (ED, EL, ECH); insert/delete (ICH, DCH, IL, DL);
//! scrolling (SU, SD, IND, RI, NEL, DECSTBM); tabs (HT, HTS, TBC, CHT, CBT);
//! SGR (bold, dim, italic, underline, blink, inverse, hidden, strike; 16,
//! 256 and true colour, in `;` and `:` forms); REP; DECSC/DECRC and SCOSC/
//! SCORC; DEC modes 1, 5, 6, 7, 12, 25, 47, 1000, 1002, 1003, 1004, 1006,
//! 1047, 1048, 1049, 2004, 2026; ANSI modes 4 (IRM) and 20 (LNM); DECSCUSR;
//! DSR 5/6, DA1, DA2 replies; DECALN; DECSTR; RIS; the DEC line-drawing set;
//! OSC 0/2 (title).
//!
//! Deliberately not supported: OSC 52 (a program reading or writing the
//! clipboard), title reporting (CSI 21 t) and other window reports, because
//! a program could use them to read data or inject input. DCS strings are
//! ignored.

use crate::cell::{Flags, Pen};
use crate::color::Color;
use crate::screen::{Charset, CursorShape, DEFAULT_SCROLLBACK, MAX_TITLE_CHARS, MouseMode, Screen};

/// A terminal: the parser and the screen it writes to.
pub struct Terminal {
    parser: vte::Parser,
    screen: Screen,
}

impl std::fmt::Debug for Terminal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Terminal")
            .field("screen", &self.screen)
            .finish_non_exhaustive()
    }
}

impl Terminal {
    /// A terminal of `cols` × `lines` with the default scrollback.
    #[must_use]
    pub fn new(cols: usize, lines: usize) -> Self {
        Self::with_scrollback(cols, lines, DEFAULT_SCROLLBACK)
    }

    #[must_use]
    pub fn with_scrollback(cols: usize, lines: usize, scrollback: usize) -> Self {
        Self {
            parser: vte::Parser::new(),
            screen: Screen::new(cols, lines, scrollback),
        }
    }

    /// Applies output from the program.
    pub fn feed(&mut self, bytes: &[u8]) {
        self.parser.advance(&mut Performer(&mut self.screen), bytes);
    }

    /// Clears the screen and its history, as `clear` does: the program is
    /// not told, and its next output starts at the top.
    pub fn clear_all(&mut self) {
        self.feed(b"\x1b[3J\x1b[2J\x1b[H");
    }

    #[must_use]
    pub fn screen(&self) -> &Screen {
        &self.screen
    }

    pub fn screen_mut(&mut self) -> &mut Screen {
        &mut self.screen
    }
}

struct Performer<'a>(&'a mut Screen);

/// The `i`th parameter, with 0 and missing both meaning `default`.
fn arg(params: &vte::Params, i: usize, default: u16) -> u16 {
    params
        .iter()
        .nth(i)
        .and_then(|p| p.first().copied())
        .filter(|&v| v != 0)
        .unwrap_or(default)
}

/// Like [`arg`], but 0 is kept (for selectors such as ED's mode).
fn raw(params: &vte::Params, i: usize) -> u16 {
    params
        .iter()
        .nth(i)
        .and_then(|p| p.first().copied())
        .unwrap_or(0)
}

fn count(params: &vte::Params) -> usize {
    usize::from(arg(params, 0, 1))
}

fn byte(v: u16) -> u8 {
    u8::try_from(v.min(255)).unwrap_or(u8::MAX)
}

/// Reads an extended colour (`5;n` or `2;r;g;b`) from `rest`.
fn extended_color(rest: &[u16]) -> Option<(Color, usize)> {
    match rest {
        [5, n, ..] => Some((Color::Indexed(byte(*n)), 2)),
        [2, r, g, b, ..] => Some((Color::Rgb(byte(*r), byte(*g), byte(*b)), 4)),
        _ => None,
    }
}

fn sgr(pen: &mut Pen, params: &vte::Params) {
    let groups: Vec<&[u16]> = params.iter().collect();
    if groups.is_empty() {
        *pen = Pen::default();
        return;
    }
    let mut i = 0;
    while i < groups.len() {
        let group = groups[i];
        let code = group.first().copied().unwrap_or(0);
        i += 1;
        match code {
            0 => *pen = Pen::default(),
            1 => pen.flags.insert(Flags::BOLD),
            2 => pen.flags.insert(Flags::DIM),
            3 => pen.flags.insert(Flags::ITALIC),
            4 => {
                // `4:0` turns underline off; `4:n` picks a style.
                let on = group.get(1).is_none_or(|&style| style != 0);
                pen.flags.set(Flags::UNDERLINE, on);
            }
            5 | 6 => pen.flags.insert(Flags::BLINK),
            7 => pen.flags.insert(Flags::INVERSE),
            8 => pen.flags.insert(Flags::HIDDEN),
            9 => pen.flags.insert(Flags::STRIKE),
            21 => pen.flags.insert(Flags::UNDERLINE),
            22 => pen.flags.remove(Flags::BOLD.union(Flags::DIM)),
            23 => pen.flags.remove(Flags::ITALIC),
            24 => pen.flags.remove(Flags::UNDERLINE),
            25 => pen.flags.remove(Flags::BLINK),
            27 => pen.flags.remove(Flags::INVERSE),
            28 => pen.flags.remove(Flags::HIDDEN),
            29 => pen.flags.remove(Flags::STRIKE),
            30..=37 => pen.fg = Color::Indexed(byte(code - 30)),
            39 => pen.fg = Color::Default,
            40..=47 => pen.bg = Color::Indexed(byte(code - 40)),
            49 => pen.bg = Color::Default,
            90..=97 => pen.fg = Color::Indexed(byte(code - 90 + 8)),
            100..=107 => pen.bg = Color::Indexed(byte(code - 100 + 8)),
            38 | 48 => {
                let parsed = if group.len() > 1 {
                    // Colon form: `38:2::r:g:b` or `38:2:r:g:b` or `38:5:n`.
                    match &group[1..] {
                        [2, _, r, g, b, ..] if group.len() >= 6 => {
                            Some(Color::Rgb(byte(*r), byte(*g), byte(*b)))
                        }
                        rest => extended_color(rest).map(|(c, _)| c),
                    }
                } else {
                    // Semicolon form: the colour is in the following groups.
                    let rest: Vec<u16> = groups[i..]
                        .iter()
                        .take(4)
                        .map(|g| g.first().copied().unwrap_or(0))
                        .collect();
                    extended_color(&rest).map(|(c, used)| {
                        i += used;
                        c
                    })
                };
                if let Some(c) = parsed {
                    if code == 38 {
                        pen.fg = c;
                    } else {
                        pen.bg = c;
                    }
                }
            }
            _ => {}
        }
    }
}

fn set_mode(s: &mut Screen, params: &vte::Params, private: bool, on: bool) {
    for p in params {
        let mode = p.first().copied().unwrap_or(0);
        if !private {
            match mode {
                4 => s.modes.insert = on,
                20 => s.modes.newline = on,
                _ => {}
            }
            continue;
        }
        match mode {
            1 => s.modes.app_cursor = on,
            5 => s.set_reverse_video(on),
            6 => {
                s.modes.origin = on;
                s.set_cursor(0, 0);
            }
            7 => s.modes.autowrap = on,
            12 => s.modes.cursor_blink = on,
            25 => s.modes.cursor_visible = on,
            47 => s.set_alternate(on, false),
            1047 => s.set_alternate(on, on),
            1048 => {
                if on {
                    s.save_cursor();
                } else {
                    s.restore_cursor();
                }
            }
            1049 => {
                if on {
                    s.save_cursor();
                    s.set_alternate(true, true);
                } else {
                    s.set_alternate(false, false);
                    s.restore_cursor();
                }
            }
            1000 => s.modes.mouse = if on { MouseMode::Click } else { MouseMode::Off },
            1002 => s.modes.mouse = if on { MouseMode::Drag } else { MouseMode::Off },
            1003 => {
                s.modes.mouse = if on {
                    MouseMode::Motion
                } else {
                    MouseMode::Off
                }
            }
            1004 => s.modes.focus_events = on,
            1006 => s.modes.sgr_mouse = on,
            2004 => s.modes.bracketed_paste = on,
            2026 => s.modes.sync_output = on,
            _ => {}
        }
    }
}

fn report(s: &mut Screen, params: &vte::Params, private: bool) {
    match (raw(params, 0), private) {
        (5, false) => s.respond(b"\x1b[0n"),
        (6, false) => {
            let reply = format!("\x1b[{};{}R", s.addressed_row() + 1, s.cursor.col + 1);
            s.respond(reply.as_bytes());
        }
        _ => {}
    }
}

impl vte::Perform for Performer<'_> {
    fn print(&mut self, c: char) {
        self.0.print(c);
    }

    fn execute(&mut self, b: u8) {
        let s = &mut *self.0;
        match b {
            0x07 => s.bell = true,
            0x08 => {
                s.cursor.col = s.cursor.col.saturating_sub(1);
                s.cursor.pending_wrap = false;
            }
            0x09 => s.tab(1),
            0x0a..=0x0c => {
                s.index();
                if s.modes.newline {
                    s.move_col(0);
                }
            }
            0x0d => s.move_col(0),
            0x0e => s.cursor.active_charset = 1,
            0x0f => s.cursor.active_charset = 0,
            _ => {}
        }
    }

    fn csi_dispatch(
        &mut self,
        params: &vte::Params,
        intermediates: &[u8],
        ignore: bool,
        action: char,
    ) {
        if ignore {
            return;
        }
        let private = intermediates.first() == Some(&b'?');
        let s = &mut *self.0;
        let n = count(params);
        match (action, intermediates) {
            ('A', []) => s.move_up(n),
            ('B' | 'e', []) => s.move_down(n),
            ('C' | 'a', []) => s.move_col(s.cursor.col.saturating_add(n)),
            ('D', []) => s.move_col(s.cursor.col.saturating_sub(n)),
            ('E', []) => {
                s.move_down(n);
                s.move_col(0);
            }
            ('F', []) => {
                s.move_up(n);
                s.move_col(0);
            }
            ('G' | '`', []) => s.move_col(n - 1),
            ('H' | 'f', []) => s.set_cursor(
                usize::from(arg(params, 0, 1)) - 1,
                usize::from(arg(params, 1, 1)) - 1,
            ),
            ('d', []) => {
                let col = s.cursor.col;
                s.set_cursor(n - 1, col);
            }
            ('J', []) => s.erase_display(raw(params, 0)),
            ('K', []) => s.erase_line(raw(params, 0)),
            ('X', []) => s.erase_chars(n),
            ('@', []) => s.insert_chars(n),
            ('P', []) => s.delete_chars(n),
            ('L', []) => s.insert_lines(n),
            ('M', []) => s.delete_lines(n),
            ('S', []) => s.scroll_up_in(s.top, s.bottom, n),
            ('T', []) => s.scroll_down_in(s.top, s.bottom, n),
            ('I', []) => s.tab(n),
            ('Z', []) => s.back_tab(n),
            ('g', []) => match raw(params, 0) {
                0 => s.clear_tab(false),
                3 => s.clear_tab(true),
                _ => {}
            },
            ('b', []) => {
                if let Some(c) = s.last_printed {
                    for _ in 0..n.min(s.cols * s.lines) {
                        s.print(c);
                    }
                }
            }
            ('m', []) => sgr(&mut s.cursor.pen, params),
            ('r', []) => {
                let top = usize::from(arg(params, 0, 1)) - 1;
                let bottom =
                    usize::from(arg(params, 1, u16::try_from(s.lines).unwrap_or(u16::MAX))) - 1;
                s.set_scroll_region(top, bottom);
            }
            ('s', []) => s.save_cursor(),
            ('u', []) => s.restore_cursor(),
            ('h', _) => set_mode(s, params, private, true),
            ('l', _) => set_mode(s, params, private, false),
            ('n', _) => report(s, params, private),
            ('c', []) if raw(params, 0) == 0 => s.respond(b"\x1b[?62;22c"),
            ('c', [b'>']) if raw(params, 0) == 0 => s.respond(b"\x1b[>0;10;1c"),
            ('q', [b' ']) => {
                let style = raw(params, 0);
                s.cursor_shape = match style {
                    0 => s.default_cursor_shape,
                    3 | 4 => CursorShape::Underline,
                    5 | 6 => CursorShape::Bar,
                    _ => CursorShape::Block,
                };
                s.modes.cursor_blink = matches!(style, 0 | 1 | 3 | 5);
            }
            ('p', [b'!']) => s.soft_reset(),
            _ => {}
        }
    }

    fn esc_dispatch(&mut self, intermediates: &[u8], ignore: bool, b: u8) {
        if ignore {
            return;
        }
        let s = &mut *self.0;
        match (intermediates, b) {
            ([], b'7') => s.save_cursor(),
            ([], b'8') => s.restore_cursor(),
            ([], b'D') => s.index(),
            ([], b'E') => {
                s.index();
                s.move_col(0);
            }
            ([], b'M') => s.reverse_index(),
            ([], b'H') => s.set_tab(),
            ([], b'c') => s.full_reset(),
            ([], b'=') => s.modes.app_keypad = true,
            ([], b'>') => s.modes.app_keypad = false,
            ([b'#'], b'8') => s.alignment_test(),
            ([slot @ (b'(' | b')')], set) => {
                let g = usize::from(*slot == b')');
                s.cursor.charsets[g] = if set == b'0' {
                    Charset::DecSpecial
                } else {
                    Charset::Ascii
                };
            }
            _ => {}
        }
    }

    fn osc_dispatch(&mut self, params: &[&[u8]], _bell_terminated: bool) {
        if let [kind, rest @ ..] = params
            && matches!(*kind, b"0" | b"2")
        {
            let joined = rest.join(&b';');
            let title: String = String::from_utf8_lossy(&joined)
                .chars()
                .filter(|c| !c.is_control())
                .take(MAX_TITLE_CHARS)
                .collect();
            self.0.set_title(title);
        }
    }
}
