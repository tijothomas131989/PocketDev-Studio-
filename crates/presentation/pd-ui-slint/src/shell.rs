//! The platform-shell screen: presenter, view model and binding.

use std::sync::Arc;
use std::time::Duration;

use pd_app::{AppCommand, AppController, AppSnapshot};
use pd_core::{Capability, Platform, Route, Support};
use pd_ports::{Clipboard, SnapshotSink};
use slint::{ComponentHandle as _, ModelRc, SharedString, VecModel};

use pd_theme_model::{ThemeFamily, ThemeMode};

use crate::navigation::DestinationsViewModel;
use crate::sink::{ScreenUpdate, SlintClipboard, SlintSnapshotSink};
use crate::theme::{self, ThemeAnimator};
use crate::ui::{AppWindow, CapabilityRow, PdMetrics};

/// One row of the capability list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapabilityItem {
    pub name: &'static str,
    pub support: &'static str,
    pub on_device: bool,
}

/// Everything the shell screen shows, computed without touching Slint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellViewModel {
    pub app_version: &'static str,
    pub platform_name: &'static str,
    pub milestone: &'static str,
    pub touch_target_px: u16,
    pub capabilities: Vec<CapabilityItem>,
}

impl ShellViewModel {
    /// Presenter: builds the view model for `platform` from the honesty matrix.
    #[must_use]
    pub fn present(platform: Platform) -> Self {
        Self {
            app_version: env!("CARGO_PKG_VERSION"),
            platform_name: platform.name(),
            milestone: "Foundation milestone 0.8: encrypted settings and health reports",
            touch_target_px: if platform.is_touch_first() { 48 } else { 32 },
            capabilities: Capability::ALL
                .into_iter()
                .map(|c| {
                    let s = platform.support(c);
                    CapabilityItem {
                        name: c.name(),
                        support: s.label(),
                        on_device: matches!(s, Support::Native | Support::Emulated),
                    }
                })
                .collect(),
        }
    }

    fn apply(&self, window: &AppWindow) {
        window.set_app_version(self.app_version.into());
        window.set_platform_name(self.platform_name.into());
        window.set_milestone(self.milestone.into());
        window
            .global::<PdMetrics<'_>>()
            .set_touch_target(f32::from(self.touch_target_px));
        let rows: Vec<CapabilityRow> = self
            .capabilities
            .iter()
            .map(|c| CapabilityRow {
                name: SharedString::from(c.name),
                support: SharedString::from(c.support),
                on_device: c.on_device,
            })
            .collect();
        window.set_capabilities(ModelRc::new(VecModel::from(rows)));
    }
}

/// The ports the UI layer serves to the application.
#[allow(missing_debug_implementations)] // holds trait objects only
pub struct UiPorts {
    /// Delivers snapshots to the window.
    pub sink: Arc<dyn SnapshotSink<AppSnapshot>>,
    /// Copies text through the window.
    pub clipboard: Arc<dyn Clipboard>,
}

/// Creates the main window, connects it to the application controller,
/// applies the current appearance and starts the startup self-check. Must be
/// called on the UI thread.
///
/// `make_controller` receives the ports the UI provides (the snapshot sink
/// and the clipboard) and returns the controller wired to the platform's
/// adapters; this keeps the composition root in charge of which adapters
/// are used.
#[allow(clippy::too_many_lines)] // the composition of every screen's callbacks
pub fn launch(
    make_controller: impl FnOnce(UiPorts) -> AppController,
) -> Result<(AppWindow, AppController), slint::PlatformError> {
    let window = AppWindow::new()?;
    ShellViewModel::present(Platform::current()).apply(&window);
    DestinationsViewModel::present().apply(&window);

    let controller = make_controller(UiPorts {
        sink: Arc::new(SlintSnapshotSink::new(window.as_weak())),
        clipboard: Arc::new(SlintClipboard {
            window: window.as_weak(),
        }),
    });
    let initial = controller.snapshot();
    theme::install_animator(ThemeAnimator::new(&window, initial.appearance));
    let c = controller.clone();
    crate::terminal::workspace::install(
        &window,
        theme::tokens(initial.appearance),
        Box::new(move |sessions| c.dispatch(AppCommand::SessionsChanged(sessions))),
        controller.clock(),
    );
    ScreenUpdate::present(&initial).apply(&window);

    let c = controller.clone();
    window.on_run_self_check(move || c.dispatch(AppCommand::RunSelfCheck));
    let c = controller.clone();
    window.on_scan_toolchains(move || c.dispatch(AppCommand::ScanToolchains));
    let c = controller.clone();
    window.on_environment_action(move |index| {
        // Resolved against the latest state: a row that changed since it
        // was drawn does nothing rather than act on a different one.
        let command = usize::try_from(index)
            .ok()
            .and_then(|i| crate::environments::EnvironmentsViewModel::action_at(&c.snapshot(), i));
        if let Some(command) = command {
            c.dispatch(command);
        }
    });
    let c = controller.clone();
    window.on_environment_open(move |index| {
        let id = usize::try_from(index)
            .ok()
            .and_then(|i| crate::environments::EnvironmentsViewModel::open_at(&c.snapshot(), i));
        let Some(id) = id else {
            return;
        };
        // A failure is logged by the controller; the row stays as it was.
        if let Ok(env) = c.open_guest(&id) {
            crate::terminal::open_in(env);
            c.dispatch(AppCommand::Navigate(Route::Terminal));
        }
    });
    let c = controller.clone();
    window.on_environment_default(move |index| {
        let command = usize::try_from(index)
            .ok()
            .and_then(|i| crate::environments::EnvironmentsViewModel::default_at(&c.snapshot(), i));
        if let Some(command) = command {
            c.dispatch(command);
        }
    });
    // U5: the Terminal's saved data, and its New terminal sheet.
    crate::terminal::workspace::connect_app(controller.clone());
    let c = controller.clone();
    let terminal = window.global::<crate::ui::PdTerminal<'_>>();
    terminal.on_create(move |tile, name, folder| {
        use crate::terminal::tiles::{TileTarget, TilesViewModel};
        let device = crate::terminal::workspace::device_environment();
        let tiles = TilesViewModel::present(&c.snapshot());
        let target = usize::try_from(tile)
            .ok()
            .and_then(|i| tiles.target(i, device.is_some()));
        let env = match target {
            Some(TileTarget::Device) => device,
            Some(TileTarget::Guest(id)) => c.open_guest(&id).ok(),
            None => None,
        };
        if let Some(env) = env {
            crate::terminal::workspace::create(env, &name, &folder);
        } else {
            tracing::warn!(target: "pd::terminal", "that environment cannot open a terminal now");
        }
    });
    let c = controller.clone();
    terminal.on_default_env_selected(move |tile| {
        use crate::terminal::tiles::{TileTarget, TilesViewModel};
        let has_device = crate::terminal::workspace::device_environment().is_some();
        let target = usize::try_from(tile)
            .ok()
            .and_then(|i| TilesViewModel::present(&c.snapshot()).target(i, has_device));
        match target {
            Some(TileTarget::Device) => c.dispatch(AppCommand::SetDefaultEnvironment(None)),
            Some(TileTarget::Guest(id)) => c.dispatch(AppCommand::SetDefaultEnvironment(Some(id))),
            None => {}
        }
    });
    // Stage 8: new terminal tabs open in the default environment.
    controller.on_default_environment(|env| {
        let posted = slint::invoke_from_event_loop(move || {
            crate::terminal::workspace::use_for_new_tabs(env);
        });
        if posted.is_err() {
            tracing::debug!(target: "pd::ui", "UI event loop gone; default environment not applied");
        }
    });
    let c = controller.clone();
    window.on_select_family(move |index| {
        let family = usize::try_from(index)
            .ok()
            .and_then(ThemeFamily::from_index);
        if let Some(family) = family {
            c.dispatch(AppCommand::SetThemeFamily(family));
        }
    });
    let c = controller.clone();
    window.on_set_dark_mode(move |dark| {
        let mode = if dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        };
        c.dispatch(AppCommand::SetThemeMode(mode));
    });
    let c = controller.clone();
    window.on_navigate(move |index| {
        if let Some(route) = usize::try_from(index).ok().and_then(Route::from_index) {
            c.dispatch(AppCommand::Navigate(route));
        }
    });
    let c = controller.clone();
    window.on_set_reduced_motion(move |on| c.dispatch(AppCommand::SetReducedMotion(on)));
    let c = controller.clone();
    window.on_copy_report(move || c.dispatch(AppCommand::CopyReport));
    let c = controller.clone();
    window.on_export_report(move || c.dispatch(AppCommand::ExportReport));
    install_permissions(&window, &controller);
    crate::logs::install(&window, controller.clone());
    // Saved settings first, so the self-check's first result can join the
    // incident history that was saved before.
    controller.dispatch(AppCommand::RestoreSettings);
    controller.dispatch(AppCommand::RunStartupSelfCheck);
    Ok((window, controller))
}

/// The permissions screen's buttons. While it is on screen, the permissions
/// are read again every second: the user comes back from a system dialog
/// or settings page with an answer.
fn install_permissions(window: &AppWindow, controller: &AppController) {
    let c = controller.clone();
    window.on_request_permission(move |index| {
        let kind = usize::try_from(index)
            .ok()
            .and_then(|i| pd_ports::PermissionKind::ALL.get(i).copied());
        if let Some(kind) = kind {
            c.dispatch(AppCommand::RequestPermission(kind));
        }
    });
    let c = controller.clone();
    window.on_finish_permissions(move || c.dispatch(AppCommand::FinishPermissions));
    // U3: the guided set-up's buttons.
    let c = controller.clone();
    window.on_start_setup(move || c.dispatch(AppCommand::StartGuidedSetup));
    let c = controller.clone();
    window.on_cancel_setup(move || c.dispatch(AppCommand::CancelGuidedSetup));
    let c = controller.clone();
    window.on_setup_later(move || c.dispatch(AppCommand::SkipGuidedSetup));
    let controller = controller.clone();
    thread_local! {
        static REFRESH: slint::Timer = slint::Timer::default();
    }
    let weak = window.as_weak();
    REFRESH.with(|timer| {
        timer.start(
            slint::TimerMode::Repeated,
            Duration::from_secs(1),
            move || {
                if weak.upgrade().is_some_and(|w| w.get_permissions_shown()) {
                    controller.dispatch(AppCommand::RefreshPermissions);
                }
            },
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presenter_lists_every_capability_once() {
        for p in Platform::ALL {
            let vm = ShellViewModel::present(p);
            assert_eq!(vm.capabilities.len(), Capability::ALL.len(), "{p}");
            assert_eq!(vm.platform_name, p.name());
        }
    }

    #[test]
    fn touch_platforms_get_48px_targets() {
        assert_eq!(
            ShellViewModel::present(Platform::Android).touch_target_px,
            48
        );
        assert_eq!(ShellViewModel::present(Platform::Ios).touch_target_px, 48);
        assert_eq!(
            ShellViewModel::present(Platform::Windows).touch_target_px,
            32
        );
    }

    #[test]
    fn web_shows_terminal_as_remote_not_on_device() {
        let vm = ShellViewModel::present(Platform::Web);
        let terminal = vm.capabilities.iter().find(|c| c.name == "Terminal");
        assert_eq!(
            terminal,
            Some(&CapabilityItem {
                name: "Terminal",
                support: "Remote",
                on_device: false
            })
        );
    }

    #[test]
    fn android_toolchains_are_on_device_under_proot() {
        let vm = ShellViewModel::present(Platform::Android);
        let tc = vm.capabilities.iter().find(|c| c.name == "Toolchains");
        assert_eq!(
            tc.map(|c| (c.support, c.on_device)),
            Some(("On device (PRoot)", true))
        );
    }
}
