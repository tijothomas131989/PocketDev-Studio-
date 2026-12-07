//! A terminal connected to a session: output in, keys and replies out.
//! No window here: the workspace (and tests) drive it.
//!
//! Output arrives on the session's reader thread and waits in an [`Inbox`]
//! until the UI thread drains it. The inbox holds at most 1 MiB; a reader
//! that finds it full waits, which slows the program down instead of
//! growing memory. Only one wake-up is pending at a time, so a busy
//! program costs one UI-thread call per drained batch, not one per read.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, PoisonError};

use pd_ports::{
    ProcessSignal, ProcessStats, PtyError, PtyLauncher, PtyOutput, PtySession, SpawnRequest,
};
use pd_terminal::Terminal;

/// Output bytes kept before the reader is made to wait.
pub const MAX_QUEUED: usize = 1 << 20;

#[derive(Default)]
struct InboxState {
    queue: VecDeque<Vec<u8>>,
    bytes: usize,
    // `Some(code)` once the program ended; the code itself may be unknown.
    #[allow(clippy::option_option)]
    exited: Option<Option<i32>>,
    wake_pending: bool,
    closed: bool,
}

/// Where a session's reader thread leaves output for the UI thread.
pub struct Inbox {
    state: Mutex<InboxState>,
    space: Condvar,
    wake: Box<dyn Fn() + Send + Sync>,
}

impl std::fmt::Debug for Inbox {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Inbox")
    }
}

/// What one drain found.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Drained {
    pub bytes: Vec<u8>,
    /// The program ended (with this code).
    pub exited: Option<Option<i32>>,
}

impl Inbox {
    /// `wake` is called (from the reader thread) when the inbox goes from
    /// empty to non-empty; it should schedule a drain on the UI thread.
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            state: Mutex::new(InboxState::default()),
            space: Condvar::new(),
            wake: Box::new(wake),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, InboxState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes everything waiting (UI thread).
    pub fn drain(&self) -> Drained {
        let mut s = self.lock();
        let bytes: Vec<u8> = s.queue.drain(..).flatten().collect();
        s.bytes = 0;
        s.wake_pending = false;
        let exited = s.exited.take();
        drop(s);
        self.space.notify_all();
        Drained { bytes, exited }
    }

    /// Stops accepting output (the session was replaced or the view closed);
    /// a waiting reader is released.
    pub fn close(&self) {
        self.lock().closed = true;
        self.space.notify_all();
    }

    fn signal(&self, mut s: std::sync::MutexGuard<'_, InboxState>) {
        let wake = !std::mem::replace(&mut s.wake_pending, true);
        drop(s);
        if wake {
            (self.wake)();
        }
    }
}

impl PtyOutput for Inbox {
    fn output(&self, bytes: Vec<u8>) {
        let mut s = self.lock();
        // On the web, output arrives on the UI thread itself: waiting there
        // would stop the page. A browser cannot pause a WebSocket either, so
        // the gateway's message cap is the bound there (flow control is
        // Stage 2's).
        #[cfg(not(target_arch = "wasm32"))]
        while s.bytes >= MAX_QUEUED && !s.closed {
            s = self.space.wait(s).unwrap_or_else(PoisonError::into_inner);
        }
        if s.closed {
            return;
        }
        s.bytes += bytes.len();
        s.queue.push_back(bytes);
        self.signal(s);
    }

    fn exited(&self, code: Option<i32>) {
        let mut s = self.lock();
        if s.closed {
            return;
        }
        s.exited = Some(code);
        self.signal(s);
    }
}

/// The session's state, for the UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// Showing something that is not a session (the demo).
    Idle,
    Running,
    /// The program ended; Enter starts a new one.
    Ended(Option<i32>),
    /// It could not be started.
    Failed(String),
}

/// A terminal and the session feeding it.
pub struct Console {
    pub terminal: Terminal,
    session: Option<Box<dyn PtySession>>,
    inbox: Option<Arc<Inbox>>,
    status: Status,
    /// Its programs are frozen (Pause).
    paused: bool,
}

impl std::fmt::Debug for Console {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Console")
            .field("status", &self.status)
            .finish_non_exhaustive()
    }
}

fn dim_line(text: &str) -> Vec<u8> {
    format!("\r\n\x1b[0;2m{text}\x1b[0m\r\n").into_bytes()
}

impl Console {
    #[must_use]
    pub fn new(terminal: Terminal) -> Self {
        Self {
            terminal,
            session: None,
            inbox: None,
            status: Status::Idle,
            paused: false,
        }
    }

    #[must_use]
    pub fn status(&self) -> &Status {
        &self.status
    }

    /// Starts a session at the terminal's size. `wake` schedules
    /// [`Self::pump`] on the UI thread.
    pub fn start(
        &mut self,
        launcher: &dyn PtyLauncher,
        request: SpawnRequest,
        wake: impl Fn() + Send + Sync + 'static,
    ) {
        self.stop();
        let s = self.terminal.screen();
        let request = SpawnRequest {
            cols: u16::try_from(s.cols()).unwrap_or(u16::MAX),
            rows: u16::try_from(s.lines()).unwrap_or(u16::MAX),
            ..request
        };
        let inbox = Arc::new(Inbox::new(wake));
        match launcher.spawn(request, inbox.clone()) {
            Ok(session) => {
                self.session = Some(session);
                self.inbox = Some(inbox);
                self.status = Status::Running;
            }
            Err(e) => {
                let msg = e.to_string();
                self.terminal
                    .feed(format!("\x1b[0;31m{msg}\x1b[0m\r\n").as_bytes());
                self.status = Status::Failed(msg);
            }
        }
    }

    /// Whether its programs are frozen.
    #[must_use]
    pub fn paused(&self) -> bool {
        self.paused
    }

    /// Sends `signal` to every program of the session. Pause and Resume
    /// are remembered; the others leave the session to end by itself.
    ///
    /// # Errors
    /// No running session, or the platform cannot signal it (the web).
    pub fn signal(&mut self, signal: ProcessSignal) -> Result<(), PtyError> {
        let session = self
            .session
            .as_mut()
            .ok_or_else(|| PtyError::Closed("no program is running".into()))?;
        // A frozen program cannot act on Ctrl+C or a stop request: let it
        // run first.
        if self.paused && signal != ProcessSignal::Pause {
            session.signal(ProcessSignal::Resume)?;
            self.paused = false;
        }
        if signal != ProcessSignal::Resume {
            session.signal(signal)?;
        }
        self.paused = signal == ProcessSignal::Pause;
        Ok(())
    }

    /// Sends `signal` to one of the session's processes.
    ///
    /// # Errors
    /// No running session, the process is not the session's, or the
    /// platform cannot signal it.
    pub fn signal_process(&mut self, pid: u32, signal: ProcessSignal) -> Result<(), PtyError> {
        self.session
            .as_mut()
            .ok_or_else(|| PtyError::Closed("no program is running".into()))?
            .signal_process(pid, signal)
    }

    /// The session's first process, where the platform has one.
    #[must_use]
    pub fn pid(&self) -> Option<u32> {
        self.session.as_ref()?.pid()
    }

    /// The session's processes now, where the platform can read them.
    #[must_use]
    pub fn stats(&self) -> Option<ProcessStats> {
        self.session.as_ref()?.stats()
    }

    /// Ends the session, if any.
    pub fn stop(&mut self) {
        self.paused = false;
        if let Some(inbox) = self.inbox.take() {
            inbox.close();
        }
        if let Some(mut s) = self.session.take() {
            s.kill();
        }
    }

    /// Ends the session here and now (its programs are killed), as if it
    /// had ended by itself with no code.
    pub fn force_end(&mut self) {
        if self.session.is_none() {
            return;
        }
        if let Some(mut s) = self.session.take() {
            s.kill();
        }
        self.ended(None);
    }

    /// Applies waiting output (UI thread). Returns true if anything changed.
    pub fn pump(&mut self) -> bool {
        let Some(inbox) = &self.inbox else {
            return false;
        };
        let d = inbox.drain();
        let changed = !d.bytes.is_empty() || d.exited.is_some();
        if !d.bytes.is_empty() {
            self.terminal.feed(&d.bytes);
            let replies = self.terminal.screen_mut().take_responses();
            if !replies.is_empty() {
                self.write(&replies);
            }
        }
        if let Some(code) = d.exited {
            self.ended(code);
        }
        changed
    }

    fn ended(&mut self, code: Option<i32>) {
        if let Some(inbox) = self.inbox.take() {
            inbox.close();
        }
        self.session = None;
        self.paused = false;
        // No code: killed by a signal, or (on the web) the gateway's
        // connection closed.
        let how = code.map_or_else(
            || "The session ended".to_owned(),
            |c| format!("The program ended with code {c}"),
        );
        self.terminal.feed(&dim_line(&format!(
            "[{how}. Press Enter to start a new shell.]"
        )));
        self.status = Status::Ended(code);
    }

    /// Sends input to the program.
    pub fn write(&mut self, bytes: &[u8]) {
        if let Some(s) = &mut self.session
            && let Err(e) = s.write(bytes)
        {
            tracing::warn!(target: "pd::terminal", "input lost: {e}");
        }
    }

    /// Resizes the terminal and the session.
    pub fn resize(&mut self, cols: usize, lines: usize) {
        let s = self.terminal.screen();
        if (s.cols(), s.lines()) == (cols, lines) {
            return;
        }
        self.terminal.screen_mut().resize(cols, lines);
        let s = self.terminal.screen();
        let (c, r) = (
            u16::try_from(s.cols()).unwrap_or(u16::MAX),
            u16::try_from(s.lines()).unwrap_or(u16::MAX),
        );
        if let Some(session) = &mut self.session
            && let Err(e) = session.resize(c, r)
        {
            tracing::warn!(target: "pd::terminal", "resize: {e}");
        }
    }
}

impl Drop for Console {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use pd_ports::{PtyError, PtySession};

    use super::*;

    /// Records what the console does to its session.
    #[derive(Default)]
    struct Shared {
        written: Mutex<Vec<u8>>,
        sizes: Mutex<Vec<(u16, u16)>>,
        killed: AtomicUsize,
        output: Mutex<Option<Arc<dyn PtyOutput>>>,
        spawned: Mutex<Vec<SpawnRequest>>,
    }

    struct FakeSession(Arc<Shared>);

    impl PtySession for FakeSession {
        fn write(&mut self, bytes: &[u8]) -> Result<(), PtyError> {
            self.0.written.lock().unwrap().extend_from_slice(bytes);
            Ok(())
        }
        fn resize(&mut self, cols: u16, rows: u16) -> Result<(), PtyError> {
            self.0.sizes.lock().unwrap().push((cols, rows));
            Ok(())
        }
        fn kill(&mut self) {
            self.0.killed.fetch_add(1, Ordering::SeqCst);
        }
    }

    struct FakeLauncher {
        shared: Arc<Shared>,
        fail: bool,
    }

    impl PtyLauncher for FakeLauncher {
        fn spawn(
            &self,
            request: SpawnRequest,
            output: Arc<dyn PtyOutput>,
        ) -> Result<Box<dyn PtySession>, PtyError> {
            if self.fail {
                return Err(PtyError::Spawn("no shell here".into()));
            }
            self.shared.spawned.lock().unwrap().push(request);
            *self.shared.output.lock().unwrap() = Some(output);
            Ok(Box::new(FakeSession(self.shared.clone())))
        }
        fn shell_name(&self) -> String {
            "fake".into()
        }
    }

    fn running() -> (Console, Arc<Shared>, Arc<AtomicUsize>) {
        let shared = Arc::new(Shared::default());
        let launcher = FakeLauncher {
            shared: shared.clone(),
            fail: false,
        };
        let wakes = Arc::new(AtomicUsize::new(0));
        let w = wakes.clone();
        let mut c = Console::new(Terminal::new(80, 4));
        c.start(&launcher, SpawnRequest::default(), move || {
            w.fetch_add(1, Ordering::SeqCst);
        });
        (c, shared, wakes)
    }

    fn out(shared: &Shared) -> Arc<dyn PtyOutput> {
        shared.output.lock().unwrap().clone().unwrap()
    }

    #[test]
    fn output_reaches_the_screen_with_one_wake_per_batch() {
        let (mut c, shared, wakes) = running();
        assert_eq!(c.status(), &Status::Running);
        assert_eq!(
            shared.spawned.lock().unwrap()[0].cols,
            80,
            "spawned at the terminal's size"
        );
        let o = out(&shared);
        o.output(b"hel".to_vec());
        o.output(b"lo".to_vec());
        assert_eq!(wakes.load(Ordering::SeqCst), 1, "one pending wake");
        assert!(c.pump());
        assert_eq!(c.terminal.screen().visible_row(0).text(), "hello");
        assert!(!c.pump(), "nothing new");
        o.output(b"!".to_vec());
        assert_eq!(wakes.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn replies_go_back_to_the_program() {
        let (mut c, shared, _) = running();
        out(&shared).output(b"\x1b[6n".to_vec());
        c.pump();
        assert_eq!(&*shared.written.lock().unwrap(), b"\x1b[1;1R");
    }

    #[test]
    fn resize_reaches_the_session_once() {
        let (mut c, shared, _) = running();
        c.resize(30, 10);
        c.resize(30, 10);
        assert_eq!(&*shared.sizes.lock().unwrap(), &[(30, 10)]);
        assert_eq!(c.terminal.screen().cols(), 30);
    }

    #[test]
    fn the_end_of_the_program_is_shown() {
        let (mut c, shared, _) = running();
        out(&shared).exited(Some(2));
        c.pump();
        assert_eq!(c.status(), &Status::Ended(Some(2)));
        assert!(
            c.terminal
                .screen()
                .visible_text()
                .contains("ended with code 2")
        );
        // Late output from the old session is ignored.
        out(&shared).output(b"late".to_vec());
        assert!(!c.pump());
    }

    #[test]
    fn a_failed_start_is_shown() {
        let launcher = FakeLauncher {
            shared: Arc::new(Shared::default()),
            fail: true,
        };
        let mut c = Console::new(Terminal::new(80, 3));
        c.start(&launcher, SpawnRequest::default(), || {});
        assert!(matches!(c.status(), Status::Failed(_)));
        assert!(c.terminal.screen().visible_text().contains("no shell here"));
    }

    #[test]
    fn dropping_the_console_kills_the_session() {
        let (c, shared, _) = running();
        drop(c);
        assert_eq!(shared.killed.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_full_inbox_makes_the_reader_wait() {
        let inbox = Arc::new(Inbox::new(|| {}));
        let reader = {
            let inbox = inbox.clone();
            std::thread::spawn(move || {
                for _ in 0..3 {
                    inbox.output(vec![0; MAX_QUEUED / 2]);
                }
            })
        };
        // The third chunk cannot enter until the UI drains.
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(!reader.is_finished(), "the reader waits for space");
        assert_eq!(inbox.drain().bytes.len(), MAX_QUEUED);
        reader.join().unwrap();
        assert_eq!(inbox.drain().bytes.len(), MAX_QUEUED / 2);
    }

    #[test]
    fn closing_releases_a_waiting_reader() {
        let inbox = Arc::new(Inbox::new(|| {}));
        inbox.output(vec![0; MAX_QUEUED]);
        let reader = {
            let inbox = inbox.clone();
            std::thread::spawn(move || inbox.output(vec![1]))
        };
        std::thread::sleep(std::time::Duration::from_millis(100));
        inbox.close();
        reader.join().unwrap();
    }
}
