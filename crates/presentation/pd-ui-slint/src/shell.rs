//! The platform-shell screen: presenter, view model and binding.

use pd_core::{Capability, Platform, Support};
use slint::{ModelRc, SharedString, VecModel};

use crate::ui::{AppWindow, CapabilityRow};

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
            milestone: "Foundation milestone 0.2: platform shell",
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
        window.set_touch_target(f32::from(self.touch_target_px));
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

/// Creates the main window for the running platform and binds its view model.
/// The caller (a composition root) decides how to run the event loop.
pub fn launch() -> Result<AppWindow, slint::PlatformError> {
    let window = AppWindow::new()?;
    ShellViewModel::present(Platform::current()).apply(&window);
    Ok(window)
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
