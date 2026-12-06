//! End-to-end: real Tokio executor + real redacting logger + real controller.
//! Runs in its own test binary because it installs the global subscriber.

use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::time::Duration;

use pd_app::{AppCommand, AppController, AppPorts, AppSnapshot, SelfCheckState};
use pd_observability::{ObservabilityConfig, init};
use pd_ports::{LogReader as _, SnapshotSink};
use pd_runtime_exec::{SystemClock, TokioExecutor};

struct ChannelSink(Mutex<mpsc::Sender<AppSnapshot>>);
impl SnapshotSink<AppSnapshot> for ChannelSink {
    fn publish(&self, s: AppSnapshot) {
        let _ = self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .send(s);
    }
}

#[test]
fn every_self_check_passes_on_the_real_stack() -> Result<(), Box<dyn std::error::Error>> {
    let clock = Arc::new(SystemClock);
    let ring = init(
        ObservabilityConfig {
            console: false,
            ..Default::default()
        },
        clock.clone(),
    )?;
    let executor = Arc::new(TokioExecutor::new()?);
    let (tx, rx) = mpsc::channel();
    let controller = AppController::new(AppPorts {
        executor: executor.clone(),
        clock,
        logs: ring.clone(),
        sink: Arc::new(ChannelSink(Mutex::new(tx))),
        probes: Vec::new(),
    });

    controller.dispatch(AppCommand::RunSelfCheck);
    let report = loop {
        let snapshot = rx.recv_timeout(Duration::from_secs(5))?;
        if let SelfCheckState::Finished(report) = snapshot.self_check {
            break report;
        }
    };
    for check in &report.checks {
        assert!(check.passed, "{} failed: {}", check.name, check.detail);
    }
    assert_eq!(report.checks.len(), 4);

    // The probe line was captured, and its synthetic secret was masked.
    let all = ring.recent(usize::MAX);
    let probe = all.iter().find(|r| r.text.contains("self-check-probe-"));
    assert!(
        probe.is_some_and(|r| r.text.ends_with("password=[REDACTED]")),
        "{probe:?}"
    );

    // A second init is refused rather than silently replacing the subscriber.
    assert!(init(ObservabilityConfig::default(), Arc::new(SystemClock)).is_err());
    executor.shutdown(Duration::from_secs(2));
    Ok(())
}
