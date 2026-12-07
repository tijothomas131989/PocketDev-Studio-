//! Adaptive layout rules (Engineering Constitution §5.2): window size
//! classes, the navigation chrome each class uses, and the app's routes.
//!
//! The Slint shell classifies the live window width itself (so layout reacts
//! within the same frame); `pd-ui-slint` tests assert that its breakpoints
//! match [`WindowSizeClass::from_width`] exactly.

use std::fmt;

/// Width class of the window, from its **logical** width.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WindowSizeClass {
    /// `< 600` — phones in portrait.
    Compact,
    /// `600–839` — small tablets, phones in landscape, foldables (book).
    Medium,
    /// `840–1199` — tablets in landscape, unfolded foldables, small windows.
    Expanded,
    /// `1200–1599` — desktop windows.
    Large,
    /// `≥ 1600` — large and ultrawide monitors, TV.
    ExtraLarge,
}

impl WindowSizeClass {
    pub const ALL: [Self; 5] = [
        Self::Compact,
        Self::Medium,
        Self::Expanded,
        Self::Large,
        Self::ExtraLarge,
    ];

    /// Classifies a logical width. Non-finite or negative widths are Compact.
    #[must_use]
    pub fn from_width(logical_width: f32) -> Self {
        match logical_width {
            w if w >= 1600.0 => Self::ExtraLarge,
            w if w >= 1200.0 => Self::Large,
            w if w >= 840.0 => Self::Expanded,
            w if w >= 600.0 => Self::Medium,
            _ => Self::Compact,
        }
    }

    /// Smallest logical width that belongs to this class.
    #[must_use]
    pub const fn min_width(self) -> f32 {
        match self {
            Self::Compact => 0.0,
            Self::Medium => 600.0,
            Self::Expanded => 840.0,
            Self::Large => 1200.0,
            Self::ExtraLarge => 1600.0,
        }
    }

    /// The single navigation model's chrome for this class.
    #[must_use]
    pub const fn navigation(self) -> NavigationChrome {
        match self {
            Self::Compact => NavigationChrome::BottomBar,
            Self::Medium => NavigationChrome::Rail,
            Self::Expanded | Self::Large | Self::ExtraLarge => NavigationChrome::Drawer,
        }
    }

    /// How many workspace panes sit side by side (1 = stacked).
    #[must_use]
    pub const fn panes(self) -> u8 {
        match self {
            Self::Compact | Self::Medium => 1,
            Self::Expanded | Self::Large => 2,
            Self::ExtraLarge => 3,
        }
    }

    /// Stable index (matches the Slint `WindowSizeClass` enum order).
    #[must_use]
    pub const fn index(self) -> usize {
        self as usize
    }

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Compact => "Compact",
            Self::Medium => "Medium",
            Self::Expanded => "Expanded",
            Self::Large => "Large",
            Self::ExtraLarge => "Extra large",
        }
    }
}

impl fmt::Display for WindowSizeClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Which navigation chrome presents the (single) list of destinations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NavigationChrome {
    BottomBar,
    Rail,
    Drawer,
}

impl NavigationChrome {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::BottomBar => "Bottom navigation",
            Self::Rail => "Navigation rail",
            Self::Drawer => "Navigation drawer",
        }
    }
}

/// Every page. The first six are the navigation destinations, in the order
/// the bottom bar, the rail and the drawer show them; the rest are pages
/// reached from Settings, which the navigation marks as Settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Route {
    #[default]
    Home,
    Projects,
    Chat,
    Terminal,
    Notes,
    Settings,
    Environments,
    Runtimes,
    Diagnostics,
    Appearance,
    About,
    /// What Android lets the app do in the background (U2). Also the first
    /// screen of a first run.
    Permissions,
}

impl Route {
    pub const ALL: [Self; 12] = [
        Self::Home,
        Self::Projects,
        Self::Chat,
        Self::Terminal,
        Self::Notes,
        Self::Settings,
        Self::Environments,
        Self::Runtimes,
        Self::Diagnostics,
        Self::Appearance,
        Self::About,
        Self::Permissions,
    ];

    /// The navigation destinations, in order.
    pub const NAV: [Self; 6] = [
        Self::Home,
        Self::Projects,
        Self::Chat,
        Self::Terminal,
        Self::Notes,
        Self::Settings,
    ];

    /// The pages listed on Settings, in order.
    pub const SETTINGS_PAGES: [Self; 6] = [
        Self::Environments,
        Self::Runtimes,
        Self::Permissions,
        Self::Diagnostics,
        Self::Appearance,
        Self::About,
    ];

    /// The page title, shown only in the top bar (Single Page Title Rule).
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Home => "PocketDev Studio",
            Self::Projects => "Projects",
            Self::Chat => "Chat",
            Self::Terminal => "Terminal",
            Self::Notes => "Notes",
            Self::Settings => "Settings",
            Self::Environments => "Environments",
            Self::Runtimes => "Runtimes",
            Self::Diagnostics => "Health",
            Self::Appearance => "Themes",
            Self::About => "About",
            Self::Permissions => "Background work",
        }
    }

    /// Short navigation label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Diagnostics => "Health",
            Self::Home => "Home",
            other => other.title(),
        }
    }

    /// The page "Back" returns to: Settings for its pages, none for the
    /// navigation destinations.
    #[must_use]
    pub const fn parent(self) -> Option<Self> {
        match self {
            Self::Environments
            | Self::Runtimes
            | Self::Diagnostics
            | Self::Appearance
            | Self::About
            | Self::Permissions => Some(Self::Settings),
            _ => None,
        }
    }

    /// The navigation destination marked while this page is shown.
    #[must_use]
    pub const fn destination(self) -> Self {
        match self.parent() {
            Some(parent) => parent,
            None => self,
        }
    }

    #[must_use]
    pub const fn index(self) -> usize {
        self as usize
    }

    #[must_use]
    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }
}

impl fmt::Display for Route {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.title())
    }
}

/// Largest text scale the layout supports without clipping (Constitution
/// §5.2: "dynamic font scaling up to 200%"). Larger platform settings are
/// clamped to it.
pub const MAX_FONT_SCALE: f32 = 2.0;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn breakpoints_match_the_constitution() {
        let cases = [
            (0.0, WindowSizeClass::Compact),
            (320.0, WindowSizeClass::Compact),
            (599.9, WindowSizeClass::Compact),
            (600.0, WindowSizeClass::Medium),
            (839.0, WindowSizeClass::Medium),
            (840.0, WindowSizeClass::Expanded),
            (1199.0, WindowSizeClass::Expanded),
            (1200.0, WindowSizeClass::Large),
            (1599.0, WindowSizeClass::Large),
            (1600.0, WindowSizeClass::ExtraLarge),
            (3840.0, WindowSizeClass::ExtraLarge),
            (-5.0, WindowSizeClass::Compact),
            (f32::NAN, WindowSizeClass::Compact),
        ];
        for (w, class) in cases {
            assert_eq!(WindowSizeClass::from_width(w), class, "{w}");
        }
        for class in WindowSizeClass::ALL {
            assert_eq!(WindowSizeClass::from_width(class.min_width()), class);
        }
    }

    #[test]
    fn one_navigation_model_three_chromes() {
        use NavigationChrome::{BottomBar, Drawer, Rail};
        let chromes: Vec<_> = WindowSizeClass::ALL.map(WindowSizeClass::navigation).into();
        assert_eq!(chromes, [BottomBar, Rail, Drawer, Drawer, Drawer]);
        assert_eq!(
            WindowSizeClass::ALL.map(WindowSizeClass::panes),
            [1, 1, 2, 2, 3]
        );
    }

    #[test]
    fn routes_round_trip_and_have_short_labels() {
        for (i, r) in Route::ALL.into_iter().enumerate() {
            assert_eq!(r.index(), i);
            assert_eq!(Route::from_index(i), Some(r));
        }
        // The bottom bar has seven slots (six destinations and Add), about
        // 51 px each on a 360 px phone: labels stay short.
        for r in Route::NAV {
            assert!(r.label().chars().count() <= 8, "{r:?}");
            assert_eq!(r.parent(), None, "{r:?}");
            assert_eq!(r.destination(), r);
        }
        for r in Route::SETTINGS_PAGES {
            assert_eq!(r.parent(), Some(Route::Settings), "{r:?}");
            assert_eq!(r.destination(), Route::Settings);
        }
        assert_eq!(
            Route::NAV.len() + Route::SETTINGS_PAGES.len(),
            Route::ALL.len(),
            "every page is a destination or a Settings page"
        );
        assert_eq!(Route::from_index(Route::ALL.len()), None);
        assert_eq!(Route::default(), Route::Home);
    }
}
