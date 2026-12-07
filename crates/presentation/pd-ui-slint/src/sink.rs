//! Delivers snapshots from any thread to the Slint UI thread.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use pd_app::AppSnapshot;
use pd_ports::SnapshotSink;
use slint::SharedString;

use crate::environments::EnvironmentsViewModel;
use crate::guided::GuidedViewModel;
use crate::navigation::RouteViewModel;
use crate::permissions::PermissionsViewModel;
use crate::self_check::SelfCheckViewModel;
use crate::terminal::tiles::TilesViewModel;
use crate::theme::{self, AppearanceViewModel};
use crate::toolchains::ToolchainsViewModel;
use crate::ui::AppWindow;

/// Everything derived from one snapshot, computed on the publishing thread so
/// the UI thread only copies values into properties.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ScreenUpdate {
    self_check: SelfCheckViewModel,
    toolchains: ToolchainsViewModel,
    environments: EnvironmentsViewModel,
    appearance: AppearanceViewModel,
    route: RouteViewModel,
    permissions: PermissionsViewModel,
    guided: GuidedViewModel,
    tiles: TilesViewModel,
}

impl ScreenUpdate {
    pub(crate) fn present(snapshot: &AppSnapshot) -> Self {
        Self {
            self_check: SelfCheckViewModel::present(snapshot),
            toolchains: ToolchainsViewModel::present(snapshot),
            environments: EnvironmentsViewModel::present(snapshot),
            appearance: AppearanceViewModel::present(snapshot),
            route: RouteViewModel::present(snapshot),
            permissions: PermissionsViewModel::present(snapshot),
            guided: GuidedViewModel::present(snapshot),
            tiles: TilesViewModel::present(snapshot),
        }
    }

    /// UI thread only.
    pub(crate) fn apply(&self, window: &AppWindow) {
        self.self_check.apply(window);
        self.toolchains.apply(window);
        self.environments.apply(window);
        self.appearance.apply(window);
        self.route.apply(window);
        self.permissions.apply(window);
        self.guided.apply(window);
        self.tiles.apply(window);
        theme::animate_to(
            self.appearance.appearance,
            self.appearance.reduced_motion,
            self.appearance.restoring,
        );
    }
}

/// Snapshot sink for the Slint window. Out-of-order snapshots (lower
/// revision than one already shown) are dropped.
pub(crate) struct SlintSnapshotSink {
    window: slint::Weak<AppWindow>,
    shown_revision: Arc<AtomicU64>,
}

impl SlintSnapshotSink {
    pub(crate) fn new(window: slint::Weak<AppWindow>) -> Self {
        Self {
            window,
            shown_revision: Arc::new(AtomicU64::new(0)),
        }
    }
}

impl SnapshotSink<AppSnapshot> for SlintSnapshotSink {
    fn publish(&self, snapshot: AppSnapshot) {
        let update = ScreenUpdate::present(&snapshot);
        let revision = snapshot.revision;
        let shown = Arc::clone(&self.shown_revision);
        let window = self.window.clone();
        let posted = slint::invoke_from_event_loop(move || {
            // Accept only newer snapshots (the UI thread is the single writer).
            if shown.fetch_max(revision, Ordering::AcqRel) >= revision {
                return;
            }
            if let Some(w) = window.upgrade() {
                update.apply(&w);
            }
        });
        if posted.is_err() {
            tracing::debug!(target: "pd::ui", "UI event loop gone; snapshot {revision} dropped");
        }
    }
}

/// The clipboard port, served by the window: the text is copied on the UI
/// thread through Slint's own clipboard support.
pub(crate) struct SlintClipboard {
    pub(crate) window: slint::Weak<AppWindow>,
}

impl pd_ports::Clipboard for SlintClipboard {
    fn copy_text(&self, text: String) -> pd_ports::BoxFuture<'_, Result<(), String>> {
        let window = self.window.clone();
        let posted = slint::invoke_from_event_loop(move || {
            if let Some(w) = window.upgrade() {
                w.invoke_copy_to_clipboard(SharedString::from(text));
            }
        })
        .map_err(|_| "the window is closed".to_owned());
        Box::pin(async move { posted })
    }
}
