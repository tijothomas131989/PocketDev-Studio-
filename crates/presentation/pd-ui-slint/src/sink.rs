//! Delivers snapshots from any thread to the Slint UI thread.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use pd_app::AppSnapshot;
use pd_ports::SnapshotSink;

use crate::navigation::RouteViewModel;
use crate::self_check::SelfCheckViewModel;
use crate::theme::{self, AppearanceViewModel};
use crate::ui::AppWindow;

/// Everything derived from one snapshot, computed on the publishing thread so
/// the UI thread only copies values into properties.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ScreenUpdate {
    self_check: SelfCheckViewModel,
    appearance: AppearanceViewModel,
    route: RouteViewModel,
}

impl ScreenUpdate {
    pub(crate) fn present(snapshot: &AppSnapshot) -> Self {
        Self {
            self_check: SelfCheckViewModel::present(snapshot),
            appearance: AppearanceViewModel::present(snapshot),
            route: RouteViewModel::present(snapshot),
        }
    }

    /// UI thread only.
    pub(crate) fn apply(&self, window: &AppWindow) {
        self.self_check.apply(window);
        self.appearance.apply(window);
        self.route.apply(window);
        theme::animate_to(self.appearance.appearance, self.appearance.reduced_motion);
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
