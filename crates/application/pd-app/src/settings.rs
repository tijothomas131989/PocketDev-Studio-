//! User settings and how they are stored through [`pd_ports::KeyValueStore`].
//!
//! All settings live in **one record** (`settings` / `ui.v1`), so a save is a
//! single atomic write: a crash never leaves the family from one choice and
//! the mode from another. The value is UTF-8 `name=value` lines:
//!
//! ```text
//! theme.family=arctic_cyan
//! theme.mode=light
//! motion.reduced=off
//! firstrun=done
//! ```
//!
//! Lines this build does not know are ignored (a newer version may add
//! some), and a value it cannot read falls back to that setting's default
//! without discarding the others.

use pd_theme_model::{Appearance, ThemeFamily, ThemeMode};

/// Namespace of the settings record.
pub const SETTINGS_NAMESPACE: &str = "settings";
/// Key of the settings record. A new format gets a new key.
pub const SETTINGS_KEY: &str = "ui.v1";

/// How far the first-run flow has got. Saved, so it resumes after a
/// restart and runs once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FirstRun {
    /// Asking for notifications, background work and battery use.
    #[default]
    Permissions,
    /// U3: installing Ubuntu and the developer tools, where the device can.
    SetUp,
    /// Finished: the app opens on Home.
    Done,
}

impl FirstRun {
    const fn slug(self) -> &'static str {
        match self {
            Self::Permissions => "permissions",
            Self::SetUp => "setup",
            Self::Done => "done",
        }
    }

    fn from_slug(slug: &str) -> Option<Self> {
        match slug {
            "permissions" => Some(Self::Permissions),
            "setup" => Some(Self::SetUp),
            "done" => Some(Self::Done),
            _ => None,
        }
    }
}

/// Everything the user can set today.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Settings {
    pub appearance: Appearance,
    pub reduced_motion: bool,
    pub first_run: FirstRun,
}

/// The result of reading a stored record: the settings, and the lines that
/// could not be used (reported in the log, never fatal).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decoded {
    pub settings: Settings,
    pub rejected: Vec<String>,
}

const fn mode_slug(mode: ThemeMode) -> &'static str {
    match mode {
        ThemeMode::Light => "light",
        ThemeMode::Dark => "dark",
    }
}

impl Settings {
    /// The stored form.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        format!(
            "theme.family={}\ntheme.mode={}\nmotion.reduced={}\nfirstrun={}\n",
            self.appearance.family.slug(),
            mode_slug(self.appearance.mode),
            if self.reduced_motion { "on" } else { "off" },
            self.first_run.slug(),
        )
        .into_bytes()
    }

    /// Reads a stored record. Never fails: unusable parts keep their
    /// defaults and are listed in [`Decoded::rejected`].
    #[must_use]
    pub fn decode(bytes: &[u8]) -> Decoded {
        let mut settings = Self::default();
        let mut rejected = Vec::new();
        let Ok(text) = std::str::from_utf8(bytes) else {
            rejected.push("record is not UTF-8".to_owned());
            return Decoded { settings, rejected };
        };
        for line in text.lines().filter(|l| !l.trim().is_empty()) {
            let Some((name, value)) = line.split_once('=') else {
                rejected.push(format!("malformed line {line:?}"));
                continue;
            };
            let (name, value) = (name.trim(), value.trim());
            let ok = match name {
                "theme.family" => ThemeFamily::from_slug(value)
                    .map(|f| settings.appearance.family = f)
                    .is_some(),
                "theme.mode" => match value {
                    "light" => Some(ThemeMode::Light),
                    "dark" => Some(ThemeMode::Dark),
                    _ => None,
                }
                .map(|m| settings.appearance.mode = m)
                .is_some(),
                "motion.reduced" => match value {
                    "on" => Some(true),
                    "off" => Some(false),
                    _ => None,
                }
                .map(|r| settings.reduced_motion = r)
                .is_some(),
                "firstrun" => FirstRun::from_slug(value)
                    .map(|f| settings.first_run = f)
                    .is_some(),
                // A setting from a newer version: keep going.
                _ => true,
            };
            if !ok {
                rejected.push(format!("{name}: unknown value {value:?}"));
            }
        }
        Decoded { settings, rejected }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_appearance_round_trips() {
        for family in ThemeFamily::ALL {
            for mode in ThemeMode::ALL {
                for reduced_motion in [false, true] {
                    let s = Settings {
                        appearance: Appearance::new(family, mode),
                        reduced_motion,
                        first_run: FirstRun::Done,
                    };
                    let d = Settings::decode(&s.encode());
                    assert_eq!(d.settings, s);
                    assert!(d.rejected.is_empty(), "{:?}", d.rejected);
                }
            }
        }
    }

    #[test]
    fn the_stored_form_is_stable() {
        // Changing this breaks every saved setting: add a new key instead.
        let s = Settings {
            appearance: Appearance::new(ThemeFamily::ArcticCyan, ThemeMode::Light),
            reduced_motion: true,
            first_run: FirstRun::Done,
        };
        assert_eq!(
            String::from_utf8(s.encode()).ok().as_deref(),
            Some("theme.family=arctic_cyan\ntheme.mode=light\nmotion.reduced=on\nfirstrun=done\n")
        );
        // Saved before the first-run flow existed: it runs once.
        let d = Settings::decode(b"theme.family=arctic_cyan\ntheme.mode=light\n");
        assert_eq!(d.settings.first_run, FirstRun::Permissions);
        assert!(d.rejected.is_empty());
    }

    #[test]
    fn bad_parts_fall_back_one_setting_at_a_time() {
        let d = Settings::decode(
            b"theme.family=no_such_theme\ntheme.mode=light\nfuture.setting=42\ngarbage\n",
        );
        assert_eq!(d.settings.appearance.family, ThemeFamily::PureViolet);
        assert_eq!(d.settings.appearance.mode, ThemeMode::Light);
        assert!(!d.settings.reduced_motion);
        assert_eq!(d.rejected.len(), 2, "{:?}", d.rejected);

        let d = Settings::decode(&[0xff, 0xfe]);
        assert_eq!(d.settings, Settings::default());
        assert_eq!(d.rejected.len(), 1);
        assert_eq!(Settings::decode(b"").settings, Settings::default());
    }
}
