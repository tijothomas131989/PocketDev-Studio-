//! End-to-end: real Tokio executor + real redacting logger + real controller.
//! Runs in its own test binary because it installs the global subscriber.

use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::time::Duration;

use pd_app::{
    AppCommand, AppController, AppInfo, AppPorts, AppSnapshot, ReportState, SelfCheckState,
};
use pd_observability::{ObservabilityConfig, init};
use pd_ports::{
    BoxFuture, Clipboard, ExportFile, KeyValueStore, LogReader as _, ReportExporter, SnapshotSink,
    StorageError,
};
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

/// Keeps what was copied.
#[derive(Default)]
struct KeptClipboard(Mutex<Option<String>>);
impl Clipboard for KeptClipboard {
    fn copy_text(&self, text: String) -> BoxFuture<'_, Result<(), String>> {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(text);
        Box::pin(async { Ok(()) })
    }
}

struct NoExport;
impl ReportExporter for NoExport {
    fn export(&self, _: Vec<ExportFile>) -> BoxFuture<'_, Result<String, String>> {
        Box::pin(async { Err("unused".to_owned()) })
    }
}

struct EmptyStore;
impl KeyValueStore for EmptyStore {
    fn get<'a>(
        &'a self,
        _: &'a str,
        _: &'a str,
    ) -> BoxFuture<'a, Result<Option<Vec<u8>>, StorageError>> {
        Box::pin(async { Ok(None) })
    }
    fn put<'a>(
        &'a self,
        _: &'a str,
        _: &'a str,
        _: Vec<u8>,
    ) -> BoxFuture<'a, Result<(), StorageError>> {
        Box::pin(async { Ok(()) })
    }
    fn delete<'a>(&'a self, _: &'a str, _: &'a str) -> BoxFuture<'a, Result<(), StorageError>> {
        Box::pin(async { Ok(()) })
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
    let clipboard = Arc::new(KeptClipboard::default());
    let controller = AppController::new(AppPorts {
        executor: executor.clone(),
        clock,
        logs: ring.clone(),
        sink: Arc::new(ChannelSink(Mutex::new(tx))),
        probes: Vec::new(),
        store: Arc::new(EmptyStore),
        clipboard: clipboard.clone(),
        exporter: Arc::new(NoExport),
        app: AppInfo {
            version: env!("CARGO_PKG_VERSION"),
            platform: pd_core::Platform::current(),
        },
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

    // A real report from the real log ring: sanitised, and the two
    // sections are separate.
    tracing::warn!(target: "pd::test", "upstream said api_key=\"live-secret-value-123\"");
    controller.dispatch(AppCommand::CopyReport);
    loop {
        let snapshot = rx.recv_timeout(Duration::from_secs(5))?;
        match snapshot.report {
            ReportState::Done(..) => break,
            ReportState::Failed(_, e) => return Err(e.into()),
            _ => {}
        }
    }
    let copied = clipboard
        .0
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
        .unwrap_or_default();
    assert!(
        copied.contains("CURRENT HEALTH") && copied.contains("INCIDENT HISTORY"),
        "{copied}"
    );
    assert!(
        copied.contains("pd::test: upstream said api_key="),
        "{copied}"
    );
    assert!(!copied.contains("live-secret-value-123"), "{copied}");

    // A second init is refused rather than silently replacing the subscriber.
    assert!(init(ObservabilityConfig::default(), Arc::new(SystemClock)).is_err());
    executor.shutdown(Duration::from_secs(2));
    Ok(())
}
