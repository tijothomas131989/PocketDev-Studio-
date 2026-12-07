//! End-to-end theme engine test on a real (headless) Slint window.
//!
//! One test function: Slint's platform is per process and single-threaded.

mod support;

use std::path::Path;
use std::time::Duration;

use pd_app::AppCommand;
use pd_theme_model::{Appearance, ThemeFamily, ThemeFile, ThemeMode, ThemeTokens};
use pd_ui_slint::launch;
use pd_ui_slint::theme::tokens;
use pd_ui_slint::ui::PocketDevTheme;
use slint::ComponentHandle as _;
use support::{Screen, near};

const W: u32 = 480;
const H: u32 = 900;

/// The top bar's 135° gradient starts at the top-left pixel.
fn top_left(screen: &Screen) -> pd_theme_model::Rgba {
    screen.render(W, H).at(0, 0)
}

#[test]
#[allow(clippy::too_many_lines)] // one scenario, step by step
fn theme_engine_end_to_end() -> Result<(), Box<dyn std::error::Error>> {
    let screen = Screen::install()?;
    let (app, controller) = launch(support::controller)?;
    app.show()?;
    screen.pump();

    // 1. First frame uses the default appearance.
    let default = tokens(Appearance::default());
    assert!(near(top_left(&screen), default.top_bar_start, 2));

    // 2. UI-local state survives every theme switch (no window rebuild).
    app.set_tap_count(7);
    app.set_draft_text("keep me".into());

    controller.dispatch(AppCommand::SetReducedMotion(true));
    screen.pump();
    for appearance in Appearance::all() {
        controller.dispatch(AppCommand::SetThemeFamily(appearance.family));
        controller.dispatch(AppCommand::SetThemeMode(appearance.mode));
        screen.pump();
        let t = tokens(appearance);
        let theme = app.global::<PocketDevTheme<'_>>();
        assert_eq!(theme.get_bg_middle(), color(t.bg_middle), "{appearance}");
        assert_eq!(
            theme.get_text_primary(),
            color(t.text_primary),
            "{appearance}"
        );
        let seen = top_left(&screen);
        assert!(
            near(seen, t.top_bar_start, 2),
            "{appearance}: {seen} vs {}",
            t.top_bar_start
        );
        assert_eq!(app.get_appearance_title(), appearance.to_string());
    }
    assert_eq!(app.get_tap_count(), 7);
    assert_eq!(app.get_draft_text(), "keep me");

    // 2b. Real taps (pointer events at the element's position) reach the
    //     controller through hit-testing, the callbacks and the sink.
    //     The swatches live on the Themes screen, reached through Settings
    //     on the bottom navigation (480 px is Compact).
    screen.render(W, H);
    support::tap(&app, "Settings")?;
    screen.render(W, H);
    support::tap(&app, "Themes")?;
    screen.render(W, H);
    support::tap(&app, "Arctic Cyan")?;
    support::tap(&app, "Dark")?;
    screen.pump();
    assert_eq!(app.get_appearance_title(), "Arctic Cyan · Light");
    // The layout demo is on About, also reached through Settings.
    support::tap(&app, "Back")?;
    screen.render(W, H);
    support::tap(&app, "About")?;
    screen.render(W, H);
    support::tap(&app, "Tapped 7 times")?;
    screen.pump();
    assert_eq!(app.get_tap_count(), 8);
    support::tap(&app, "Back")?;
    screen.render(W, H);
    support::tap(&app, "Themes")?;
    screen.render(W, H);
    support::tap(&app, "Dark")?;
    support::tap(&app, "Botanical Citrus")?;
    screen.pump();
    assert_eq!(app.get_appearance_title(), "Botanical Citrus · Dark");

    // 3. With motion on, a switch animates: an in-between frame shows
    //    neither the old nor the new colour, and it lands exactly.
    controller.dispatch(AppCommand::SetReducedMotion(false));
    controller.dispatch(AppCommand::SetThemeFamily(ThemeFamily::PureViolet));
    controller.dispatch(AppCommand::SetThemeMode(ThemeMode::Dark));
    screen.pump();
    let from = tokens(Appearance::new(
        ThemeFamily::BotanicalCitrus,
        ThemeMode::Dark,
    ))
    .bg_middle;
    let to = tokens(Appearance::new(ThemeFamily::PureViolet, ThemeMode::Dark)).bg_middle;
    let mut saw_between = false;
    for _ in 0..80 {
        std::thread::sleep(Duration::from_millis(17));
        screen.pump();
        let now = app.global::<PocketDevTheme<'_>>().get_bg_middle();
        if now == color(to) {
            break;
        }
        saw_between |= now != color(from);
    }
    assert!(saw_between, "no intermediate frame was shown");
    assert_eq!(
        app.global::<PocketDevTheme<'_>>().get_bg_middle(),
        color(to)
    );
    assert_eq!(app.get_tap_count(), 8);

    // 4. At the narrowest supported width (320 px, small phones) the cards
    //    and every swatch stay inside the window: text wraps instead of the
    //    page growing sideways.
    let frame = screen.render(320, H);
    for family in ThemeFamily::ALL {
        let label = if family == ThemeFamily::PureViolet {
            format!("{family}, selected")
        } else {
            family.to_string()
        };
        let (x, w) = support::bounds_x(&app, &label)?;
        assert!(
            x >= 0.0 && x + w <= 320.0,
            "{label} at x={x} w={w} overflows 320px"
        );
    }
    let (x, w) = support::bounds_x(&app, "Appearance settings")?;
    assert!(
        x >= 0.0 && x + w <= 320.0,
        "card at x={x} w={w} overflows 320px"
    );
    assert_eq!(frame.width, 320);

    app.hide()?;
    Ok(())
}

#[test]
fn theme_files_and_compiled_table_agree() -> Result<(), Box<dyn std::error::Error>> {
    // Guards against a stale build: re-derive from the TOML sources.
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../themes");
    let mut seen = 0;
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.extension().is_none_or(|x| x != "toml") {
            continue;
        }
        let file: ThemeFile = toml::from_str(&std::fs::read_to_string(&path)?)?;
        let (family, seeds) = file.validate()?;
        for mode in ThemeMode::ALL {
            let derived = ThemeTokens::derive(seeds.mode(mode), mode);
            assert_eq!(
                &derived,
                tokens(Appearance::new(family, mode)),
                "{family} {mode}"
            );
            seen += 1;
        }
    }
    assert_eq!(seen, 20);
    Ok(())
}

fn color(c: pd_theme_model::Rgba) -> slint::Color {
    slint::Color::from_argb_u8(c.a, c.r, c.g, c.b)
}
