//! The ten theme families, the Light/Dark mode and their combination.

use std::fmt;

use serde::Deserialize;

use crate::color::Rgba;

/// The ten families of the Engineering Constitution (§6.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ThemeFamily {
    PureViolet,
    IvoryIndigo,
    EmeraldForest,
    RoyalSapphire,
    ImperialGold,
    CrimsonRuby,
    ArcticCyan,
    VolcanicSunset,
    OrchidMagenta,
    BotanicalCitrus,
}

impl ThemeFamily {
    /// Every family, in the order the Constitution lists them.
    pub const ALL: [Self; 10] = [
        Self::PureViolet,
        Self::IvoryIndigo,
        Self::EmeraldForest,
        Self::RoyalSapphire,
        Self::ImperialGold,
        Self::CrimsonRuby,
        Self::ArcticCyan,
        Self::VolcanicSunset,
        Self::OrchidMagenta,
        Self::BotanicalCitrus,
    ];

    /// Display name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::PureViolet => "Pure Violet",
            Self::IvoryIndigo => "Ivory Indigo",
            Self::EmeraldForest => "Emerald Forest",
            Self::RoyalSapphire => "Royal Sapphire",
            Self::ImperialGold => "Imperial Gold",
            Self::CrimsonRuby => "Crimson Ruby",
            Self::ArcticCyan => "Arctic Cyan",
            Self::VolcanicSunset => "Volcanic Sunset",
            Self::OrchidMagenta => "Orchid Magenta",
            Self::BotanicalCitrus => "Botanical Citrus",
        }
    }

    /// Stable identifier: the theme file name and the future settings value.
    #[must_use]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::PureViolet => "pure_violet",
            Self::IvoryIndigo => "ivory_indigo",
            Self::EmeraldForest => "emerald_forest",
            Self::RoyalSapphire => "royal_sapphire",
            Self::ImperialGold => "imperial_gold",
            Self::CrimsonRuby => "crimson_ruby",
            Self::ArcticCyan => "arctic_cyan",
            Self::VolcanicSunset => "volcanic_sunset",
            Self::OrchidMagenta => "orchid_magenta",
            Self::BotanicalCitrus => "botanical_citrus",
        }
    }

    #[must_use]
    pub fn from_slug(slug: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|f| f.slug() == slug)
    }

    /// Position in [`ThemeFamily::ALL`].
    #[must_use]
    pub const fn index(self) -> usize {
        self as usize
    }

    /// Inverse of [`ThemeFamily::index`].
    #[must_use]
    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }
}

impl fmt::Display for ThemeFamily {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// The single Light/Dark toggle. There is deliberately no third mode
/// (no "AMOLED black"): Constitution §6.1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ThemeMode {
    Light,
    Dark,
}

impl ThemeMode {
    pub const ALL: [Self; 2] = [Self::Light, Self::Dark];

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Light => "Light",
            Self::Dark => "Dark",
        }
    }

    #[must_use]
    pub const fn toggled(self) -> Self {
        match self {
            Self::Light => Self::Dark,
            Self::Dark => Self::Light,
        }
    }

    #[must_use]
    pub const fn index(self) -> usize {
        self as usize
    }
}

impl fmt::Display for ThemeMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// One of the 20 appearances: a family in a mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Appearance {
    pub family: ThemeFamily,
    pub mode: ThemeMode,
}

impl Appearance {
    #[must_use]
    pub const fn new(family: ThemeFamily, mode: ThemeMode) -> Self {
        Self { family, mode }
    }

    /// All 20 appearances, family-major.
    pub fn all() -> impl Iterator<Item = Self> {
        ThemeFamily::ALL
            .into_iter()
            .flat_map(|f| ThemeMode::ALL.into_iter().map(move |m| Self::new(f, m)))
    }
}

impl Default for Appearance {
    /// First launch: Pure Violet, Dark. Persisted choice arrives in 0.8.
    fn default() -> Self {
        Self::new(ThemeFamily::PureViolet, ThemeMode::Dark)
    }
}

impl fmt::Display for Appearance {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} · {}", self.family, self.mode)
    }
}

/// Hand-authored identity colours for one mode of a family. Everything else
/// is derived from these by [`crate::ThemeTokens::derive`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModeSeeds {
    /// The three background stops, top-left → bottom-right.
    pub background: [Rgba; 3],
    /// The family's primary accent (filled buttons, FAB, selection).
    pub accent: Rgba,
}

/// Both modes of a family.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaletteSeeds {
    pub light: ModeSeeds,
    pub dark: ModeSeeds,
}

impl PaletteSeeds {
    #[must_use]
    pub const fn mode(&self, mode: ThemeMode) -> &ModeSeeds {
        match mode {
            ThemeMode::Light => &self.light,
            ThemeMode::Dark => &self.dark,
        }
    }
}

/// The contents of one `themes/<slug>.toml` file.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThemeFile {
    pub family: String,
    pub name: String,
    pub light: ModeSeeds,
    pub dark: ModeSeeds,
}

/// A theme file that does not describe a known family consistently.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ThemeFileError {
    #[error("unknown family {0:?}")]
    UnknownFamily(String),
    #[error("family {slug:?} must be named {expected:?}, found {found:?}")]
    WrongName {
        slug: String,
        expected: &'static str,
        found: String,
    },
    #[error("{mode} accent must be opaque")]
    TranslucentSeed { mode: ThemeMode },
}

impl ThemeFile {
    /// Checks the file against the family list and returns its seeds.
    pub fn validate(&self) -> Result<(ThemeFamily, PaletteSeeds), ThemeFileError> {
        let family = ThemeFamily::from_slug(&self.family)
            .ok_or_else(|| ThemeFileError::UnknownFamily(self.family.clone()))?;
        if self.name != family.name() {
            return Err(ThemeFileError::WrongName {
                slug: self.family.clone(),
                expected: family.name(),
                found: self.name.clone(),
            });
        }
        for (mode, seeds) in [
            (ThemeMode::Light, &self.light),
            (ThemeMode::Dark, &self.dark),
        ] {
            let opaque = seeds.accent.a == 0xFF && seeds.background.iter().all(|c| c.a == 0xFF);
            if !opaque {
                return Err(ThemeFileError::TranslucentSeed { mode });
            }
        }
        Ok((
            family,
            PaletteSeeds {
                light: self.light,
                dark: self.dark,
            },
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs_and_indices_round_trip() {
        for (i, f) in ThemeFamily::ALL.into_iter().enumerate() {
            assert_eq!(f.index(), i);
            assert_eq!(ThemeFamily::from_index(i), Some(f));
            assert_eq!(ThemeFamily::from_slug(f.slug()), Some(f));
        }
        assert_eq!(ThemeFamily::from_slug("amoled_black"), None);
        assert_eq!(ThemeFamily::from_index(10), None);
    }

    #[test]
    fn exactly_twenty_distinct_appearances() {
        let all: std::collections::HashSet<_> = Appearance::all().collect();
        assert_eq!(all.len(), 20);
        assert_eq!(ThemeMode::Dark.toggled(), ThemeMode::Light);
        assert_eq!(Appearance::default().to_string(), "Pure Violet · Dark");
    }

    fn file(family: &str, name: &str, accent: Rgba) -> ThemeFile {
        let seeds = ModeSeeds {
            background: [Rgba::WHITE; 3],
            accent,
        };
        ThemeFile {
            family: family.into(),
            name: name.into(),
            light: seeds,
            dark: seeds,
        }
    }

    #[test]
    fn validation_rejects_inconsistent_files() {
        let ok = file("crimson_ruby", "Crimson Ruby", Rgba::BLACK).validate();
        assert_eq!(ok.map(|(f, _)| f), Ok(ThemeFamily::CrimsonRuby));
        assert!(matches!(
            file("deep_black", "Deep Black", Rgba::BLACK).validate(),
            Err(ThemeFileError::UnknownFamily(_))
        ));
        assert!(matches!(
            file("crimson_ruby", "Ruby", Rgba::BLACK).validate(),
            Err(ThemeFileError::WrongName { .. })
        ));
        assert!(matches!(
            file("crimson_ruby", "Crimson Ruby", Rgba::BLACK.with_alpha(9)).validate(),
            Err(ThemeFileError::TranslucentSeed { .. })
        ));
    }
}
