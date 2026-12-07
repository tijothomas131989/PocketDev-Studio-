//! The one installation state machine.
//!
//! ```text
//! Queued → Downloading ⟲ → Verifying → Extracting ⟲ → Committing → Installed
//!              ↑______________|  (a resumed download that fails the check
//!                                 is fetched once more from the start)
//! any step → Failed { step, reason, rolled_back } | Cancelled { step }
//! ```
//!
//! [`Progress::apply`] refuses every other change: an installer that skips
//! verification, or reports progress after failing, is a bug, and is
//! stopped where it happens instead of installing something unverified.

use std::fmt;

/// The four steps of every installation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    Download,
    Verify,
    Extract,
    Commit,
}

impl fmt::Display for Step {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Download => "download",
            Self::Verify => "verify",
            Self::Extract => "unpack",
            Self::Commit => "commit",
        })
    }
}

/// Where an installation is.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case", tag = "phase")]
pub enum Phase {
    Queued,
    Downloading {
        received: u64,
        total: Option<u64>,
        /// Bytes already there from an earlier, interrupted attempt.
        resumed_from: u64,
    },
    Verifying,
    Extracting {
        entries: u64,
        bytes: u64,
    },
    Committing,
    Installed,
    Failed {
        step: Step,
        reason: String,
        /// Everything this attempt changed was undone (the previous
        /// version, if any, is still in place).
        rolled_back: bool,
    },
    Cancelled {
        step: Step,
    },
}

impl Phase {
    /// The step this phase belongs to; `None` once finished.
    #[must_use]
    pub const fn step(&self) -> Option<Step> {
        match self {
            Self::Queued | Self::Downloading { .. } => Some(Step::Download),
            Self::Verifying => Some(Step::Verify),
            Self::Extracting { .. } => Some(Step::Extract),
            Self::Committing => Some(Step::Commit),
            Self::Installed | Self::Failed { .. } | Self::Cancelled { .. } => None,
        }
    }

    #[must_use]
    pub const fn is_finished(&self) -> bool {
        self.step().is_none()
    }
}

/// A change [`Progress::apply`] refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("illegal installer transition: {from:?} → {to:?}")]
pub struct IllegalTransition {
    pub from: Phase,
    pub to: Phase,
}

/// One installation's phase, changed only through [`Progress::apply`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Progress {
    phase: Phase,
    /// The download already started over once.
    restarted: bool,
}

impl Default for Progress {
    fn default() -> Self {
        Self::new()
    }
}

impl Progress {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            phase: Phase::Queued,
            restarted: false,
        }
    }

    #[must_use]
    pub const fn phase(&self) -> &Phase {
        &self.phase
    }

    /// Moves to `next` if the state machine allows it.
    ///
    /// # Errors
    /// The refused change; the phase is unchanged.
    pub fn apply(&mut self, next: Phase) -> Result<(), IllegalTransition> {
        use Phase as P;
        let ok = match (&self.phase, &next) {
            (P::Queued, P::Downloading { .. })
            | (
                P::Verifying,
                P::Extracting {
                    entries: 0,
                    bytes: 0,
                },
            )
            | (P::Extracting { .. }, P::Committing)
            | (P::Committing, P::Installed) => true,
            (
                P::Downloading {
                    received: before,
                    total: t0,
                    ..
                },
                P::Downloading {
                    received, total, ..
                },
            ) => {
                // Forward only, unless the server ignored the resume
                // request and the file starts over (the one restart).
                (*received >= *before && (t0.is_none() || total == t0))
                    || (*received == 0 && !self.restarted)
            }
            (
                P::Downloading {
                    received, total, ..
                },
                P::Verifying,
            ) => total.is_none_or(|t| *received == t),
            (P::Verifying, P::Downloading { received: 0, .. }) => !self.restarted,
            (
                P::Extracting {
                    entries: e0,
                    bytes: b0,
                },
                P::Extracting { entries, bytes },
            ) => entries >= e0 && bytes >= b0,
            (from, P::Failed { step, .. } | P::Cancelled { step }) => from.step() == Some(*step),
            _ => false,
        };
        if !ok {
            return Err(IllegalTransition {
                from: self.phase.clone(),
                to: next,
            });
        }
        let restart = match (&self.phase, &next) {
            (P::Verifying, P::Downloading { .. }) => true,
            (
                P::Downloading {
                    received: before, ..
                },
                P::Downloading { received: 0, .. },
            ) => *before > 0,
            _ => false,
        };
        self.restarted |= restart;
        self.phase = next;
        Ok(())
    }
}
