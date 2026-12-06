//! Self-check use case: light probes at startup, every probe on request.
//!
//! Real measurements only (Constitution: honest verification). Each check
//! exercises a foundation subsystem end to end on the user's device:
//! - **Background executor**: queue-to-start latency of a worker task.
//! - **Secret redaction**: the built-in redaction corpus.
//! - **Log pipeline**: a probe line containing a synthetic secret must reach
//!   the log ring *redacted*.
//! - **System clock**: wall-clock time is plausible (catches broken clocks).
//! - **Health probes** supplied by the composition root (for example the
//!   cryptography known-answer tests). Heavy probes run only in a full check.

use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use pd_core::Timestamp;
use pd_core::redact;
use pd_ports::{BoxFuture, Clock, HealthProbe, LogReader, ProbeCost, ProbeReport};

use crate::snapshot::{CheckResult, SelfCheckReport};

/// Maximum acceptable delay between requesting and starting background work.
pub const EXECUTOR_LATENCY_BUDGET_MS: u64 = 1_000;

/// 2024-01-01T00:00:00Z: any earlier wall clock is certainly wrong.
const PLAUSIBLE_EPOCH_MS: i64 = 1_704_067_200_000;

/// How much a self-check run covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelfCheckDepth {
    /// At every launch: built-in checks and light probes only.
    Startup,
    /// Asked for by the user: also heavy probes (real key derivation timing).
    Full,
}

/// Runs every check. Called on a worker, never on the UI thread.
pub async fn run(
    clock: &dyn Clock,
    logs: &dyn LogReader,
    probes: &[Arc<dyn HealthProbe>],
    depth: SelfCheckDepth,
    requested_at: Timestamp,
) -> SelfCheckReport {
    let started = clock.now();
    let mut checks = vec![
        executor_latency(requested_at, started),
        redaction(),
        log_pipeline(logs, started),
        system_clock(started),
    ];
    // One after another: probes may be heavy, and their order is the
    // order shown in Diagnostics.
    for p in probes
        .iter()
        .filter(|p| depth == SelfCheckDepth::Full || p.cost() == ProbeCost::Light)
    {
        checks.push(probe(p.as_ref()).await);
    }
    SelfCheckReport {
        checks,
        finished_at: clock.now(),
    }
}

fn executor_latency(requested_at: Timestamp, started: Timestamp) -> CheckResult {
    let ms = started.millis_since(requested_at);
    CheckResult {
        name: "Background executor",
        passed: ms <= EXECUTOR_LATENCY_BUDGET_MS,
        detail: format!("work started {ms} ms after request"),
    }
}

fn redaction() -> CheckResult {
    match redact::self_test() {
        Ok(n) => CheckResult {
            name: "Secret redaction",
            passed: true,
            detail: format!("{n} secret formats masked"),
        },
        Err(e) => CheckResult {
            name: "Secret redaction",
            passed: false,
            detail: e,
        },
    }
}

fn log_pipeline(logs: &dyn LogReader, now: Timestamp) -> CheckResult {
    const NAME: &str = "Log pipeline";
    let probe = format!("self-check-probe-{}", now.as_unix_millis());
    // Synthetic, never a real credential; built at runtime.
    let fake_secret = format!("pd-{:x}-probe", now.as_unix_millis().wrapping_mul(7919));
    tracing::info!(target: "pd::self_check", "{probe} password={fake_secret}");

    let records = logs.recent(64);
    let Some(record) = records.iter().rev().find(|r| r.text.contains(&probe)) else {
        return CheckResult {
            name: NAME,
            passed: false,
            detail: "probe line was not captured (logging not initialised)".to_owned(),
        };
    };
    if record.text.contains(&fake_secret) {
        return CheckResult {
            name: NAME,
            passed: false,
            detail: "a secret reached the log unredacted".to_owned(),
        };
    }
    CheckResult {
        name: NAME,
        passed: true,
        detail: format!(
            "captured and redacted ({} lines logged)",
            logs.total_written()
        ),
    }
}

fn system_clock(now: Timestamp) -> CheckResult {
    CheckResult {
        name: "System clock",
        passed: now.as_unix_millis() >= PLAUSIBLE_EPOCH_MS,
        detail: format!("{} ms since Unix epoch", now.as_unix_millis()),
    }
}

/// Runs one probe. A panicking probe is a failed check, not a crashed worker,
/// whether it panics while creating its future or while it runs.
async fn probe(probe: &dyn HealthProbe) -> CheckResult {
    let outcome = match catch_unwind(AssertUnwindSafe(|| probe.run())) {
        Ok(future) => CatchUnwind(future).await,
        Err(_) => Err(()),
    };
    match outcome {
        Ok(report) => CheckResult {
            name: probe.name(),
            passed: report.passed,
            detail: report.detail,
        },
        Err(()) => CheckResult {
            name: probe.name(),
            passed: false,
            detail: "the probe crashed".to_owned(),
        },
    }
}

/// Polls a probe's future, turning a panic during any poll into `Err`.
struct CatchUnwind<'a>(BoxFuture<'a, ProbeReport>);

impl Future for CatchUnwind<'_> {
    type Output = Result<ProbeReport, ()>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let inner = &mut self.get_mut().0;
        match catch_unwind(AssertUnwindSafe(|| inner.as_mut().poll(cx))) {
            Ok(Poll::Ready(report)) => Poll::Ready(Ok(report)),
            Ok(Poll::Pending) => Poll::Pending,
            Err(_) => Poll::Ready(Err(())),
        }
    }
}
