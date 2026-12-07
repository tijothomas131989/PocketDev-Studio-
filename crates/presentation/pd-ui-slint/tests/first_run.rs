//! U2: the first run asks for background-work permissions before the app,
//! each button asks the device, and Continue opens the app.

mod support;

use std::sync::{Arc, Mutex, PoisonError};

use pd_app::{AppCommand, FirstRun};
use pd_core::Route;
use pd_ports::{
    BackgroundWork, DevicePermissions, PermissionKind, PermissionState, PermissionStatus,
    WorkNotice,
};
use pd_ui_slint::launch;
use slint::ComponentHandle;
use support::Screen;

/// A phone that has not allowed unrestricted battery use yet; asking for
/// it allows it (as the system dialog would).
#[derive(Default)]
struct Phone {
    battery: Mutex<bool>,
    asked: Mutex<Vec<PermissionKind>>,
}

impl DevicePermissions for Phone {
    fn statuses(&self) -> Vec<PermissionStatus> {
        let battery = *self.battery.lock().unwrap_or_else(PoisonError::into_inner);
        PermissionKind::ALL
            .iter()
            .map(|&kind| PermissionStatus {
                kind,
                state: match kind {
                    PermissionKind::Battery if !battery => PermissionState::Denied,
                    PermissionKind::ChildProcesses => PermissionState::Unknown,
                    _ => PermissionState::Granted,
                },
            })
            .collect()
    }

    fn request(&self, kind: PermissionKind) -> Result<(), String> {
        self.asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(kind);
        if kind == PermissionKind::Battery {
            *self.battery.lock().unwrap_or_else(PoisonError::into_inner) = true;
        }
        Ok(())
    }
}

impl BackgroundWork for Phone {
    fn set(&self, _notice: Option<WorkNotice>) {}
}

/// Elements with this label that a screen reader announces as something
/// other than plain text (a button's own text is found as text too).
fn count(app: &impl ComponentHandle, label: &str) -> usize {
    i_slint_backend_testing::ElementHandle::find_by_accessible_label(app, label)
        .filter(|e| e.accessible_role() != Some(i_slint_backend_testing::AccessibleRole::Text))
        .count()
}

fn shown(app: &impl ComponentHandle, label: &str) -> usize {
    i_slint_backend_testing::ElementHandle::find_by_accessible_label(app, label).count()
}

/// With `POCKETDEV_SHOTS=<dir>`, saves the frame as a PPM for review.
fn shot(screen: &Screen, name: &str) {
    let Some(dir) = std::env::var_os("POCKETDEV_SHOTS") else {
        return;
    };
    let f = screen.render(400, 800);
    let mut out = format!("P6\n{} {}\n255\n", f.width, f.height).into_bytes();
    out.extend(f.rgb_bytes());
    let _ = std::fs::write(std::path::Path::new(&dir).join(format!("{name}.ppm")), out);
}

#[test]
fn the_first_run_asks_then_opens_the_app() -> Result<(), Box<dyn std::error::Error>> {
    let screen = Screen::install()?;
    let phone = Arc::new(Phone::default());
    // As the Android app does: the device before the saved settings.
    let device = phone.clone();
    let (app, controller) = launch(move |ui| {
        let c = support::ready_controller(ui);
        c.attach_device(device.clone(), device);
        c
    })?;
    app.show()?;
    screen.render(360, 760);
    screen.render(360, 760);
    controller.dispatch(AppCommand::SetReducedMotion(true));
    screen.pump();

    // The welcome covers the window: no navigation behind it.
    shot(&screen, "first-run");
    assert_eq!(app.get_first_run_gate(), 2);
    assert_eq!(app.get_permissions_summary(), "2 of 3 allowed");
    assert_eq!(count(&app, "Continue"), 1);
    assert_eq!(count(&app, "Settings"), 0, "the navigation is hidden");
    assert_eq!(shown(&app, "Unrestricted battery use: Not allowed"), 1);

    // The button asks the device; the answer is read back.
    support::tap(&app, "Allow unrestricted use")?;
    controller.dispatch(AppCommand::RefreshPermissions);
    screen.pump();
    assert_eq!(
        *phone.asked.lock().unwrap_or_else(PoisonError::into_inner),
        [PermissionKind::Battery]
    );
    assert_eq!(app.get_permissions_summary(), "All allowed");
    assert_eq!(shown(&app, "Unrestricted battery use: Allowed"), 1);
    assert_eq!(count(&app, "Allow unrestricted use"), 0);

    // Continue moves on to the set-up; this device cannot run Ubuntu (no
    // installer), so the app opens.
    support::tap(&app, "Continue")?;
    screen.pump();
    assert_eq!(app.get_first_run_gate(), 0);
    assert_eq!(controller.snapshot().first_run, FirstRun::SetUp);
    assert_eq!(shown(&app, "Page title: PocketDev Studio"), 1);

    // Later, the same list is a Settings page.
    support::tap(&app, "Settings")?;
    screen.pump();
    support::tap(&app, "Background work")?;
    screen.pump();
    assert_eq!(controller.snapshot().route, Route::Permissions);
    assert!(app.get_permissions_shown());
    assert_eq!(shown(&app, "Page title: Background work"), 1);
    assert_eq!(count(&app, "Continue"), 0);
    assert_eq!(shown(&app, "Keep build processes: Optional"), 1);
    shot(&screen, "settings-page");
    Ok(())
}
