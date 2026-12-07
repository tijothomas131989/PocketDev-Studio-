//! Navigation presenter: the single navigation model (`AppSnapshot.route`)
//! shown by whichever chrome the window's size class selects.

use pd_app::AppSnapshot;
use pd_core::Route;
use slint::{ModelRc, SharedString, VecModel};

use crate::ui::{AppWindow, NavDestination};

/// Destinations in navigation order, and the label the bottom bar measures
/// to decide between labelled and icon-only slots.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DestinationsViewModel {
    pub labels: Vec<&'static str>,
    pub widest_label: &'static str,
}

impl DestinationsViewModel {
    #[must_use]
    pub fn present() -> Self {
        let labels: Vec<&'static str> = Route::NAV.iter().map(|r| r.label()).collect();
        let widest_label = labels
            .iter()
            .copied()
            .max_by_key(|l| l.chars().count())
            .unwrap_or_default();
        Self {
            labels,
            widest_label,
        }
    }

    pub(crate) fn apply(&self, window: &AppWindow) {
        let rows: Vec<NavDestination> = self
            .labels
            .iter()
            .zip(0..)
            .map(|(label, index)| NavDestination {
                index,
                label: SharedString::from(*label),
            })
            .collect();
        window.set_destinations(ModelRc::new(VecModel::from(rows)));
        window.set_widest_label(self.widest_label.into());
    }
}

/// The current route and its page title (shown only in the top bar).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RouteViewModel {
    pub(crate) route: Route,
}

impl RouteViewModel {
    pub(crate) fn present(snapshot: &AppSnapshot) -> Self {
        Self {
            route: snapshot.route,
        }
    }

    pub(crate) fn apply(self, window: &AppWindow) {
        let index = |r: Route| i32::try_from(r.index()).unwrap_or(0);
        window.set_route(index(self.route));
        window.set_destination(index(self.route.destination()));
        window.set_back_route(self.route.parent().map_or(-1, index));
        window.set_page_title(self.route.title().into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destinations_follow_the_route_order() {
        let vm = DestinationsViewModel::present();
        assert_eq!(
            vm.labels,
            ["Home", "Projects", "Chat", "Terminal", "Notes", "Settings"]
        );
        // Ties go to the later label; char count is only a hint, the bar measures it.
        assert_eq!(vm.widest_label, "Settings");
    }
}
