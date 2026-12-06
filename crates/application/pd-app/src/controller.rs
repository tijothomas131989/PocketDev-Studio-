//! The UI-facing controller: accepts commands, runs use cases on the
//! executor, publishes snapshots.

use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use pd_core::Route;
use pd_ports::{
    Clock, Executor, HealthProbe, LogReader, Outcome, SnapshotSink, boxed, with_cancellation,
};
use pd_theme_model::{ThemeFamily, ThemeMode};

use crate::self_check::{self, SelfCheckDepth};
use crate::snapshot::{AppSnapshot, SelfCheckState};

/// Everything the UI can ask the application to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppCommand {
    /// The launch-time self-check: built-in checks and light probes.
    RunStartupSelfCheck,
    /// A full self-check, asked for by the user: also runs heavy probes.
    RunSelfCheck,
    /// Switch to another theme family, keeping the Light/Dark mode.
    SetThemeFamily(ThemeFamily),
    /// Switch Light/Dark, keeping the family.
    SetThemeMode(ThemeMode),
    /// Turn the Reduced Motion setting on or off.
    SetReducedMotion(bool),
    /// Go to a top-level destination.
    Navigate(Route),
}

/// The ports the controller depends on, supplied by the composition root.
pub struct AppPorts {
    pub executor: Arc<dyn Executor>,
    pub clock: Arc<dyn Clock>,
    pub logs: Arc<dyn LogReader>,
    pub sink: Arc<dyn SnapshotSink<AppSnapshot>>,
    /// Extra self-check probes chosen by the composition root.
    pub probes: Vec<Arc<dyn HealthProbe>>,
}

impl fmt::Debug for AppPorts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AppPorts").finish_non_exhaustive()
    }
}

struct Shared {
    ports: AppPorts,
    state: Mutex<AppSnapshot>,
}

/// Single entry point for the UI. Cheap to clone (shared state).
#[derive(Clone)]
pub struct AppController {
    shared: Arc<Shared>,
}

impl fmt::Debug for AppController {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AppController")
            .field("state", &*self.shared.lock())
            .finish()
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, AppSnapshot> {
        // State updates are single assignments; a poisoned lock holds valid data.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Applies `change` and publishes the new snapshot (outside the lock).
    fn update(&self, change: impl FnOnce(&mut AppSnapshot)) {
        let snapshot = {
            let mut state = self.lock();
            change(&mut state);
            state.revision += 1;
            state.clone()
        };
        self.ports.sink.publish(snapshot);
    }
}

impl AppController {
    #[must_use]
    pub fn new(ports: AppPorts) -> Self {
        Self {
            shared: Arc::new(Shared {
                ports,
                state: Mutex::new(AppSnapshot::initial()),
            }),
        }
    }

    /// The current state (for the initial render).
    #[must_use]
    pub fn snapshot(&self) -> AppSnapshot {
        self.shared.lock().clone()
    }

    /// Handles a command. **Never blocks**: work is spawned on the executor
    /// and results arrive later through the snapshot sink.
    pub fn dispatch(&self, command: AppCommand) {
        match command {
            AppCommand::RunStartupSelfCheck => self.start_self_check(SelfCheckDepth::Startup),
            AppCommand::RunSelfCheck => self.start_self_check(SelfCheckDepth::Full),
            AppCommand::SetThemeFamily(family) => {
                self.change(
                    |s| s.appearance.family != family,
                    |s| s.appearance.family = family,
                );
            }
            AppCommand::SetThemeMode(mode) => {
                self.change(|s| s.appearance.mode != mode, |s| s.appearance.mode = mode);
            }
            AppCommand::SetReducedMotion(on) => {
                self.change(|s| s.reduced_motion != on, |s| s.reduced_motion = on);
            }
            AppCommand::Navigate(route) => {
                self.change(|s| s.route != route, |s| s.route = route);
            }
        }
    }

    /// Synchronous settings or navigation change: publishes a snapshot only when `differs`
    /// says the command changes something (no redundant re-renders).
    /// Persistence of settings arrives with the storage port in 0.8.
    fn change(
        &self,
        differs: impl FnOnce(&AppSnapshot) -> bool,
        apply: impl FnOnce(&mut AppSnapshot),
    ) {
        let snapshot = {
            let mut state = self.shared.lock();
            if !differs(&state) {
                return;
            }
            apply(&mut state);
            state.revision += 1;
            state.clone()
        };
        tracing::debug!(
            target: "pd::app",
            appearance = %snapshot.appearance,
            reduced_motion = snapshot.reduced_motion,
            route = %snapshot.route,
            "ui state changed"
        );
        self.shared.ports.sink.publish(snapshot);
    }

    fn start_self_check(&self, depth: SelfCheckDepth) {
        let requested_at = self.shared.ports.clock.now();
        {
            let mut state = self.shared.lock();
            if matches!(state.self_check, SelfCheckState::Running { .. }) {
                return; // already running: the command is idempotent
            }
            state.self_check = SelfCheckState::Running { requested_at };
        }
        self.shared.update(|_| {}); // publish "Running"
        tracing::debug!(target: "pd::app", "self-check requested");

        let shared = Arc::clone(&self.shared);
        let shutdown = shared.ports.executor.shutdown_token();
        self.shared.ports.executor.spawn(
            "self-check",
            boxed(async move {
                let work = async {
                    self_check::run(
                        &*shared.ports.clock,
                        &*shared.ports.logs,
                        &shared.ports.probes,
                        depth,
                        requested_at,
                    )
                    .await
                };
                match with_cancellation(work, &shutdown).await {
                    Outcome::Completed(report) => {
                        let passed = report.all_passed();
                        // One line per check: what Diagnostics shows, for
                        // `adb logcat` and CI device runs. Details are
                        // user-facing text, never secrets (and redacted).
                        for c in &report.checks {
                            let verdict = if c.passed { "PASS" } else { "FAIL" };
                            tracing::info!(target: "pd::self_check", "{}: {verdict} ({})", c.name, c.detail);
                        }
                        shared.update(|s| s.self_check = SelfCheckState::Finished(report));
                        if passed {
                            tracing::info!(target: "pd::app", "self-check passed");
                        } else {
                            tracing::warn!(target: "pd::app", "self-check found problems");
                        }
                    }
                    Outcome::Cancelled => {
                        tracing::debug!(target: "pd::app", "self-check cancelled by shutdown");
                    }
                }
            }),
        );
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicI64, Ordering};
    use std::task::{Context, Poll, Waker};

    use pd_core::Timestamp;
    use pd_ports::{BoxFuture, BoxTask, CancellationToken, LogRecord, ProbeCost, ProbeReport};

    use super::*;

    /// Executor that only queues tasks; the test decides when they run.
    #[derive(Default)]
    struct QueueExecutor {
        queue: Mutex<Vec<BoxTask>>,
        shutdown: CancellationToken,
    }
    impl Executor for QueueExecutor {
        fn spawn(&self, _name: &'static str, task: BoxTask) {
            self.queue
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(task);
        }
        fn shutdown_token(&self) -> CancellationToken {
            self.shutdown.clone()
        }
    }
    impl QueueExecutor {
        /// Polls every queued task once (the self-check completes in one poll).
        fn run_all(&self) {
            let tasks: Vec<_> = self
                .queue
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .drain(..)
                .collect();
            let mut cx = Context::from_waker(Waker::noop());
            for mut t in tasks {
                assert!(matches!(t.as_mut().poll(&mut cx), Poll::Ready(())));
            }
        }
    }

    struct FixedClock(AtomicI64);
    impl Clock for FixedClock {
        fn now(&self) -> Timestamp {
            Timestamp::from_unix_millis(self.0.fetch_add(5, Ordering::Relaxed))
        }
    }

    struct EmptyLogs;
    impl LogReader for EmptyLogs {
        fn recent(&self, _max: usize) -> Vec<LogRecord> {
            Vec::new()
        }
        fn total_written(&self) -> u64 {
            0
        }
    }

    struct FakeProbe(ProbeCost);
    impl HealthProbe for FakeProbe {
        fn name(&self) -> &'static str {
            match self.0 {
                ProbeCost::Light => "Light probe",
                ProbeCost::Heavy => "Heavy probe",
            }
        }
        fn cost(&self) -> ProbeCost {
            self.0
        }
        fn run(&self) -> BoxFuture<'_, ProbeReport> {
            Box::pin(async {
                ProbeReport {
                    passed: true,
                    detail: "ok".to_owned(),
                }
            })
        }
    }

    /// Panics either when asked for its future or while that future runs:
    /// both must be contained.
    struct PanickingProbe {
        in_future: bool,
    }
    impl HealthProbe for PanickingProbe {
        fn name(&self) -> &'static str {
            if self.in_future {
                "Panicking future"
            } else {
                "Panicking probe"
            }
        }
        #[allow(clippy::panic)]
        fn run(&self) -> BoxFuture<'_, ProbeReport> {
            assert!(self.in_future, "probe bug while creating the future");
            Box::pin(async { panic!("probe bug while running") })
        }
    }

    #[derive(Default)]
    struct RecordingSink(Mutex<Vec<AppSnapshot>>);
    impl SnapshotSink<AppSnapshot> for RecordingSink {
        fn publish(&self, s: AppSnapshot) {
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(s);
        }
    }

    fn setup() -> (AppController, Arc<QueueExecutor>, Arc<RecordingSink>) {
        let executor = Arc::new(QueueExecutor::default());
        let sink = Arc::new(RecordingSink::default());
        let controller = AppController::new(AppPorts {
            executor: executor.clone(),
            clock: Arc::new(FixedClock(AtomicI64::new(1_800_000_000_000))),
            logs: Arc::new(EmptyLogs),
            sink: sink.clone(),
            probes: vec![
                Arc::new(FakeProbe(ProbeCost::Light)),
                Arc::new(FakeProbe(ProbeCost::Heavy)),
            ],
        });
        (controller, executor, sink)
    }

    #[test]
    fn dispatch_returns_before_any_work_runs() {
        let (controller, executor, sink) = setup();
        controller.dispatch(AppCommand::RunSelfCheck);
        // Nothing ran yet, but the UI already knows the check is running.
        assert!(matches!(
            controller.snapshot().self_check,
            SelfCheckState::Running { .. }
        ));
        assert_eq!(sink.0.lock().map_or(0, |v| v.len()), 1);
        assert_eq!(executor.queue.lock().map_or(0, |q| q.len()), 1);
    }

    #[test]
    fn worker_publishes_finished_report_with_honest_results() {
        let (controller, executor, sink) = setup();
        controller.dispatch(AppCommand::RunSelfCheck);
        executor.run_all();
        let SelfCheckState::Finished(report) = controller.snapshot().self_check else {
            panic!("self-check did not finish");
        };
        let by_name = |n: &str| report.checks.iter().find(|c| c.name == n).map(|c| c.passed);
        assert_eq!(by_name("Background executor"), Some(true));
        assert_eq!(by_name("Secret redaction"), Some(true));
        assert_eq!(by_name("System clock"), Some(true));
        // No subscriber in this test, so the log check must honestly fail.
        assert_eq!(by_name("Log pipeline"), Some(false));
        assert!(!report.all_passed());
        let revisions: Vec<u64> = sink
            .0
            .lock()
            .map(|v| v.iter().map(|s| s.revision).collect())
            .unwrap_or_default();
        assert_eq!(
            revisions,
            vec![1, 2],
            "revisions must increase by one per publish"
        );
    }

    #[test]
    fn repeated_dispatch_while_running_is_ignored() {
        let (controller, executor, sink) = setup();
        controller.dispatch(AppCommand::RunSelfCheck);
        controller.dispatch(AppCommand::RunSelfCheck);
        assert_eq!(executor.queue.lock().map_or(0, |q| q.len()), 1);
        assert_eq!(sink.0.lock().map_or(0, |v| v.len()), 1);
    }

    #[test]
    fn appearance_commands_publish_only_real_changes() {
        let (controller, executor, sink) = setup();
        let published = || sink.0.lock().map_or(0, |v| v.len());
        let initial = controller.snapshot().appearance;
        assert_eq!(initial.to_string(), "Pure Violet · Dark");

        controller.dispatch(AppCommand::SetThemeFamily(ThemeFamily::ArcticCyan));
        controller.dispatch(AppCommand::SetThemeMode(ThemeMode::Light));
        controller.dispatch(AppCommand::SetReducedMotion(true));
        assert_eq!(published(), 3);
        // Repeating the same values changes nothing and publishes nothing.
        controller.dispatch(AppCommand::SetThemeFamily(ThemeFamily::ArcticCyan));
        controller.dispatch(AppCommand::SetThemeMode(ThemeMode::Light));
        controller.dispatch(AppCommand::SetReducedMotion(true));
        assert_eq!(published(), 3);

        let s = controller.snapshot();
        assert_eq!(s.appearance.to_string(), "Arctic Cyan · Light");
        assert!(s.reduced_motion);
        assert_eq!(s.revision, 3);
        // Settings are synchronous: nothing was queued on the executor.
        assert_eq!(executor.queue.lock().map_or(1, |q| q.len()), 0);
    }

    #[test]
    fn startup_runs_light_probes_full_runs_all_and_panics_are_contained() {
        let names = |controller: &AppController| -> Vec<&'static str> {
            match controller.snapshot().self_check {
                SelfCheckState::Finished(r) => r.checks.iter().map(|c| c.name).collect(),
                _ => Vec::new(),
            }
        };
        let (controller, executor, _sink) = setup();
        controller.dispatch(AppCommand::RunStartupSelfCheck);
        executor.run_all();
        let startup = names(&controller);
        assert!(startup.contains(&"Light probe"));
        assert!(!startup.contains(&"Heavy probe"));
        controller.dispatch(AppCommand::RunSelfCheck);
        executor.run_all();
        let full = names(&controller);
        assert!(full.contains(&"Light probe") && full.contains(&"Heavy probe"));

        let executor = Arc::new(QueueExecutor::default());
        let controller = AppController::new(AppPorts {
            executor: executor.clone(),
            clock: Arc::new(FixedClock(AtomicI64::new(1_800_000_000_000))),
            logs: Arc::new(EmptyLogs),
            sink: Arc::new(RecordingSink::default()),
            probes: vec![
                Arc::new(PanickingProbe { in_future: false }),
                Arc::new(PanickingProbe { in_future: true }),
                Arc::new(FakeProbe(ProbeCost::Light)),
            ],
        });
        controller.dispatch(AppCommand::RunStartupSelfCheck);
        executor.run_all();
        let SelfCheckState::Finished(report) = controller.snapshot().self_check else {
            panic!("a panicking probe stopped the self-check");
        };
        for name in ["Panicking probe", "Panicking future"] {
            let crashed = report.checks.iter().find(|c| c.name == name);
            assert_eq!(
                crashed.map(|c| (c.passed, c.detail.as_str())),
                Some((false, "the probe crashed")),
                "{name}"
            );
        }
        // Probes after the crashed ones still ran.
        assert!(
            report
                .checks
                .iter()
                .any(|c| c.name == "Light probe" && c.passed)
        );
    }

    #[test]
    fn navigation_is_one_value_and_keeps_other_state() {
        let (controller, executor, sink) = setup();
        let published = || sink.0.lock().map_or(0, |v| v.len());
        controller.dispatch(AppCommand::RunSelfCheck);
        controller.dispatch(AppCommand::SetThemeFamily(ThemeFamily::EmeraldForest));
        let before = published();
        for route in Route::ALL.into_iter().rev() {
            controller.dispatch(AppCommand::Navigate(route));
        }
        // About, Diagnostics, Appearance, Workspace, Home: 5 real changes.
        assert_eq!(published(), before + 5);
        // Already on Home: nothing to publish.
        controller.dispatch(AppCommand::Navigate(Route::Home));
        assert_eq!(published(), before + 5);
        controller.dispatch(AppCommand::Navigate(Route::Diagnostics));
        executor.run_all();
        let s = controller.snapshot();
        assert_eq!(s.route, Route::Diagnostics);
        assert_eq!(s.appearance.family, ThemeFamily::EmeraldForest);
        assert!(matches!(s.self_check, SelfCheckState::Finished(_)));
    }

    #[test]
    fn theme_change_while_self_check_runs_keeps_both() {
        let (controller, executor, _sink) = setup();
        controller.dispatch(AppCommand::RunSelfCheck);
        controller.dispatch(AppCommand::SetThemeFamily(ThemeFamily::CrimsonRuby));
        executor.run_all();
        let s = controller.snapshot();
        assert!(matches!(s.self_check, SelfCheckState::Finished(_)));
        assert_eq!(s.appearance.family, ThemeFamily::CrimsonRuby);
    }

    #[test]
    fn shutdown_cancels_pending_work_without_publishing() {
        let (controller, executor, sink) = setup();
        controller.dispatch(AppCommand::RunSelfCheck);
        executor.shutdown.cancel();
        executor.run_all();
        assert!(matches!(
            controller.snapshot().self_check,
            SelfCheckState::Running { .. }
        ));
        assert_eq!(sink.0.lock().map_or(0, |v| v.len()), 1);
    }
}
