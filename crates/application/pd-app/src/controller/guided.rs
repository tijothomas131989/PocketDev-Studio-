//! The guided set-up (U3): Ubuntu, then the Linux foundation's items, into
//! one root file system, each item downloaded, checked, installed, checked,
//! configured and checked.
//!
//! Ubuntu's download, check and unpacking are the installer's (its job
//! shows the MB). Package items run `apt` in the guest; their download
//! size comes from `apt-get --print-uris`, and while a download or an
//! install runs, a second command reads the progress from the guest every
//! second (the size of apt's cache, the packages installed).
//!
//! A failed step's output goes to [`pd_install::diagnose`]: a known failure
//! gets its fix and the step runs again, at most
//! [`pd_install::MAX_FIXES`] times; anything else stops the set-up with the
//! end of the output, for Retry. Running the set-up again resumes it: an
//! item whose checks pass is not installed again.

use std::future::Future;
use std::pin::pin;
use std::sync::{Arc, PoisonError};
use std::task::Poll;
use std::time::Duration;

use pd_core::Route;
use pd_install::{
    CACHE_BYTES_SCRIPT, Diagnosis, EnvId, ItemKind, MAX_FIXES, SetupItem, StepKind, UBUNTU_ID,
    UPDATE_SCRIPT, all_installed_script, configure_script, diagnose, download_script,
    install_script, installed_count_script, parse_number, parse_print_uris, plan,
    print_uris_script, verify_configure_script,
};
use pd_ports::{
    CancellationToken, CommandSpec, ExecError, ExecutionEnvironment, Outcome, with_cancellation,
};

use super::{AppController, settings_of};
use crate::FirstRun;
use crate::snapshot::{AppSnapshot, GuidedItem, GuidedState, ItemStatus};

/// Longest one `apt` step may take on a slow phone and network.
const STEP_TIMEOUT: Duration = Duration::from_mins(45);
/// Longest a check or a progress probe may take.
const PROBE_TIMEOUT: Duration = Duration::from_mins(1);
/// Output kept per step; a failure shows its end.
const STEP_OUTPUT: usize = 256 << 10;
/// Characters of output kept with a failure.
const REASON_CHARS: usize = 400;

/// Why a step stopped the set-up.
enum Stop {
    Cancelled,
    Failed(String),
}

type StepResult = Result<String, Stop>;

/// The last `REASON_CHARS` characters of `text`, trimmed.
fn tail(text: &str) -> String {
    let text = text.trim();
    let start = text
        .char_indices()
        .rev()
        .nth(REASON_CHARS - 1)
        .map_or(0, |(i, _)| i);
    text[start..].trim().to_owned()
}

/// The line of a failed command's output that says what went wrong: the
/// last error line, else the last line, after the exit code.
fn headline(output: &str) -> String {
    let mut lines = output.lines().map(str::trim).filter(|l| !l.is_empty());
    let code = lines.next().unwrap_or_default();
    let rest: Vec<&str> = lines.collect();
    let telling = |l: &str| {
        let low = l.to_ascii_lowercase();
        l.starts_with("E:")
            || low.starts_with("error")
            || low.contains("error:")
            || low.contains("not found")
            || low.contains("no such file")
            || low.contains("cannot ")
            || low.contains("failed")
    };
    let line = rest
        .iter()
        .rev()
        .find(|l| telling(l))
        .or_else(|| rest.last())
        .copied()
        .unwrap_or_default();
    let line: String = line.chars().take(REASON_CHARS).collect();
    if line.is_empty() {
        code.to_owned()
    } else {
        format!("{line} ({code})")
    }
}

fn first_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or_default()
        .to_owned()
}

/// Runs `main` to completion while `side` runs alongside it; `side` is
/// dropped as soon as `main` is done.
async fn alongside<M: Future, S: Future<Output = ()>>(main: M, side: S) -> M::Output {
    let mut main = pin!(main);
    let mut side = pin!(side);
    let mut side_done = false;
    std::future::poll_fn(move |cx| {
        if let Poll::Ready(out) = main.as_mut().poll(cx) {
            return Poll::Ready(out);
        }
        if !side_done && side.as_mut().poll(cx).is_ready() {
            side_done = true;
        }
        Poll::Pending
    })
    .await
}

/// Returns `Pending` once, so whatever runs alongside gets a turn.
async fn yield_now() {
    let mut yielded = false;
    std::future::poll_fn(move |cx| {
        if yielded {
            Poll::Ready(())
        } else {
            yielded = true;
            cx.waker().wake_by_ref();
            Poll::Pending
        }
    })
    .await;
}

fn ubuntu_id() -> Option<EnvId> {
    EnvId::new(UBUNTU_ID).ok()
}

fn fresh_items() -> Vec<GuidedItem> {
    plan()
        .into_iter()
        .map(|i| GuidedItem {
            id: i.id,
            name: i.name,
            status: ItemStatus::Waiting,
            step: None,
            received: 0,
            total: None,
            files: 0,
            detail: String::new(),
            results: Vec::new(),
        })
        .collect()
}

/// Whether the guided set-up can run here, read from the snapshot.
pub(super) fn can_run(s: &AppSnapshot) -> bool {
    let envs = &s.environments;
    let ubuntu = |id: &EnvId| id.as_str() == UBUNTU_ID;
    envs.available
        && envs.can_open
        && (envs.offers.iter().any(|o| ubuntu(&o.id))
            || envs.installed.iter().any(|r| ubuntu(&r.id)))
}

impl AppController {
    fn guided_item(&self, index: usize, change: impl FnOnce(&mut GuidedItem)) {
        self.shared.update(|s| {
            if let Some(item) = s.guided.items.get_mut(index) {
                change(item);
            }
        });
    }

    fn guided_step(&self, index: usize, step: StepKind) {
        self.guided_item(index, |i| {
            i.status = ItemStatus::Running;
            i.step = Some(step);
            i.detail.clear();
        });
    }

    fn guided_result(&self, index: usize, step: StepKind, what: &str) {
        let line = if what.is_empty() {
            format!("✓ {}", step.label())
        } else {
            format!("✓ {}: {what}", step.label())
        };
        self.guided_item(index, |i| i.results.push(line));
    }

    /// Notes whether the set-up can run here; on a first run that has
    /// reached the set-up, starts it.
    pub(super) fn refresh_guided(&self) {
        let mut start = false;
        self.shared.update_if(|s| {
            let available = can_run(s);
            start = available
                && s.first_run == FirstRun::SetUp
                && s.guided.state == GuidedState::Idle
                && s.environments.loaded;
            let changed = s.guided.available != available;
            s.guided.available = available;
            changed
        });
        if start {
            self.start_guided();
        }
    }

    /// The first run leaves the permissions: on to the set-up.
    pub(super) fn after_permissions(&self) {
        self.refresh_guided();
    }

    /// Starts (or, after a failure, resumes) the guided set-up.
    pub(super) fn start_guided(&self) {
        let cancel = {
            let mut slot = self
                .shared
                .guided
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if slot.is_some() {
                tracing::info!(target: "pd::install", "the set-up is already running");
                return;
            }
            if !can_run(&self.shared.lock()) {
                tracing::warn!(target: "pd::install", "the set-up cannot run on this device");
                return;
            }
            let token = self.shared.ports.executor.shutdown_token().child_token();
            *slot = Some(token.clone());
            token
        };
        self.shared.update(|s| {
            s.guided.state = GuidedState::Running;
            s.guided.items = fresh_items();
        });
        tracing::info!(target: "pd::install", "guided set-up: starting");
        let this = self.clone();
        self.shared.ports.executor.spawn(
            "guided-setup",
            pd_ports::boxed(async move {
                let outcome = this.run_guided(&cancel).await;
                *this
                    .shared
                    .guided
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner) = None;
                this.finish_guided(outcome);
            }),
        );
    }

    pub(super) fn cancel_guided(&self) {
        if let Some(token) = &*self
            .shared
            .guided
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
        {
            tracing::info!(target: "pd::install", "guided set-up: cancelling");
            token.cancel();
        }
    }

    /// "Set up later": the first run ends; the set-up stays on Environments.
    pub(super) fn skip_guided(&self) {
        self.cancel_guided();
        self.end_first_run();
    }

    fn end_first_run(&self) {
        let mut save = None;
        self.shared.update_if(|s| {
            if s.first_run == FirstRun::Done {
                return false;
            }
            s.first_run = FirstRun::Done;
            s.route = Route::Home;
            save = Some(settings_of(s));
            true
        });
        if let Some(settings) = save {
            self.shared.save(Some(settings), None);
        }
    }

    fn finish_guided(&self, outcome: Result<(), Stop>) {
        let state = match outcome {
            Ok(()) => GuidedState::Done,
            Err(Stop::Cancelled) => GuidedState::Cancelled,
            Err(Stop::Failed(reason)) => {
                let s = self.shared.lock();
                let failed = s
                    .guided
                    .items
                    .iter()
                    .find(|i| i.status == ItemStatus::Failed);
                GuidedState::Failed {
                    item: failed.map_or_else(String::new, |i| i.name.to_owned()),
                    step: failed.and_then(|i| i.step).unwrap_or(StepKind::Download),
                    reason,
                }
            }
        };
        match &state {
            GuidedState::Done => tracing::info!(target: "pd::install", "guided set-up: done"),
            GuidedState::Cancelled => {
                tracing::info!(target: "pd::install", "guided set-up: cancelled");
            }
            GuidedState::Failed { item, step, reason } => tracing::warn!(
                target: "pd::install",
                "guided set-up: {item}: {}: {reason}",
                step.label()
            ),
            _ => {}
        }
        let done = state == GuidedState::Done;
        self.shared.update(|s| s.guided.state = state);
        if done {
            if let Some(id) = ubuntu_id() {
                let now = self.shared.ports.clock.now();
                if self.record_tools(&id, now) {
                    self.apply_default(false);
                    self.start_toolchain_scan();
                }
            }
            self.end_first_run();
        }
    }

    async fn run_guided(&self, cancel: &CancellationToken) -> Result<(), Stop> {
        let items = plan();
        let env = self.guided_system(0, &items[0], cancel).await?;
        for (index, item) in items.iter().enumerate().skip(1) {
            if let ItemKind::Packages(packages) = item.kind {
                self.guided_packages(index, item, packages, &*env, cancel)
                    .await?;
            }
        }
        Ok(())
    }

    /// Ubuntu: installed through the installer when it is not there yet,
    /// then checked and configured. Returns it, opened.
    async fn guided_system(
        &self,
        index: usize,
        item: &SetupItem,
        cancel: &CancellationToken,
    ) -> Result<Arc<dyn ExecutionEnvironment>, Stop> {
        let id = ubuntu_id().ok_or_else(|| Stop::Failed("no Ubuntu id".into()))?;
        let installed = self
            .shared
            .lock()
            .environments
            .installed
            .iter()
            .any(|r| r.id == id);
        if installed {
            self.guided_result(index, StepKind::Download, "already on this device");
        } else {
            self.guided_step(index, StepKind::Download);
            let request = super::environments::catalogue()
                .into_iter()
                .find(|r| r.id == id)
                .ok_or_else(|| {
                    self.guided_failed(index, "Ubuntu is not offered for this device");
                    Stop::Failed("Ubuntu is not offered for this device".into())
                })?;
            let size = request.artifact.size;
            self.guided_item(index, |i| i.total = size);
            let Some(install) = self.install_task(request, cancel.child_token()) else {
                self.guided_failed(index, "another installation of Ubuntu is running");
                return Err(Stop::Failed(
                    "another installation of Ubuntu is running".into(),
                ));
            };
            match install.await {
                Ok(()) => {}
                Err(_) if cancel.is_cancelled() => return Err(Stop::Cancelled),
                Err(reason) => {
                    self.guided_failed(index, &reason);
                    return Err(Stop::Failed(reason));
                }
            }
            self.guided_item(index, |i| i.received = i.total.unwrap_or(i.received));
            let mb = size.map(|b| format!("{:.1} MB", mb(b))).unwrap_or_default();
            self.guided_result(index, StepKind::Download, &mb);
            self.guided_result(
                index,
                StepKind::VerifyDownload,
                "SHA-256 matches the release",
            );
            self.guided_result(index, StepKind::Install, "unpacked");
        }
        let env = self.open_guest(&id).map_err(|reason| {
            self.guided_failed(index, &reason);
            Stop::Failed(reason)
        })?;
        self.guided_checks(index, item, &*env, cancel).await?;
        self.guided_configure(index, item, &*env, cancel).await?;
        // The package lists: every item after this one needs them.
        self.guided_item(index, |i| i.detail = "Downloading the package lists".into());
        self.run_step(index, &*env, UPDATE_SCRIPT, STEP_TIMEOUT, cancel)
            .await?;
        self.guided_done(index, ItemStatus::Done);
        Ok(env)
    }

    async fn guided_packages(
        &self,
        index: usize,
        item: &SetupItem,
        packages: &[&str],
        env: &dyn ExecutionEnvironment,
        cancel: &CancellationToken,
    ) -> Result<(), Stop> {
        // Resume: an item whose checks pass is set up already.
        if self.already_set_up(item, env, cancel).await? {
            self.guided_item(index, |i| {
                i.results.push("✓ Already set up".into());
            });
            self.guided_done(index, ItemStatus::AlreadyDone);
            return Ok(());
        }

        // Download, with the size apt reports.
        self.guided_step(index, StepKind::Download);
        let uris = self
            .run_step(
                index,
                env,
                &print_uris_script(packages),
                PROBE_TIMEOUT,
                cancel,
            )
            .await?;
        let (files, total) = parse_print_uris(&uris);
        self.guided_item(index, |i| {
            i.files = files;
            i.total = Some(total);
            i.received = 0;
        });
        let baseline = self
            .probe_number(env, "du -sb /var/cache/apt/archives 2>/dev/null | cut -f1")
            .await;
        let poll = self.poll_progress(index, env, CACHE_BYTES_SCRIPT.to_owned(), move |n, i| {
            i.received = n.saturating_sub(baseline.unwrap_or(n)).min(total);
        });
        alongside(
            self.run_step(index, env, &download_script(packages), STEP_TIMEOUT, cancel),
            poll,
        )
        .await?;
        self.guided_item(index, |i| i.received = total);
        self.guided_result(
            index,
            StepKind::Download,
            &format!("{files} files, {:.1} MB", mb(total)),
        );

        // Nothing left to download: apt checked every file it kept.
        self.guided_step(index, StepKind::VerifyDownload);
        let left = self
            .run_step(
                index,
                env,
                &print_uris_script(packages),
                PROBE_TIMEOUT,
                cancel,
            )
            .await?;
        let (missing, _) = parse_print_uris(&left);
        if missing > 0 {
            let reason = format!("{missing} files are still missing after the download");
            self.guided_failed(index, &reason);
            return Err(Stop::Failed(reason));
        }
        self.guided_result(
            index,
            StepKind::VerifyDownload,
            "signatures and hashes checked by apt",
        );

        // Install, counting the packages as they land.
        self.guided_step(index, StepKind::Install);
        let wanted = packages.len() as u64;
        let poll = self.poll_progress(index, env, installed_count_script(packages), move |n, i| {
            i.detail = format!("{} of {wanted} packages installed", n.min(wanted));
        });
        alongside(
            self.run_step(index, env, &install_script(packages), STEP_TIMEOUT, cancel),
            poll,
        )
        .await?;
        self.guided_result(index, StepKind::Install, &packages.join(", "));

        self.guided_checks(index, item, env, cancel).await?;
        self.guided_configure(index, item, env, cancel).await?;
        self.guided_done(index, ItemStatus::Done);
        Ok(())
    }

    /// Runs the item's checks one by one; each must pass.
    async fn guided_checks(
        &self,
        index: usize,
        item: &SetupItem,
        env: &dyn ExecutionEnvironment,
        cancel: &CancellationToken,
    ) -> Result<(), Stop> {
        self.guided_step(index, StepKind::VerifyInstall);
        let mut found = Vec::new();
        for check in item.checks {
            let out = self
                .run_step(index, env, check.script, PROBE_TIMEOUT, cancel)
                .await?;
            let line = first_line(&out);
            self.guided_item(index, |i| i.detail.clone_from(&line));
            found.push(if line.is_empty() {
                check.label.to_owned()
            } else {
                line
            });
        }
        self.guided_result(index, StepKind::VerifyInstall, &found.join(" · "));
        Ok(())
    }

    async fn guided_configure(
        &self,
        index: usize,
        item: &SetupItem,
        env: &dyn ExecutionEnvironment,
        cancel: &CancellationToken,
    ) -> Result<(), Stop> {
        self.guided_step(index, StepKind::Configure);
        self.run_step(index, env, &configure_script(item), PROBE_TIMEOUT, cancel)
            .await?;
        self.guided_result(index, StepKind::Configure, &item.profile_path());
        self.guided_step(index, StepKind::VerifyConfigure);
        self.run_step(
            index,
            env,
            &verify_configure_script(item),
            PROBE_TIMEOUT,
            cancel,
        )
        .await?;
        self.guided_result(index, StepKind::VerifyConfigure, "a new login sees it");
        Ok(())
    }

    /// Whether every check of `item` passes already (nothing is retried).
    async fn already_set_up(
        &self,
        item: &SetupItem,
        env: &dyn ExecutionEnvironment,
        cancel: &CancellationToken,
    ) -> Result<bool, Stop> {
        let mut script = vec![all_installed_script(item.packages())];
        script.extend(
            item.checks
                .iter()
                .map(|c| format!("( {} ) >/dev/null 2>&1", c.script)),
        );
        script.push(verify_configure_script(item));
        let mut spec = CommandSpec::new("sh", &["-c", &script.join(" && ")]);
        spec.timeout = PROBE_TIMEOUT;
        match env.run(spec, cancel.child_token()).await {
            Ok(out) => Ok(out.success()),
            Err(ExecError::Cancelled) => Err(Stop::Cancelled),
            Err(_) => Ok(false),
        }
    }

    fn guided_failed(&self, index: usize, reason: &str) {
        let reason = reason.to_owned();
        self.guided_item(index, |i| {
            i.status = ItemStatus::Failed;
            i.detail = reason;
        });
    }

    fn guided_done(&self, index: usize, status: ItemStatus) {
        self.guided_item(index, |i| {
            i.status = status;
            i.step = None;
            i.detail.clear();
        });
    }

    /// Runs one script; on a known failure, its fix and the script again
    /// (at most [`MAX_FIXES`] fixes). The output on success.
    async fn run_step(
        &self,
        index: usize,
        env: &dyn ExecutionEnvironment,
        script: &str,
        timeout: Duration,
        cancel: &CancellationToken,
    ) -> StepResult {
        let mut fixes = 0;
        loop {
            let mut spec = CommandSpec::new("sh", &["-c", script]);
            spec.timeout = timeout;
            spec.max_output = STEP_OUTPUT;
            let output = match env.run(spec, cancel.child_token()).await {
                Ok(out) if out.success() => {
                    return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
                }
                Ok(out) => {
                    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
                    text.push('\n');
                    text.push_str(&String::from_utf8_lossy(&out.stderr));
                    let code = out
                        .code
                        .map_or_else(|| "it was stopped".to_owned(), |c| format!("exit code {c}"));
                    format!("{code}\n{text}")
                }
                Err(ExecError::Cancelled) => return Err(Stop::Cancelled),
                Err(e) => e.to_string(),
            };
            let reason = match diagnose(&output) {
                Diagnosis::Fix(fix) if fixes < MAX_FIXES => {
                    fixes += 1;
                    tracing::warn!(
                        target: "pd::install",
                        "guided set-up: {}; trying a fix ({fixes} of {MAX_FIXES}): {}",
                        first_line(&tail(&output)),
                        fix.label
                    );
                    self.guided_item(index, |i| {
                        i.detail = format!("{}…", fix.label);
                        i.results.push(format!("↻ {}", fix.label));
                    });
                    if !fix.script.is_empty() {
                        let mut spec = CommandSpec::new("sh", &["-c", fix.script]);
                        spec.timeout = STEP_TIMEOUT;
                        match env.run(spec, cancel.child_token()).await {
                            Err(ExecError::Cancelled) => return Err(Stop::Cancelled),
                            Ok(out) if !out.success() => tracing::warn!(
                                target: "pd::install",
                                "guided set-up: the fix failed: {}",
                                tail(&String::from_utf8_lossy(&out.stderr))
                            ),
                            _ => {}
                        }
                    }
                    continue;
                }
                Diagnosis::Stop(message) => message,
                _ => headline(&output),
            };
            tracing::warn!(target: "pd::install", "guided set-up: {reason}\n{}", tail(&output));
            self.guided_failed(index, &reason);
            return Err(Stop::Failed(reason));
        }
    }

    /// The number a probe prints, or `None`.
    async fn probe_number(&self, env: &dyn ExecutionEnvironment, script: &str) -> Option<u64> {
        let mut spec = CommandSpec::new("sh", &["-c", script]);
        spec.timeout = PROBE_TIMEOUT;
        let token = self.shared.ports.executor.shutdown_token().child_token();
        let out = env.run(spec, token).await.ok()?;
        parse_number(&String::from_utf8_lossy(&out.stdout))
    }

    /// Runs `script` again and again (it pauses itself), giving each number
    /// it prints to `apply`. Ends when dropped, or when the probe fails.
    async fn poll_progress(
        &self,
        index: usize,
        env: &dyn ExecutionEnvironment,
        script: String,
        apply: impl Fn(u64, &mut GuidedItem),
    ) {
        let stop = self.shared.ports.executor.shutdown_token().child_token();
        loop {
            let probe = self.probe_number(env, &script);
            match with_cancellation(probe, &stop).await {
                Outcome::Completed(Some(n)) => self.guided_item(index, |i| apply(n, i)),
                Outcome::Completed(None) | Outcome::Cancelled => return,
            }
            // Let the step run between probes, even if a probe answers at
            // once.
            yield_now().await;
        }
    }
}

/// Bytes as decimal megabytes.
#[allow(clippy::cast_precision_loss)] // a rounded size for people
fn mb(bytes: u64) -> f64 {
    bytes as f64 / 1_000_000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failure_keeps_the_end_of_the_output() {
        let long = format!("{}END", "x".repeat(2000));
        let t = tail(&long);
        assert!(t.ends_with("END") && t.len() <= REASON_CHARS);
        assert_eq!(first_line("\n  gcc 13\nmore"), "gcc 13");
        let node = "exit code 1\nnode:internal/modules/cjs/loader:1137\n  throw err;\n  ^\n\nError: Cannot find module '/usr/bin/npm'\n    at Module._load\n}\n\nNode.js v18.19.1";
        assert_eq!(
            headline(node),
            "Error: Cannot find module '/usr/bin/npm' (exit code 1)"
        );
        assert_eq!(
            headline("exit code 100\nReading...\nE: Unable to locate package x\n"),
            "E: Unable to locate package x (exit code 100)"
        );
        assert_eq!(headline("exit code 2\nfoo\nbar"), "bar (exit code 2)");
        assert_eq!(headline("exit code 2\n"), "exit code 2");
    }
}
