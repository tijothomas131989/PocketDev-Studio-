//! Slint key events → terminal actions. Slint reports special keys as
//! private-use characters (`slint::platform::Key`); this maps them to
//! `pd_terminal::input::Key` and picks out the terminal's own shortcuts.

use pd_terminal::input::{Key, Modifiers};
use slint::platform::Key as SlintKey;

/// What a key press does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyAction {
    /// Encode this key for the program.
    Key(Key, Modifiers),
    /// Text from an input method, sent as typed.
    Text(String),
    /// Copy the selection (Ctrl+Shift+C, or ⌘C).
    Copy,
    /// Paste (Ctrl+Shift+V, or ⌘V).
    Paste,
    /// Scroll the view by pages (Shift+PageUp/PageDown): positive is back.
    ScrollPages(i32),
    /// A new session (Ctrl+Shift+T, or ⌘T).
    NewTab,
    /// Close this session (Ctrl+Shift+W, or ⌘W).
    CloseTab,
    /// The next (+1) or previous (-1) session (Ctrl+PageDown/PageUp).
    SwitchTab(i32),
    /// Not for the terminal: let the window handle it (Ctrl+Tab moves focus
    /// out, modifier-only presses, the Meta key's other shortcuts).
    Pass,
}

fn special(c: char) -> Option<Key> {
    let k = |sk: SlintKey| char::from(sk);
    Some(match c {
        _ if c == k(SlintKey::Return) || c == '\r' => Key::Enter,
        _ if c == k(SlintKey::Tab) => Key::Tab,
        _ if c == k(SlintKey::Backspace) => Key::Backspace,
        _ if c == k(SlintKey::Escape) => Key::Escape,
        _ if c == k(SlintKey::Delete) => Key::Delete,
        _ if c == k(SlintKey::UpArrow) => Key::Up,
        _ if c == k(SlintKey::DownArrow) => Key::Down,
        _ if c == k(SlintKey::LeftArrow) => Key::Left,
        _ if c == k(SlintKey::RightArrow) => Key::Right,
        _ if c == k(SlintKey::Home) => Key::Home,
        _ if c == k(SlintKey::End) => Key::End,
        _ if c == k(SlintKey::PageUp) => Key::PageUp,
        _ if c == k(SlintKey::PageDown) => Key::PageDown,
        _ if c == k(SlintKey::Insert) => Key::Insert,
        '\u{F704}'..='\u{F70F}' => Key::F(u8::try_from(u32::from(c) - 0xF704 + 1).unwrap_or(0)),
        _ => return None,
    })
}

/// Maps one key press.
#[must_use]
pub fn map_key(text: &str, mods: Modifiers) -> KeyAction {
    let mut chars = text.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else {
        return if text.is_empty() {
            KeyAction::Pass
        } else {
            KeyAction::Text(text.to_owned())
        };
    };
    let lower = c.to_ascii_lowercase();
    // The terminal's own shortcuts, before anything reaches the program.
    if (mods.ctrl && mods.shift && !mods.meta) || (mods.meta && !mods.ctrl) {
        match lower {
            'c' => return KeyAction::Copy,
            'v' => return KeyAction::Paste,
            't' => return KeyAction::NewTab,
            'w' => return KeyAction::CloseTab,
            _ => {}
        }
    }
    if mods.meta {
        return KeyAction::Pass;
    }
    if let Some(key) = special(c) {
        return match key {
            Key::Tab if mods.ctrl => KeyAction::Pass,
            Key::PageUp if mods.shift => KeyAction::ScrollPages(1),
            Key::PageDown if mods.shift => KeyAction::ScrollPages(-1),
            Key::PageUp if mods.ctrl => KeyAction::SwitchTab(-1),
            Key::PageDown if mods.ctrl => KeyAction::SwitchTab(1),
            _ => KeyAction::Key(key, mods),
        };
    }
    // Modifier keys alone, and other private-use keys (Menu, Pause, …).
    if ('\u{0010}'..='\u{0019}').contains(&c) || ('\u{F700}'..='\u{F8FF}').contains(&c) {
        return KeyAction::Pass;
    }
    if c.is_control() {
        // Some platforms already turned Ctrl+letter into its control code.
        return KeyAction::Key(
            Key::Char(c),
            Modifiers {
                ctrl: false,
                ..mods
            },
        );
    }
    KeyAction::Key(Key::Char(c), mods)
}

/// A key on the phone's extra-keys row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtraKey {
    /// Latches Ctrl for the next key.
    Ctrl,
    /// Latches Alt for the next key.
    Alt,
    Key(Key),
}

/// The extra-keys row's ids (see `TerminalSurface`).
#[must_use]
pub fn extra_key(id: &str) -> Option<ExtraKey> {
    Some(match id {
        "ctrl" => ExtraKey::Ctrl,
        "alt" => ExtraKey::Alt,
        "esc" => ExtraKey::Key(Key::Escape),
        "tab" => ExtraKey::Key(Key::Tab),
        "left" => ExtraKey::Key(Key::Left),
        "right" => ExtraKey::Key(Key::Right),
        "up" => ExtraKey::Key(Key::Up),
        "down" => ExtraKey::Key(Key::Down),
        "|" | "~" | "/" | "-" => ExtraKey::Key(Key::Char(id.chars().next()?)),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[allow(clippy::fn_params_excessive_bools)]
    fn m(ctrl: bool, shift: bool, alt: bool, meta: bool) -> Modifiers {
        Modifiers {
            shift,
            alt,
            ctrl,
            meta,
        }
    }

    fn none() -> Modifiers {
        Modifiers::default()
    }

    fn s(k: SlintKey) -> String {
        char::from(k).to_string()
    }

    #[test]
    fn printable_and_special_keys() {
        assert_eq!(map_key("a", none()), KeyAction::Key(Key::Char('a'), none()));
        assert_eq!(map_key("é", none()), KeyAction::Key(Key::Char('é'), none()));
        assert_eq!(
            map_key(&s(SlintKey::Return), none()),
            KeyAction::Key(Key::Enter, none())
        );
        assert_eq!(
            map_key(&s(SlintKey::UpArrow), none()),
            KeyAction::Key(Key::Up, none())
        );
        assert_eq!(
            map_key(&s(SlintKey::Delete), none()),
            KeyAction::Key(Key::Delete, none())
        );
        assert_eq!(
            map_key(&s(SlintKey::F5), none()),
            KeyAction::Key(Key::F(5), none())
        );
        assert_eq!(
            map_key(&s(SlintKey::F12), none()),
            KeyAction::Key(Key::F(12), none())
        );
        assert_eq!(
            map_key(&s(SlintKey::Backspace), none()),
            KeyAction::Key(Key::Backspace, none())
        );
    }

    #[test]
    fn control_keys_reach_the_program() {
        let ctrl = m(true, false, false, false);
        assert_eq!(map_key("c", ctrl), KeyAction::Key(Key::Char('c'), ctrl));
        // Already a control code: sent as is.
        assert_eq!(
            map_key("\u{3}", ctrl),
            KeyAction::Key(Key::Char('\u{3}'), none())
        );
    }

    #[test]
    fn terminal_shortcuts() {
        assert_eq!(map_key("C", m(true, true, false, false)), KeyAction::Copy);
        assert_eq!(map_key("V", m(true, true, false, false)), KeyAction::Paste);
        assert_eq!(map_key("c", m(false, false, false, true)), KeyAction::Copy);
        assert_eq!(map_key("v", m(false, false, false, true)), KeyAction::Paste);
        assert_eq!(map_key("q", m(false, false, false, true)), KeyAction::Pass);
        assert_eq!(
            map_key(&s(SlintKey::PageUp), m(false, true, false, false)),
            KeyAction::ScrollPages(1)
        );
        assert_eq!(
            map_key(&s(SlintKey::PageDown), m(false, true, false, false)),
            KeyAction::ScrollPages(-1)
        );
        assert_eq!(
            map_key(&s(SlintKey::Tab), m(true, false, false, false)),
            KeyAction::Pass
        );
    }

    #[test]
    fn modifier_presses_and_unknown_keys_pass() {
        assert_eq!(map_key(&s(SlintKey::Shift), none()), KeyAction::Pass);
        assert_eq!(map_key(&s(SlintKey::Control), none()), KeyAction::Pass);
        assert_eq!(map_key(&s(SlintKey::Menu), none()), KeyAction::Pass);
        assert_eq!(map_key("", none()), KeyAction::Pass);
    }

    #[test]
    fn input_method_text_is_sent_whole() {
        assert_eq!(map_key("日本", none()), KeyAction::Text("日本".into()));
    }

    #[test]
    fn tab_shortcuts() {
        assert_eq!(map_key("T", m(true, true, false, false)), KeyAction::NewTab);
        assert_eq!(
            map_key("W", m(true, true, false, false)),
            KeyAction::CloseTab
        );
        assert_eq!(
            map_key("t", m(false, false, false, true)),
            KeyAction::NewTab
        );
        assert_eq!(
            map_key(&s(SlintKey::PageDown), m(true, false, false, false)),
            KeyAction::SwitchTab(1)
        );
        assert_eq!(
            map_key(&s(SlintKey::PageUp), m(true, false, false, false)),
            KeyAction::SwitchTab(-1)
        );
        // Ctrl+T and Ctrl+W alone belong to the program (transpose, delete word).
        assert_eq!(
            map_key("w", m(true, false, false, false)),
            KeyAction::Key(Key::Char('w'), m(true, false, false, false))
        );
    }

    #[test]
    fn extra_keys() {
        assert_eq!(extra_key("ctrl"), Some(ExtraKey::Ctrl));
        assert_eq!(extra_key("alt"), Some(ExtraKey::Alt));
        assert_eq!(extra_key("esc"), Some(ExtraKey::Key(Key::Escape)));
        assert_eq!(extra_key("up"), Some(ExtraKey::Key(Key::Up)));
        assert_eq!(extra_key("~"), Some(ExtraKey::Key(Key::Char('~'))));
        assert_eq!(extra_key("rm -rf"), None);
        assert_eq!(extra_key(""), None);
    }
}
