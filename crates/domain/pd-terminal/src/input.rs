//! What keys, pastes and mouse events send to the program.
//!
//! Follows xterm's encoding, which is what `TERM=xterm-256color` programs
//! expect. The UI layer turns platform events into [`Key`] and
//! [`Modifiers`]; this module never sees platform types.

use crate::screen::{Modes, MouseMode};

/// A key, independent of the platform.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// A printable character (after the keyboard layout and Shift).
    Char(char),
    Enter,
    Tab,
    Backspace,
    Escape,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Insert,
    Delete,
    /// F1–F12.
    F(u8),
}

/// Held modifier keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[allow(clippy::struct_excessive_bools)] // One flag per key.
pub struct Modifiers {
    pub shift: bool,
    pub alt: bool,
    pub ctrl: bool,
    /// Command / Windows key: never sent to the program (shortcuts use it).
    pub meta: bool,
}

impl Modifiers {
    /// xterm's modifier parameter: 1 + shift + 2·alt + 4·ctrl.
    fn param(self) -> u8 {
        1 + u8::from(self.shift) + 2 * u8::from(self.alt) + 4 * u8::from(self.ctrl)
    }

    fn any(self) -> bool {
        self.shift || self.alt || self.ctrl
    }
}

/// The bytes a key sends, or nothing (for example with Meta held, which the
/// UI keeps for its own shortcuts).
#[must_use]
pub fn encode_key(key: Key, mods: Modifiers, state: &Modes) -> Vec<u8> {
    if mods.meta {
        return Vec::new();
    }
    let csi_mod = |final_byte: char| format!("\x1b[1;{}{final_byte}", mods.param()).into_bytes();
    let tilde = |code: u8| {
        if mods.any() {
            format!("\x1b[{code};{}~", mods.param()).into_bytes()
        } else {
            format!("\x1b[{code}~").into_bytes()
        }
    };
    let cursor = |final_byte: char| {
        if mods.any() {
            csi_mod(final_byte)
        } else if state.app_cursor {
            format!("\x1bO{final_byte}").into_bytes()
        } else {
            format!("\x1b[{final_byte}").into_bytes()
        }
    };
    let alt_prefix = |mut bytes: Vec<u8>| {
        if mods.alt {
            bytes.insert(0, 0x1b);
        }
        bytes
    };
    match key {
        Key::Char(c) => alt_prefix(char_bytes(c, mods.ctrl)),
        Key::Enter => alt_prefix(if state.newline {
            b"\r\n".to_vec()
        } else {
            b"\r".to_vec()
        }),
        Key::Tab if mods.shift => b"\x1b[Z".to_vec(),
        Key::Tab => alt_prefix(b"\t".to_vec()),
        Key::Backspace => alt_prefix(vec![if mods.ctrl { 0x08 } else { 0x7f }]),
        Key::Escape => alt_prefix(vec![0x1b]),
        Key::Up => cursor('A'),
        Key::Down => cursor('B'),
        Key::Right => cursor('C'),
        Key::Left => cursor('D'),
        Key::Home => cursor('H'),
        Key::End => cursor('F'),
        Key::Insert => tilde(2),
        Key::Delete => tilde(3),
        Key::PageUp => tilde(5),
        Key::PageDown => tilde(6),
        Key::F(n @ 1..=4) => {
            let final_byte = char::from(b'P' + (n - 1));
            if mods.any() {
                csi_mod(final_byte)
            } else {
                format!("\x1bO{final_byte}").into_bytes()
            }
        }
        Key::F(n @ 5..=12) => tilde([15, 17, 18, 19, 20, 21, 23, 24][usize::from(n - 5)]),
        Key::F(_) => Vec::new(),
    }
}

fn char_bytes(c: char, ctrl: bool) -> Vec<u8> {
    if ctrl {
        let control = match c {
            'a'..='z' => Some(c as u8 - b'a' + 1),
            'A'..='Z' => Some(c as u8 - b'A' + 1),
            '@' | ' ' | '2' => Some(0),
            '[' | '3' => Some(0x1b),
            '\\' | '4' => Some(0x1c),
            ']' | '5' => Some(0x1d),
            '^' | '6' => Some(0x1e),
            '_' | '-' | '7' => Some(0x1f),
            '?' | '8' => Some(0x7f),
            _ => None,
        };
        if let Some(b) = control {
            return vec![b];
        }
    }
    let mut buf = [0; 4];
    c.encode_utf8(&mut buf).as_bytes().to_vec()
}

/// The bytes a paste sends.
///
/// Line breaks become CR (what Enter sends). Escape and other control
/// characters except tab and line breaks are removed, so pasted text cannot
/// end bracketed paste early (`ESC [201~`) or run terminal commands. With
/// bracketed paste on, the text is wrapped so the program knows it was
/// pasted and does not run it line by line.
#[must_use]
pub fn encode_paste(text: &str, modes: &Modes) -> Vec<u8> {
    let normalised = text.replace("\r\n", "\r").replace('\n', "\r");
    let clean: String = normalised
        .chars()
        .filter(|&c| c == '\t' || c == '\r' || !(c.is_control()))
        .collect();
    if modes.bracketed_paste {
        let mut out = b"\x1b[200~".to_vec();
        out.extend_from_slice(clean.as_bytes());
        out.extend_from_slice(b"\x1b[201~");
        out
    } else {
        clean.into_bytes()
    }
}

/// A mouse button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Middle,
    Right,
    WheelUp,
    WheelDown,
}

/// What the mouse did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseAction {
    Press(MouseButton),
    Release(MouseButton),
    /// Motion, with the held button if any.
    Move(Option<MouseButton>),
}

/// The report for a mouse event at a cell (0-based), or nothing when the
/// program did not ask for this kind of event. The UI should use the mouse
/// for selection and scrolling when this returns nothing.
#[must_use]
pub fn encode_mouse(
    action: MouseAction,
    row: usize,
    col: usize,
    mods: Modifiers,
    state: &Modes,
) -> Vec<u8> {
    let wanted = match (state.mouse, action) {
        (MouseMode::Off, _) | (MouseMode::Click, MouseAction::Move(_)) => false,
        (_, MouseAction::Press(_) | MouseAction::Release(_))
        | (MouseMode::Motion, MouseAction::Move(_)) => true,
        (MouseMode::Drag, MouseAction::Move(held)) => held.is_some(),
    };
    if !wanted {
        return Vec::new();
    }
    let base = |b: MouseButton| match b {
        MouseButton::Left => 0u16,
        MouseButton::Middle => 1,
        MouseButton::Right => 2,
        MouseButton::WheelUp => 64,
        MouseButton::WheelDown => 65,
    };
    let (mut code, release) = match action {
        MouseAction::Press(b) => (base(b), false),
        MouseAction::Release(b) => (if state.sgr_mouse { base(b) } else { 3 }, true),
        MouseAction::Move(held) => (32 + held.map_or(3, base), false),
    };
    if matches!(
        action,
        MouseAction::Release(MouseButton::WheelUp | MouseButton::WheelDown)
    ) {
        return Vec::new();
    }
    code += 4 * u16::from(mods.shift) + 8 * u16::from(mods.alt) + 16 * u16::from(mods.ctrl);
    if state.sgr_mouse {
        let final_byte = if release { 'm' } else { 'M' };
        format!("\x1b[<{code};{};{}{final_byte}", col + 1, row + 1).into_bytes()
    } else {
        // The legacy encoding cannot express positions past 223.
        let pos = |v: usize| u8::try_from(v + 33).ok();
        match (u8::try_from(code + 32).ok(), pos(col), pos(row)) {
            (Some(b), Some(x), Some(y)) => vec![0x1b, b'[', b'M', b, x, y],
            _ => Vec::new(),
        }
    }
}

/// The report for focus gained or lost, if the program asked for it.
#[must_use]
pub fn encode_focus(focused: bool, modes: &Modes) -> Vec<u8> {
    match (modes.focus_events, focused) {
        (false, _) => Vec::new(),
        (true, true) => b"\x1b[I".to_vec(),
        (true, false) => b"\x1b[O".to_vec(),
    }
}
