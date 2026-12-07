//! The Runtime Manager's scan: which toolchains an environment has, and
//! their versions.
//!
//! Each toolchain's probes ([`pd_toolchain::CATALOGUE`]) run as commands in
//! the attached `ExecutionEnvironment`, a few at a time, each with a short
//! timeout and a small output limit. A program that is not there is
//! "missing"; one that is there but misbehaves is "failed", with the reason.
//! If the environment itself fails (a gateway that is unreachable), the scan
//! stops and says so, instead of reporting every toolchain as missing.

use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use pd_core::Timestamp;
use pd_ports::{CancellationToken, CommandSpec, ExecError, ExecutionEnvironment};
use pd_session::EnvironmentKind;
use pd_toolchain::{CATALOGUE, Category, Detection, Toolchain};

/// Longest a probe may run.
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(10);
/// Output kept per probe and stream.
pub const PROBE_OUTPUT: usize = 4096;
/// Probes running at once (the gateway serves a limited number of
/// connections, and a terminal may hold some).
pub const PARALLEL: usize = 4;

/// One toolchain, as scanned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolchainStatus {
    pub id: &'static str,
    pub name: &'static str,
    pub category: Category,
    pub detection: Detection,
}

/// A finished scan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolchainScan {
    /// What the environment calls itself, and where it is ("bash, this device").
    pub environment: String,
    /// Where it is, without names (for reports).
    pub kind: EnvironmentKind,
    pub finished_at: Timestamp,
    pub elapsed: Duration,
    /// In catalogue order.
    pub toolchains: Vec<ToolchainStatus>,
}

impl ToolchainScan {
    #[must_use]
    pub fn found(&self) -> usize {
        self.toolchains
            .iter()
            .filter(|t| t.detection.is_found())
            .count()
    }
}

/// The Runtime Manager's state, for the UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolchainState {
    /// No environment can run programs here (iOS, or the web without a
    /// gateway).
    NoEnvironment,
    NotScanned,
    Scanning {
        environment: String,
    },
    Done(ToolchainScan),
    /// The environment failed under the scan.
    Failed {
        environment: String,
        reason: String,
    },
}

/// Runs one toolchain's probes until one answers. `Err` when the
/// environment itself failed.
async fn detect(
    env: &dyn ExecutionEnvironment,
    toolchain: &Toolchain,
    cancel: &CancellationToken,
) -> Result<Detection, String> {
    let mut failure = None;
    for probe in toolchain.probes {
        let mut spec = CommandSpec::new(probe.program, probe.args);
        spec.timeout = PROBE_TIMEOUT;
        spec.max_output = PROBE_OUTPUT;
        match env.run(spec, cancel.child_token()).await {
            Ok(out) => match toolchain.interpret(probe.program, out.code, &out.stdout, &out.stderr)
            {
                found @ Detection::Found { .. } => return Ok(found),
                Detection::Failed(why) => {
                    failure.get_or_insert(why);
                }
                Detection::Missing => {}
            },
            // Not there: try the next name.
            Err(ExecError::Spawn(_)) => {}
            Err(ExecError::TimedOut(t)) => {
                failure.get_or_insert(format!(
                    "{} did not answer within {} s",
                    probe.program,
                    t.as_secs()
                ));
            }
            Err(ExecError::Cancelled) => return Err("the scan was cancelled".into()),
            Err(e @ (ExecError::Unsupported(_) | ExecError::Environment(_))) => {
                return Err(e.to_string());
            }
        }
    }
    Ok(failure.map_or(Detection::Missing, Detection::Failed))
}

/// A boxed future (`Send` except on the web).
#[cfg(target_arch = "wasm32")]
type Pinned<'a, T> = Pin<Box<dyn Future<Output = T> + 'a>>;
#[cfg(not(target_arch = "wasm32"))]
type Pinned<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Polls futures together; outputs in input order.
struct Join<'a, T> {
    futures: Vec<Option<Pinned<'a, T>>>,
    outputs: Vec<Option<T>>,
}

impl<T> Unpin for Join<'_, T> {}

impl<T> Future for Join<'_, T> {
    type Output = Vec<T>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Vec<T>> {
        let this = &mut *self;
        let mut pending = false;
        for (slot, out) in this.futures.iter_mut().zip(this.outputs.iter_mut()) {
            if let Some(f) = slot {
                match f.as_mut().poll(cx) {
                    Poll::Ready(v) => {
                        *out = Some(v);
                        *slot = None;
                    }
                    Poll::Pending => pending = true,
                }
            }
        }
        if pending {
            Poll::Pending
        } else {
            Poll::Ready(this.outputs.iter_mut().filter_map(Option::take).collect())
        }
    }
}

fn join<T>(futures: Vec<Pinned<'_, T>>) -> Join<'_, T> {
    let n = futures.len();
    Join {
        futures: futures.into_iter().map(Some).collect(),
        outputs: (0..n).map(|_| None).collect(),
    }
}

/// Scans every toolchain in [`CATALOGUE`], [`PARALLEL`] at a time.
///
/// # Errors
/// When the environment fails under the scan (the reason, for the user).
pub async fn scan(
    env: &dyn ExecutionEnvironment,
    cancel: &CancellationToken,
) -> Result<Vec<ToolchainStatus>, String> {
    let mut statuses = Vec::with_capacity(CATALOGUE.len());
    for group in CATALOGUE.chunks(PARALLEL) {
        let futures: Vec<Pinned<'_, Result<Detection, String>>> = group
            .iter()
            .map(|t| -> Pinned<'_, _> { Box::pin(detect(env, t, cancel)) })
            .collect();
        for (toolchain, detection) in group.iter().zip(join(futures).await) {
            statuses.push(ToolchainStatus {
                id: toolchain.id,
                name: toolchain.name,
                category: toolchain.category,
                detection: detection?,
            });
        }
    }
    Ok(statuses)
}

#[cfg(test)]
mod tests;
