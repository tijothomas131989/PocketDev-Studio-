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

// The testing platform can be installed once per process: one test runs
// every scenario.
#[test]
fn terminal_input() -> Result<(), Box<dyn std::error::Error>> {
    let screen = Screen::install()?;
    keys_reach_the_shell_and_output_reaches_the_screen(&screen)?;
    mouse_wheel_and_extra_keys(&screen)
}

fn keys_reach_the_shell_and_output_reaches_the_screen(
    screen: &Screen,
) -> Result<(), Box<dyn std::error::Error>> {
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

/// Workspace open, a fake shell attached and the terminal clicked: the
/// app, the shell and the point clicked (the pane's centre).
fn started(
    screen: &Screen,
) -> Result<(pd_ui_slint::ui::AppWindow, Arc<Shell>, LogicalPosition), Box<dyn std::error::Error>> {
    let (app, controller) = launch(support::controller)?;
    controller.dispatch(AppCommand::Navigate(Route::Workspace));
    screen.render(1000, 800);
    let shell = Arc::new(Shell::default());
    attach_terminal(Arc::new(Launcher(shell.clone())));
    let term = ElementHandle::find_by_accessible_label(&app, "Terminal")
        .next()
        .ok_or("no terminal")?;
    let (pos, size) = (term.absolute_position(), term.size());
    let centre = LogicalPosition::new(pos.x + size.width / 2.0, pos.y + size.height / 2.0);
    click(&app, centre);
    Ok((app, shell, centre))
}

fn click(app: &pd_ui_slint::ui::AppWindow, position: LogicalPosition) {
    let button = PointerEventButton::Left;
    app.window()
        .dispatch_event(WindowEvent::PointerPressed { position, button });
    app.window()
        .dispatch_event(WindowEvent::PointerReleased { position, button });
}

fn feed(shell: &Shell, screen: &Screen, bytes: &[u8]) -> Result<(), Box<dyn std::error::Error>> {
    let out = shell.output.lock().unwrap().clone().ok_or("not spawned")?;
    out.output(bytes.to_vec());
    screen.pump();
    Ok(())
}

fn take(shell: &Shell) -> Vec<u8> {
    std::mem::take(&mut *shell.written.lock().unwrap())
}

fn mouse_wheel_and_extra_keys(screen: &Screen) -> Result<(), Box<dyn std::error::Error>> {
    let (app, shell, centre) = started(screen)?;
    assert!(
        take(&shell).is_empty(),
        "no mouse mode: a click is not sent"
    );

    // Plain shell: the wheel scrolls the history, nothing is sent.
    let wheel = |dy: f32| {
        app.window().dispatch_event(WindowEvent::PointerScrolled {
            position: centre,
            delta_x: 0.0,
            delta_y: dy,
        });
    };
    feed(&shell, screen, &b"line\r\n".repeat(60))?;
    wheel(60.0);
    assert!(take(&shell).is_empty());
    assert!(app.get_terminal_text().contains("line"));

    // Alternate screen (less, vim): the wheel sends arrow keys.
    feed(&shell, screen, b"\x1b[?1049h")?;
    wheel(60.0);
    let up = take(&shell);
    assert!(
        !up.is_empty() && up.chunks(3).all(|k| k == b"\x1b[A"),
        "{up:?}"
    );
    wheel(-60.0);
    let down = take(&shell);
    assert!(
        !down.is_empty() && down.chunks(3).all(|k| k == b"\x1b[B"),
        "{down:?}"
    );

    // The program asks for mouse reports (SGR): clicks and the wheel go to it.
    feed(&shell, screen, b"\x1b[?1000h\x1b[?1006h")?;
    click(&app, centre);
    let report = String::from_utf8(take(&shell))?;
    assert!(
        report.starts_with("\x1b[<0;") && report.contains('M') && report.ends_with('m'),
        "{report:?}"
    );
    wheel(30.0);
    let report = String::from_utf8(take(&shell))?;
    assert!(report.starts_with("\x1b[<64;"), "{report:?}");

    // Shift held: the click selects locally instead.
    app.window().dispatch_event(WindowEvent::KeyPressed {
        text: char::from(Key::Shift).to_string().into(),
    });
    click(&app, centre);
    app.window().dispatch_event(WindowEvent::KeyReleased {
        text: char::from(Key::Shift).to_string().into(),
    });
    assert!(take(&shell).is_empty(), "Shift+click is not reported");

    // Extra keys: Ctrl latches for the next key, then lets go.
    app.invoke_terminal_extra_key("ctrl".into());
    assert!(app.get_terminal_ctrl_latched());
    press(&app, "c");
    assert_eq!(take(&shell), [0x03]);
    assert!(!app.get_terminal_ctrl_latched());
    press(&app, "c");
    assert_eq!(take(&shell), b"c");
    app.invoke_terminal_extra_key("esc".into());
    app.invoke_terminal_extra_key("~".into());
    assert_eq!(take(&shell), b"\x1b~");
    Ok(())
}
