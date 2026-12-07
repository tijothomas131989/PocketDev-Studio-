//! Android's Back: a page goes to its parent, then Home; on Home the app
//! goes to the background instead of closing (which would leave a process
//! Android cannot show again).

mod support;

use std::cell::Cell;
use std::rc::Rc;

use pd_app::AppCommand;
use pd_core::Route;
use pd_ui_slint::launch;
use slint::ComponentHandle;
use slint::platform::{Key, WindowEvent};
use support::Screen;

fn press_back(app: &impl ComponentHandle, screen: &Screen) {
    let text: slint::SharedString = Key::Back.into();
    app.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    app.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
    screen.pump();
}

#[test]
fn back_opens_the_parent_then_home_then_backgrounds_the_app()
-> Result<(), Box<dyn std::error::Error>> {
    let screen = Screen::install()?;
    let (app, controller) = launch(support::ready_controller)?;
    app.show()?;
    screen.render(400, 800);
    let minimized = Rc::new(Cell::new(0));
    app.on_minimize_app({
        let minimized = minimized.clone();
        move || minimized.set(minimized.get() + 1)
    });

    controller.dispatch(AppCommand::Navigate(Route::Permissions));
    screen.pump();
    assert_eq!(controller.snapshot().route, Route::Permissions);

    press_back(&app, &screen);
    assert_eq!(
        controller.snapshot().route,
        Route::Settings,
        "a page's parent"
    );
    press_back(&app, &screen);
    assert_eq!(controller.snapshot().route, Route::Home, "then Home");
    assert_eq!(minimized.get(), 0);
    press_back(&app, &screen);
    assert_eq!(controller.snapshot().route, Route::Home);
    assert_eq!(minimized.get(), 1, "Home: to the background, not closed");

    // From the bottom bar, whose item keeps the focus: Back still works.
    support::tap(&app, "Settings")?;
    screen.render(400, 800);
    assert_eq!(controller.snapshot().route, Route::Settings);
    press_back(&app, &screen);
    assert_eq!(controller.snapshot().route, Route::Home);
    Ok(())
}
