//! End-to-end adaptive layout test on a real (headless) Slint window
//! (milestone 0.5 gate):
//!
//! - the window's size classes match `pd_core::WindowSizeClass` exactly;
//! - each class shows its navigation chrome, and all chromes show one route;
//! - resizing across every breakpoint keeps UI state;
//! - transient overlays close on a size class change (law 6);
//! - every screen fits a 320 px phone, also at 200% text;
//! - every screen fits a phone on its side (short and wide);
//! - arrow keys (keyboard, TV D-pad) move between destinations.
//!
//! One test function: Slint's platform is per process and single-threaded.

mod support;

use i_slint_backend_testing::{ElementHandle, ElementRoot as _};
use pd_app::AppCommand;
use pd_core::{NavigationChrome, Route, WindowSizeClass};
use pd_ui_slint::launch;
use pd_ui_slint::ui::{
    AppWindow, PdLayout, PdRoute, PdTerminal, PdType, WindowSizeClass as UiClass,
};
use slint::ComponentHandle as _;
use slint::platform::{Key, WindowEvent};
use support::Screen;

// Tall enough that every control on Home is on screen (taps need it).
const H: u32 = 1000;

/// Window widths in this test are small; this keeps the cast lossless.
fn px(w: u32) -> f32 {
    f32::from(u16::try_from(w).unwrap_or(u16::MAX))
}

fn ui_index(c: UiClass) -> usize {
    match c {
        UiClass::Compact => 0,
        UiClass::Medium => 1,
        UiClass::Expanded => 2,
        UiClass::Large => 3,
        UiClass::ExtraLarge => 4,
    }
}

fn count(app: &AppWindow, label: &str) -> usize {
    ElementHandle::find_by_accessible_label(app, label).count()
}

/// Lays out twice: size-class change handlers run after the first pass.
fn resize(screen: &Screen, w: u32, h: u32) {
    screen.render(w, h);
    screen.render(w, h);
}

/// Every element that is drawn must lie inside the window horizontally.
/// Returns the offenders as readable strings.
fn overflowing(app: &AppWindow, width: f32) -> Vec<String> {
    app.root_element()
        .query_descendants()
        .find_all()
        .into_iter()
        .filter(|e| e.computed_opacity() > 0.0 && e.size().width > 0.0)
        .filter(|e| {
            let x = e.absolute_position().x;
            x < -0.5 || x + e.size().width > width + 0.5
        })
        .map(|e| {
            let inner: Vec<String> = e
                .query_descendants()
                .find_all()
                .iter()
                .filter_map(|d| d.accessible_label().map(|l| l.to_string()))
                .filter(|l| !l.is_empty())
                .take(4)
                .collect();
            format!(
                "{:?} {:?} {:?} x={} w={} containing {inner:?}",
                e.type_name(),
                e.id(),
                e.accessible_label(),
                e.absolute_position().x,
                e.size().width
            )
        })
        .collect()
}

/// The navigation's selected destinations (screens have tabs of their own).
fn selected_tabs(app: &AppWindow) -> Vec<String> {
    use slint::Model as _;
    let destinations: Vec<String> = app
        .get_destinations()
        .iter()
        .map(|d| d.label.to_string())
        .collect();
    app.root_element()
        .query_descendants()
        .match_accessible_role(i_slint_backend_testing::AccessibleRole::Tab)
        .find_all()
        .into_iter()
        .filter(|e| e.accessible_item_selected() == Some(true))
        .filter_map(|e| e.accessible_label().map(|l| l.to_string()))
        .filter(|l| destinations.contains(l))
        .collect()
}

fn press(app: &AppWindow, key: Key) {
    let text: slint::SharedString = key.into();
    app.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    app.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
}

#[test]
#[allow(clippy::too_many_lines)] // one scenario, step by step
fn adaptive_layout_end_to_end() -> Result<(), Box<dyn std::error::Error>> {
    let screen = Screen::install()?;
    let (app, controller) = launch(support::controller)?;
    app.show()?;
    controller.dispatch(AppCommand::SetReducedMotion(true));
    screen.pump();

    // 0. The route numbers the screens use are the Rust enum's.
    let r = app.global::<PdRoute<'_>>();
    for (route, index) in [
        (Route::Home, r.get_home()),
        (Route::Projects, r.get_projects()),
        (Route::Chat, r.get_chat()),
        (Route::Terminal, r.get_terminal()),
        (Route::Notes, r.get_notes()),
        (Route::Settings, r.get_settings()),
        (Route::Environments, r.get_environments()),
        (Route::Runtimes, r.get_runtimes()),
        (Route::Diagnostics, r.get_health()),
        (Route::Appearance, r.get_themes()),
        (Route::About, r.get_about()),
        (Route::Permissions, r.get_permissions()),
    ] {
        assert_eq!(
            usize::try_from(index).ok(),
            Some(route.index()),
            "{route:?}"
        );
    }

    // 1. Breakpoints match the domain rule, on both sides of every edge.
    let widths = [320, 599, 600, 839, 840, 1199, 1200, 1599, 1600, 2560];
    for w in widths {
        resize(&screen, w, H);
        let domain = WindowSizeClass::from_width(px(w));
        assert_eq!(ui_index(app.get_size_class()), domain.index(), "{w}px");
        assert_eq!(
            ui_index(app.global::<PdLayout<'_>>().get_size_class()),
            domain.index(),
            "{w}px (global)"
        );
        // 2. Exactly one chrome, the one the domain rule names.
        for chrome in [
            NavigationChrome::BottomBar,
            NavigationChrome::Rail,
            NavigationChrome::Drawer,
        ] {
            let expected = usize::from(domain.navigation() == chrome);
            assert_eq!(count(&app, chrome.name()), expected, "{w}px {chrome:?}");
        }
        assert_eq!(
            app.global::<PdLayout<'_>>().get_panes(),
            i32::from(domain.panes()),
            "{w}px panes"
        );
        // Single Page Title Rule: exactly one title, in the top bar.
        assert_eq!(count(&app, "Page title: PocketDev Studio"), 1, "{w}px");
    }

    // 3. State survives resizing across every breakpoint, up and down. The
    //    layout demo lives on About.
    resize(&screen, 360, H);
    controller.dispatch(AppCommand::Navigate(Route::About));
    resize(&screen, 360, H);
    for _ in 0..3 {
        support::tap(&app, "Tapped 0 times").or_else(|_| {
            let n = app.get_tap_count();
            support::tap(&app, &format!("Tapped {n} times"))
        })?;
    }
    app.set_draft_text("survives resizing".into());
    support::tap(&app, "Settings")?; // real tap on the bottom navigation
    screen.pump();
    assert_eq!(controller.snapshot().route, Route::Settings);
    let sweep = [360, 700, 1000, 1400, 1800, 1000, 700, 360, 1800, 360];
    for w in sweep {
        resize(&screen, w, H);
        assert_eq!(app.get_tap_count(), 3, "{w}px");
        assert_eq!(app.get_draft_text(), "survives resizing", "{w}px");
        assert_eq!(controller.snapshot().route, Route::Settings, "{w}px");
        // One navigation model: whichever chrome is shown marks the route.
        assert_eq!(selected_tabs(&app), ["Settings"], "{w}px");
        assert_eq!(count(&app, "Page title: Settings"), 1, "{w}px");
    }

    // 3b. A Settings page marks Settings, shows Back, and Back returns.
    resize(&screen, 360, H);
    support::tap(&app, "Environments")?;
    resize(&screen, 360, H);
    assert_eq!(controller.snapshot().route, Route::Environments);
    assert_eq!(selected_tabs(&app), ["Settings"]);
    assert_eq!(count(&app, "Page title: Environments"), 1);
    support::tap(&app, "Back")?;
    resize(&screen, 360, H);
    assert_eq!(controller.snapshot().route, Route::Settings);
    assert_eq!(count(&app, "Back"), 0, "no Back on a destination");

    // 3c. Add opens its sheet from every chrome; an action closes it and
    //     opens its page.
    for w in [360, 700, 1000] {
        resize(&screen, w, H);
        support::tap(&app, "Add")?;
        resize(&screen, w, H);
        assert!(app.get_overlay_open(), "{w}px");
        support::tap(&app, "Install a runtime")?;
        resize(&screen, w, H);
        assert!(!app.get_overlay_open(), "{w}px");
        assert_eq!(controller.snapshot().route, Route::Runtimes, "{w}px");
        controller.dispatch(AppCommand::Navigate(Route::Settings));
    }

    // 4. Overlay reset rule: a size class change closes quick actions...
    resize(&screen, 360, H);
    support::tap(&app, "Quick actions")?;
    screen.pump();
    assert!(app.get_overlay_open());
    resize(&screen, 500, H); // same class: stays open
    assert!(app.get_overlay_open());
    resize(&screen, 700, H); // Compact → Medium
    assert!(
        !app.get_overlay_open(),
        "overlay survived a size class change"
    );
    // ...and so does navigation, a scrim tap and Escape.
    support::tap(&app, "Quick actions")?;
    screen.pump();
    controller.dispatch(AppCommand::Navigate(Route::Home));
    resize(&screen, 700, H);
    assert!(!app.get_overlay_open(), "overlay survived navigation");
    support::tap(&app, "Quick actions")?;
    screen.pump();
    assert!(app.get_overlay_open());
    let tap_at = |x: f32, y: f32| {
        let position = slint::LogicalPosition::new(x, y);
        let button = slint::platform::PointerEventButton::Left;
        app.window()
            .dispatch_event(WindowEvent::PointerPressed { position, button });
        app.window()
            .dispatch_event(WindowEvent::PointerReleased { position, button });
    };
    tap_at(20.0, 120.0); // the scrim, above the sheet
    screen.pump();
    assert!(
        !app.get_overlay_open(),
        "scrim tap did not close the overlay"
    );
    support::tap(&app, "Quick actions")?;
    screen.render(700, H);
    press(&app, Key::Escape);
    screen.pump();
    assert!(!app.get_overlay_open(), "Escape did not close the overlay");
    // A sheet action works and closes the sheet.
    support::tap(&app, "Quick actions")?;
    screen.render(700, H);
    support::tap(&app, "Switch to Light")?;
    screen.pump();
    assert!(!app.get_overlay_open());
    assert_eq!(app.get_appearance_title(), "Pure Violet · Light");

    // 5. Arrow keys (keyboard, TV D-pad) move along the destinations.
    resize(&screen, 700, H); // rail
    support::tap(&app, "Home")?; // focuses the Home item
    press(&app, Key::DownArrow);
    screen.pump();
    assert_eq!(controller.snapshot().route, Route::Projects);
    press(&app, Key::UpArrow);
    press(&app, Key::UpArrow);
    screen.pump();
    assert_eq!(controller.snapshot().route, Route::Settings, "wraps around");

    // 6. The drawer collapses to icons and expands again; route unchanged.
    resize(&screen, 1000, H);
    support::tap(&app, "Collapse navigation")?;
    resize(&screen, 1000, H);
    assert!(app.get_drawer_collapsed());
    support::tap(&app, "Expand navigation")?;
    resize(&screen, 1000, H);
    assert!(!app.get_drawer_collapsed());
    assert_eq!(controller.snapshot().route, Route::Settings);

    // 7. The Terminal (U4): tabs, toolbar, the terminal card and the
    //    inspector strip, top to bottom, inside the window at every width;
    //    full screen leaves only the tabs, the terminal and its keys.
    controller.dispatch(AppCommand::Navigate(Route::Terminal));
    for w in [360, 700, 1000, 1400, 1800] {
        resize(&screen, w, H);
        let pos = |label: &str| {
            // Not the navigation's "Terminal" item: the card.
            ElementHandle::find_by_accessible_label(&app, label)
                .find(|e| e.accessible_role() != Some(i_slint_backend_testing::AccessibleRole::Tab))
                .map(|e| (e.absolute_position(), e.size()))
                .ok_or_else(|| format!("{label} missing at {w}px"))
        };
        let (tabs, _) = pos("Terminal sessions")?;
        let (tools, tools_size) = pos("Terminal actions")?;
        let (card, card_size) = pos("Terminal")?;
        let (strip, _) = pos("Resource use")?;
        assert!(tabs.y < tools.y, "{w}px: tabs above the toolbar");
        assert!(
            card.y >= tools.y + tools_size.height,
            "{w}px: card below the toolbar"
        );
        assert!(
            strip.y >= card.y + card_size.height,
            "{w}px: strip below the card"
        );
        assert!(card_size.height >= 160.0, "{w}px: card {card_size:?}");
        assert!(
            overflowing_panes(&app, px(w)).is_empty(),
            "{w}px: {:?}",
            overflowing_panes(&app, px(w))
        );
    }
    resize(&screen, 360, H);
    let card_height = |app: &AppWindow| {
        ElementHandle::find_by_accessible_label(app, "Terminal")
            .find(|e| e.accessible_role() != Some(i_slint_backend_testing::AccessibleRole::Tab))
            .map_or(0.0, |e| e.size().height)
    };
    let before = card_height(&app);
    support::tap(&app, "Full screen")?;
    resize(&screen, 360, H);
    assert!(app.global::<PdTerminal<'_>>().get_expanded());
    assert!(
        ElementHandle::find_by_accessible_label(&app, "Top bar")
            .next()
            .is_none()
    );
    assert!(
        ElementHandle::find_by_accessible_label(&app, "Terminal actions")
            .next()
            .is_none()
    );
    assert!(
        card_height(&app) > before + 100.0,
        "full screen gives the terminal the room"
    );
    // Back leaves full screen before it leaves the page.
    assert!(app.invoke_go_back());
    assert!(!app.global::<PdTerminal<'_>>().get_expanded());
    assert_eq!(controller.snapshot().route, Route::Terminal);
    resize(&screen, 360, H);
    assert!(
        ElementHandle::find_by_accessible_label(&app, "Top bar")
            .next()
            .is_some()
    );

    // 8. 320 px phone at 100% and 200% text: nothing on any screen leaves
    //    the window, and the type scale clamps at 2.0.
    for (override_px, scale) in [(0.0, 1.0), (20.0, 20.0 / 14.0), (28.0, 2.0), (42.0, 2.0)] {
        app.set_font_size_override(override_px);
        resize(&screen, 320, H);
        assert!(
            (app.global::<PdType<'_>>().get_scale() - scale).abs() < 1e-3,
            "font scale for {override_px}px"
        );
        for route in Route::ALL.into_iter().filter(|r| *r != Route::Terminal) {
            controller.dispatch(AppCommand::Navigate(route));
            resize(&screen, 320, H);
            let over = overflowing(&app, 320.0);
            assert!(
                over.is_empty(),
                "{route} at {override_px}px text: {over:#?}"
            );
        }
        controller.dispatch(AppCommand::Navigate(Route::Terminal));
        resize(&screen, 320, H);
        let over = overflowing_panes(&app, 320.0);
        assert!(
            over.is_empty(),
            "Workspace at {override_px}px text: {over:#?}"
        );
    }
    // 9. A phone on its side (reported from a device: nothing scrolled).
    //    The rail must not make the window taller than the screen, so each
    //    page keeps its own scrolling, and the Terminal's command line is
    //    on screen.
    app.set_font_size_override(0.0);
    for (w, h) in [(800_u32, 360_u32), (740, 330)] {
        for route in Route::ALL {
            controller.dispatch(AppCommand::Navigate(route));
            resize(&screen, w, h);
            assert!(app.get_short_height(), "{w}x{h} is short");
            let rail = ElementHandle::find_by_accessible_label(&app, "Navigation rail")
                .next()
                .expect("the rail shows on a wide phone");
            let bottom = rail.absolute_position().y + rail.size().height;
            assert!(
                bottom <= px(h) + 0.5,
                "{route} at {w}x{h}: the content is {bottom} px tall"
            );
        }
        controller.dispatch(AppCommand::Navigate(Route::Terminal));
        resize(&screen, w, h);
        let line = ElementHandle::find_by_accessible_label(&app, "Command line")
            .next()
            .expect("the command line");
        let bottom = line.absolute_position().y + line.size().height;
        assert!(bottom <= px(h), "command line ends at {bottom} in {w}x{h}");
    }
    resize(&screen, 320, H);

    // State is still intact after all of it.
    assert_eq!(app.get_tap_count(), 3);
    assert_eq!(app.get_draft_text(), "survives resizing");

    app.hide()?;
    Ok(())
}

/// The Terminal's parts (whose lines may be clipped by design) and the
/// window chrome must lie inside the window.
fn overflowing_panes(app: &AppWindow, width: f32) -> Vec<String> {
    [
        "Terminal sessions",
        "Terminal actions",
        "Terminal",
        "Resource use",
        "Top bar",
    ]
    .into_iter()
    .filter_map(|label| {
        let e = ElementHandle::find_by_accessible_label(app, label).next()?;
        let x = e.absolute_position().x;
        (x < -0.5 || x + e.size().width > width + 0.5)
            .then(|| format!("{label} x={x} w={}", e.size().width))
    })
    .collect()
}
