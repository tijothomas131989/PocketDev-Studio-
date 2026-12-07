//! Setting up the developer tools in an installed environment (Stage 6):
//! the Linux foundation's steps run one after the other in the guest, as
//! root, through its launcher. When they succeed, the guest becomes the
//! environment the Runtime Manager scans, so its toolchains are listed.

use std::sync::PoisonError;
use std::time::Duration;

use pd_install::{EnvId, SetupStep, foundation_steps};
use pd_ports::{CancellationToken, CommandSpec, ExecError, ExecutionEnvironment, boxed};

use super::AppController;
use crate::snapshot::{SetupJob, SetupState};

/// Longest one step may take: the install step downloads about 100 MB
/// and unpacks it through proot, which is slow on a phone.
pub const STEP_TIMEOUT: Duration = Duration::from_mins(30);
/// Output kept per step and stream; a failure shows its end.
const STEP_OUTPUT: usize = 256 << 10;
/// Characters of output shown with a failure.
const REASON_CHARS: usize = 400;

/// The last lines of a failed step's output, for the user.
fn reason(code: Option<i32>, stdout: &[u8], stderr: &[u8]) -> String {
    let err = String::from_utf8_lossy(stderr);
    let out = String::from_utf8_lossy(stdout);
    let text = if err.trim().is_empty() { out } else { err };
    let text = text.trim();
    let start = text
        .char_indices()
        .rev()
        .nth(REASON_CHARS - 1)
        .map_or(0, |(i, _)| i);
    let tail = text[start..].trim();
    let exit = code.map_or_else(|| "it was stopped".to_owned(), |c| format!("exit code {c}"));
    if tail.is_empty() {
        exit
    } else {
        format!("{exit}: {tail}")
    }
}

impl AppController {
    fn set_setup(&self, id: &EnvId, state: SetupState) {
        let id = id.clone();
        self.shared.update(move |s| {
            let setups = &mut s.environments.setups;
            match setups.iter_mut().find(|j| j.id == id) {
                Some(job) => job.state = state,
                None => setups.push(SetupJob { id, state }),
            }
        });
    }

    pub(super) fn start_setup(&self, id: &EnvId) {
        {
            let state = self.shared.lock();
            let envs = &state.environments;
            let installing = envs
                .jobs
                .iter()
                .any(|j| &j.id == id && j.phase.step().is_some());
            if installing {
                tracing::info!(target: "pd::install", "{id}: not set up while it is being installed");
                return;
            }
        }
        let cancel = {
            let mut setups = self
                .shared
                .setups
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if setups.contains_key(id) {
                tracing::info!(target: "pd::install", "{id} is already being set up");
                return;
            }
            let token = self.shared.ports.executor.shutdown_token().child_token();
            setups.insert(id.clone(), token.clone());
            token
        };
        let steps = foundation_steps();
        let of = steps.len();
        self.set_setup(
            id,
            SetupState::Running {
                step: 1,
                of,
                label: "Opening the environment".into(),
            },
        );
        let env = match self.open_guest(id) {
            Ok(env) => env,
            Err(reason) => {
                self.shared
                    .setups
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .remove(id);
                self.set_setup(
                    id,
                    SetupState::Failed {
                        label: "Opening the environment".into(),
                        reason,
                    },
                );
                return;
            }
        };
        tracing::info!(target: "pd::install", "setting up the developer tools in {id}");
        let this = self.clone();
        let id = id.clone();
        self.shared.ports.executor.spawn(
            "setup",
            boxed(async move {
                let outcome = this.run_steps(&id, &*env, steps, &cancel).await;
                this.shared
                    .setups
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .remove(&id);
                let done = outcome == SetupState::Done;
                match &outcome {
                    SetupState::Done => {
                        tracing::info!(target: "pd::install", "{id}: developer tools set up");
                    }
                    SetupState::Cancelled => {
                        tracing::info!(target: "pd::install", "{id}: set-up cancelled");
                    }
                    _ => {}
                }
                this.set_setup(&id, outcome);
                if done {
                    let now = this.shared.ports.clock.now();
                    if this.record_tools(&id, now) {
                        // The default: its toolchains are what the
                        // developer uses now (a first set-up makes it so).
                        this.apply_default(false);
                        this.start_toolchain_scan();
                    }
                }
            }),
        );
    }

    /// Runs `steps` in `env`, reporting each; the set-up's final state.
    async fn run_steps(
        &self,
        id: &EnvId,
        env: &dyn ExecutionEnvironment,
        steps: Vec<SetupStep>,
        cancel: &CancellationToken,
    ) -> SetupState {
        let of = steps.len();
        for (i, step) in steps.into_iter().enumerate() {
            self.set_setup(
                id,
                SetupState::Running {
                    step: i + 1,
                    of,
                    label: step.label.clone(),
                },
            );
            let mut spec = CommandSpec::new("sh", &["-c", &step.script]);
            spec.timeout = STEP_TIMEOUT;
            spec.max_output = STEP_OUTPUT;
            let failed = match env.run(spec, cancel.child_token()).await {
                Ok(out) if out.success() => continue,
                Ok(out) => reason(out.code, &out.stdout, &out.stderr),
                Err(ExecError::Cancelled) => return SetupState::Cancelled,
                Err(e) => e.to_string(),
            };
            tracing::warn!(target: "pd::install", "{id}: {}: {failed}", step.label);
            return SetupState::Failed {
                label: step.label,
                reason: failed,
            };
        }
        SetupState::Done
    }

    pub(super) fn cancel_setup(&self, id: &EnvId) {
        if let Some(token) = self
            .shared
            .setups
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(id)
        {
            tracing::info!(target: "pd::install", "cancelling the set-up of {id}");
            token.cancel();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failure_shows_the_end_of_what_went_wrong() {
        assert_eq!(
            reason(Some(100), b"", b"E: Unable to locate package nope\n"),
            "exit code 100: E: Unable to locate package nope"
        );
        assert_eq!(reason(None, b"", b""), "it was stopped");
        let long = format!("{}END", "x".repeat(2000));
        let r = reason(Some(1), long.as_bytes(), b" \n");
        assert!(r.ends_with("END") && r.len() < 450, "{r}");
    }
}
