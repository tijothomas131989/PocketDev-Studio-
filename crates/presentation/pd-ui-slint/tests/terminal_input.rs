//! The workspace terminal end to end, headless: a fake shell is attached
//! with `attach_terminal`; real pointer and key events go through the
//! window, and the bytes the shell receives are checked.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::sync::{Arc, Mutex};

use i_slint_backend_testing::ElementHandle;
use pd_app::AppCommand;
use pd_core::Route;
use pd_ports::{PtyError, PtyLauncher, PtyOutput, PtySession, SpawnRequest};
use pd_ui_slint::{attach_terminal, launch};
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle as _, LogicalPosition};
use support::Screen;

#[derive(Default)]
struct Shell {
    written: Mutex<Vec<u8>>,
    output: Mutex<Option<Arc<dyn PtyOutput>>>,
}

struct Session(Arc<Shell>);

impl PtySession for Session {
    fn write(&mut self, bytes: &[u8]) -> Result<(), PtyError> {
        self.0.written.lock().unwrap().extend_from_slice(bytes);
        Ok(())
    }
    fn resize(&mut self, _: u16, _: u16) -> Result<(), PtyError> {
        Ok(())
    }
    fn kill(&mut self) {}
}

struct Launcher(Arc<Shell>);

impl PtyLauncher for Launcher {
    fn spawn(
        &self,
        _: SpawnRequest,
        output: Arc<dyn PtyOutput>,
    ) -> Result<Box<dyn PtySession>, PtyError> {
        *self.0.output.lock().unwrap() = Some(output);
        Ok(Box::new(Session(self.0.clone())))
    }
    fn shell_name(&self) -> String {
        "fake".into()
    }
}

fn press(app: &pd_ui_slint::ui::AppWindow, text: &str) {
    let text: slint::SharedString = text.into();
    app.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    app.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
}

#[test]
fn keys_reach_the_shell_and_output_reaches_the_screen() -> Result<(), Box<dyn std::error::Error>> {
    let screen = Screen::install()?;
    let (app, controller) = launch(support::controller)?;
    controller.dispatch(AppCommand::Navigate(Route::Workspace));
    screen.render(1000, 800);
    let shell = Arc::new(Shell::default());
    attach_terminal(Arc::new(Launcher(shell.clone())));

    // Keys before the terminal has focus go nowhere.
    press(&app, "z");
    assert!(shell.written.lock().unwrap().is_empty());

    // Click into the terminal, then type.
    let term = ElementHandle::find_by_accessible_label(&app, "Terminal")
        .next()
        .ok_or("no terminal")?;
    let (pos, size) = (term.absolute_position(), term.size());
    let position = LogicalPosition::new(pos.x + size.width / 2.0, pos.y + size.height / 2.0);
    let button = PointerEventButton::Left;
    app.window()
        .dispatch_event(WindowEvent::PointerPressed { position, button });
    app.window()
        .dispatch_event(WindowEvent::PointerReleased { position, button });
    screen.pump();
    press(&app, "l");
    press(&app, "s");
    press(&app, &char::from(Key::Return).to_string());
    press(&app, &char::from(Key::UpArrow).to_string());
    assert_eq!(&*shell.written.lock().unwrap(), b"ls\r\x1b[A");

    // Output from the shell appears on screen (through the event loop).
    let out = shell.output.lock().unwrap().clone().ok_or("not spawned")?;
    out.output(b"\x1b[32mhello from the shell\x1b[0m\r\n$ ".to_vec());
    screen.pump();
    let grid = app.get_terminal_text();
    assert!(grid.contains("hello from the shell"), "{grid}");

    // The program ends: Enter starts a new one.
    out.exited(Some(0));
    screen.pump();
    assert!(app.get_terminal_text().contains("ended with code 0"));
    shell.written.lock().unwrap().clear();
    press(&app, &char::from(Key::Return).to_string());
    assert!(
        shell.written.lock().unwrap().is_empty(),
        "Enter restarts, it is not sent"
    );
    let fresh = shell
        .output
        .lock()
        .unwrap()
        .clone()
        .ok_or("not respawned")?;
    assert!(!Arc::ptr_eq(&out, &fresh), "a new session");
    Ok(())
}
