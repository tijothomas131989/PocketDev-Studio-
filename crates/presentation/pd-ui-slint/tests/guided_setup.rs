//! U3: the first run's set-up screen: each item with its step and MB,
//! and "Set up later".

mod support;

use pd_app::{AppCommand, FirstRun};
use pd_ui_slint::launch;
use slint::ComponentHandle;
use support::Screen;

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

/// U3: the set-up screen, as the presenter fills it, and "Set up later".
#[test]
fn the_set_up_screen_lists_each_item_and_can_be_left_for_later()
-> Result<(), Box<dyn std::error::Error>> {
    use pd_app::{GuidedItem, GuidedState, ItemStatus};
    use pd_install::StepKind;
    let screen = Screen::install()?;
    let (app, controller) = launch(support::ready_controller)?;
    app.show()?;
    screen.render(400, 800);
    controller.dispatch(AppCommand::SetReducedMotion(true));
    screen.pump();

    let item = |id: &'static str, name: &'static str, status| GuidedItem {
        id,
        name,
        status,
        step: None,
        received: 0,
        total: None,
        files: 0,
        detail: String::new(),
        results: Vec::new(),
    };
    let mut s = controller.snapshot();
    s.guided.available = true;
    s.guided.state = GuidedState::Running;
    let mut system = item("system", "Ubuntu 24.04 LTS", ItemStatus::Done);
    system.total = Some(29_936_675);
    system.results = vec![
        "✓ Downloading: 29.9 MB".into(),
        "✓ Checking the download: SHA-256 matches the release".into(),
    ];
    let mut core = item("core", "Core tools", ItemStatus::Running);
    core.step = Some(StepKind::Download);
    core.received = 12_300_000;
    core.total = Some(31_000_000);
    s.guided.items = vec![
        system,
        core,
        item("c-cpp", "C and C++", ItemStatus::Waiting),
        item("java", "Java 21 (OpenJDK)", ItemStatus::Waiting),
    ];
    let vm = pd_ui_slint::GuidedViewModel::present(&s);
    vm.apply(&app);
    app.set_first_run_gate(3);
    screen.pump();
    shot(&screen, "setup-running");

    assert_eq!(shown(&app, "Core tools: Step 1 of 6 · Downloading"), 1);
    assert_eq!(shown(&app, "12.3 of 31.0 MB"), 1);
    assert_eq!(shown(&app, "C and C++: Waiting"), 1);
    assert_eq!(count(&app, "Cancel"), 1);
    assert_eq!(count(&app, "Settings"), 0, "the navigation is hidden");

    // "Set up later" ends the first run (the controller's snapshot wins
    // over the values set by hand).
    support::tap(&app, "Set up later")?;
    screen.pump();
    assert_eq!(controller.snapshot().first_run, FirstRun::Done);
    Ok(())
}
