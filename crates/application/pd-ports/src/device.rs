//! What the operating system lets the app do while nobody watches it:
//! notifications, running in the background, battery limits.
//!
//! On Android these are permissions and settings the user grants on first
//! run, each through the system's own dialog or page ([`DevicePermissions`]).
//! [`BackgroundWork`] keeps long work (downloads, installs, running
//! terminals) alive when the app is not on screen: a foreground service with
//! a notification. Other platforms need none of it and report
//! [`PermissionState::NotNeeded`].

/// A permission or setting the app asks for on first run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PermissionKind {
    /// Show notifications (Android 13+): the progress of long installs, and
    /// the notification a foreground service must show.
    Notifications,
    /// Not limited by battery optimisation ("Unrestricted" battery use), so
    /// Android does not pause long downloads and builds.
    Battery,
    /// Background use not restricted by the user for this app (Android 9+).
    Background,
    /// Android 14+: the developer option that stops Android from killing an
    /// app's extra processes (builds start many). No permission lifts this;
    /// the app can only open the page where the user turns it off.
    ChildProcesses,
}

impl PermissionKind {
    /// In the order the first-run screen lists them.
    pub const ALL: [Self; 4] = [
        Self::Notifications,
        Self::Battery,
        Self::Background,
        Self::ChildProcesses,
    ];

    /// Can the app read whether it is allowed? (Not for child processes.)
    #[must_use]
    pub const fn readable(self) -> bool {
        !matches!(self, Self::ChildProcesses)
    }
}

/// Where a permission stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PermissionState {
    Granted,
    Denied,
    /// This device or Android version does not have it.
    NotNeeded,
    /// It exists, but the app cannot read it (child processes), or reading
    /// it failed.
    Unknown,
}

/// One permission and its state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PermissionStatus {
    pub kind: PermissionKind,
    pub state: PermissionState,
}

/// Reads permissions and opens the system's dialog or page for one.
pub trait DevicePermissions: Send + Sync {
    /// Every kind in [`PermissionKind::ALL`], in that order. Cheap: the
    /// app reads it again whenever it comes back to the front.
    fn statuses(&self) -> Vec<PermissionStatus>;

    /// Shows the system's dialog for `kind` (or, where Android has none,
    /// the settings page where the user changes it). Returns at once: the
    /// answer arrives as a changed [`statuses`](Self::statuses).
    ///
    /// # Errors
    /// The dialog or page could not be opened.
    fn request(&self, kind: PermissionKind) -> Result<(), String>;
}

/// What is keeping the app busy, for the notification of a foreground
/// service. `None` when nothing is: the service stops.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkNotice {
    /// "Installing Ubuntu 24.04 LTS".
    pub title: String,
    /// "Downloading 12.0 MiB of 28.6 MiB (42%)".
    pub text: String,
    /// Thousandths done, when known.
    pub progress: Option<u16>,
    /// A download or install (Android's `dataSync`), rather than running
    /// terminals only (`specialUse`).
    pub transfer: bool,
}

/// Keeps long work alive while the app is in the background.
pub trait BackgroundWork: Send + Sync {
    /// Starts, updates or (with `None`) stops the foreground service.
    fn set(&self, notice: Option<WorkNotice>);
}

/// For platforms where nothing needs asking: every permission is
/// [`PermissionState::NotNeeded`] and background work needs no service.
#[derive(Debug, Default, Clone, Copy)]
pub struct NothingToAsk;

impl DevicePermissions for NothingToAsk {
    fn statuses(&self) -> Vec<PermissionStatus> {
        PermissionKind::ALL
            .iter()
            .map(|&kind| PermissionStatus {
                kind,
                state: PermissionState::NotNeeded,
            })
            .collect()
    }

    fn request(&self, _kind: PermissionKind) -> Result<(), String> {
        Ok(())
    }
}

impl BackgroundWork for NothingToAsk {
    fn set(&self, _notice: Option<WorkNotice>) {}
}

/// What the Terminal asks of the device itself (U5). Every method has a
/// default that does nothing, for platforms without the feature.
pub trait TerminalDevice: Send + Sync {
    /// A short tap of feedback for an on-screen key.
    fn haptic(&self) {}

    /// Keeps the screen on (while the Terminal is shown) or lets it sleep.
    fn keep_screen_on(&self, on: bool) {
        let _ = on;
    }

    /// Opens the system's file picker for a script. Returns at once: the
    /// chosen file is copied into `into` (a folder the app reads).
    ///
    /// # Errors
    /// The picker could not be opened, or this device has none.
    fn pick_file(&self, into: &str) -> Result<(), String> {
        let _ = into;
        Err("this device has no file picker".into())
    }
}

/// Downloads a small text file (U5: a script from GitHub).
pub trait TextFetch: Send + Sync {
    /// Fetches `url` (blocking: call it on a worker thread).
    ///
    /// # Errors
    /// Network failures, an error status, or a body over `max_bytes`, with
    /// a reason for the user.
    fn fetch_text(&self, url: &str, max_bytes: usize) -> Result<Vec<u8>, String>;
}
