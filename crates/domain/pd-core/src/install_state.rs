//! The universal resumable installation state machine.
//!
//! Every installable component (PRoot, Ubuntu, languages, SDKs, AI models,
//! agents, MCP servers, RE tools) moves through these states. This is
//! Universal Architecture Rule 2 of the roadmap. The rules live in exactly one
//! place, [`InstallState::can_transition_to`], so no installer can invent its
//! own lifecycle.
//!
//! Happy path:
//! `Unknown → Checking → CompatibilityCheck → DependencyCheck → Planning →
//!  WaitingForApproval → Downloading → VerifyingDownload → Installing →
//!  Configuring → VerifyingInstallation → Ready`
//!
//! Failure and recovery states: `Failed`, `Cancelled`, `PartiallyInstalled`,
//! `Incompatible`, `RecoveryRequired`.

use std::fmt;

use crate::error::{ErrorKind, PdError};

/// Lifecycle state of one installable component.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum InstallState {
    Unknown,
    Checking,
    CompatibilityCheck,
    DependencyCheck,
    Planning,
    WaitingForApproval,
    Downloading,
    VerifyingDownload,
    Installing,
    Configuring,
    VerifyingInstallation,
    Ready,
    Failed,
    Cancelled,
    PartiallyInstalled,
    Incompatible,
    RecoveryRequired,
}

/// The ordered happy path; index = progress step.
const HAPPY_PATH: [InstallState; 12] = [
    InstallState::Unknown,
    InstallState::Checking,
    InstallState::CompatibilityCheck,
    InstallState::DependencyCheck,
    InstallState::Planning,
    InstallState::WaitingForApproval,
    InstallState::Downloading,
    InstallState::VerifyingDownload,
    InstallState::Installing,
    InstallState::Configuring,
    InstallState::VerifyingInstallation,
    InstallState::Ready,
];

/// Rejected transition; converts into a [`PdError`] of kind `Conflict`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("illegal install state transition {from} -> {to}")]
pub struct TransitionError {
    pub from: InstallState,
    pub to: InstallState,
}

impl From<TransitionError> for PdError {
    fn from(e: TransitionError) -> Self {
        PdError::new(ErrorKind::Conflict, e.to_string())
    }
}

impl InstallState {
    /// Every state, in declaration order (for exhaustive tests and UIs).
    pub const ALL: [Self; 17] = [
        Self::Unknown,
        Self::Checking,
        Self::CompatibilityCheck,
        Self::DependencyCheck,
        Self::Planning,
        Self::WaitingForApproval,
        Self::Downloading,
        Self::VerifyingDownload,
        Self::Installing,
        Self::Configuring,
        Self::VerifyingInstallation,
        Self::Ready,
        Self::Failed,
        Self::Cancelled,
        Self::PartiallyInstalled,
        Self::Incompatible,
        Self::RecoveryRequired,
    ];

    /// Stable identifier, identical to the serialized form.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "UNKNOWN",
            Self::Checking => "CHECKING",
            Self::CompatibilityCheck => "COMPATIBILITY_CHECK",
            Self::DependencyCheck => "DEPENDENCY_CHECK",
            Self::Planning => "PLANNING",
            Self::WaitingForApproval => "WAITING_FOR_APPROVAL",
            Self::Downloading => "DOWNLOADING",
            Self::VerifyingDownload => "VERIFYING_DOWNLOAD",
            Self::Installing => "INSTALLING",
            Self::Configuring => "CONFIGURING",
            Self::VerifyingInstallation => "VERIFYING_INSTALLATION",
            Self::Ready => "READY",
            Self::Failed => "FAILED",
            Self::Cancelled => "CANCELLED",
            Self::PartiallyInstalled => "PARTIALLY_INSTALLED",
            Self::Incompatible => "INCOMPATIBLE",
            Self::RecoveryRequired => "RECOVERY_REQUIRED",
        }
    }

    /// True while work is in progress (a worker task owns the component).
    #[must_use]
    pub const fn is_active(self) -> bool {
        matches!(
            self,
            Self::Checking
                | Self::CompatibilityCheck
                | Self::DependencyCheck
                | Self::Planning
                | Self::Downloading
                | Self::VerifyingDownload
                | Self::Installing
                | Self::Configuring
                | Self::VerifyingInstallation
        )
    }

    /// True for the five failure and recovery states.
    #[must_use]
    pub const fn is_failure(self) -> bool {
        matches!(
            self,
            Self::Failed
                | Self::Cancelled
                | Self::PartiallyInstalled
                | Self::Incompatible
                | Self::RecoveryRequired
        )
    }

    /// True once files may exist on disk; an interruption from here on leaves
    /// a partial install that must be reconciled.
    #[must_use]
    pub const fn touches_disk(self) -> bool {
        matches!(
            self,
            Self::Installing | Self::Configuring | Self::VerifyingInstallation
        )
    }

    /// `(step, total)` along the happy path, or `None` for failure states.
    /// Used for progress indicators; `total` is the index of `Ready`.
    #[must_use]
    pub fn progress(self) -> Option<(usize, usize)> {
        HAPPY_PATH
            .iter()
            .position(|s| *s == self)
            .map(|i| (i, HAPPY_PATH.len() - 1))
    }

    /// The next happy-path state, if any.
    #[must_use]
    pub fn next_on_happy_path(self) -> Option<Self> {
        let i = HAPPY_PATH.iter().position(|s| *s == self)?;
        HAPPY_PATH.get(i + 1).copied()
    }

    /// The single authoritative transition rule.
    #[must_use]
    pub fn can_transition_to(self, to: Self) -> bool {
        use InstallState as S;

        // 1. One step forward along the happy path.
        if self.next_on_happy_path() == Some(to) {
            return true;
        }
        // 2. Branches out of the happy path.
        let branch = matches!(
            (self, to),
            (S::CompatibilityCheck, S::Incompatible) | (S::WaitingForApproval, S::Cancelled)
        );
        // 3. Any active state can fail or be cancelled.
        let abort = matches!(to, S::Failed | S::Cancelled) && self.is_active();
        // 4. Interruption after files reached disk (crash, kill, power loss).
        let interrupted = to == S::PartiallyInstalled && self.touches_disk();
        // 5. Recovery paths.
        let recovery = matches!(
            (self, to),
            (S::Failed | S::PartiallyInstalled, S::RecoveryRequired)
                | (S::RecoveryRequired, S::Failed)
        );
        // 6. Re-check: retry after failure, re-verify/update/repair a ready
        //    component, or re-evaluate after the environment changed.
        let recheck = to == S::Checking
            && matches!(
                self,
                S::Ready
                    | S::Failed
                    | S::Cancelled
                    | S::PartiallyInstalled
                    | S::Incompatible
                    | S::RecoveryRequired
            );
        branch || abort || interrupted || recovery || recheck
    }

    /// Validated transition.
    pub fn transition_to(self, to: Self) -> Result<Self, TransitionError> {
        if self.can_transition_to(to) {
            Ok(to)
        } else {
            Err(TransitionError { from: self, to })
        }
    }
}

impl fmt::Display for InstallState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeSet, HashSet, VecDeque};

    use super::InstallState as S;
    use super::*;

    /// The complete allowed transition set, written out by hand. If the rule
    /// function and this table ever disagree, the test fails: the state
    /// machine can only change deliberately, in two places.
    fn expected_edges() -> BTreeSet<(&'static str, &'static str)> {
        let mut e = BTreeSet::new();
        for w in HAPPY_PATH.windows(2) {
            e.insert((w[0].as_str(), w[1].as_str()));
        }
        for s in S::ALL.into_iter().filter(|s| s.is_active()) {
            e.insert((s.as_str(), "FAILED"));
            e.insert((s.as_str(), "CANCELLED"));
        }
        for s in [S::Installing, S::Configuring, S::VerifyingInstallation] {
            e.insert((s.as_str(), "PARTIALLY_INSTALLED"));
        }
        for (a, b) in [
            ("COMPATIBILITY_CHECK", "INCOMPATIBLE"),
            ("WAITING_FOR_APPROVAL", "CANCELLED"),
            ("FAILED", "RECOVERY_REQUIRED"),
            ("PARTIALLY_INSTALLED", "RECOVERY_REQUIRED"),
            ("RECOVERY_REQUIRED", "FAILED"),
            ("READY", "CHECKING"),
            ("FAILED", "CHECKING"),
            ("CANCELLED", "CHECKING"),
            ("PARTIALLY_INSTALLED", "CHECKING"),
            ("INCOMPATIBLE", "CHECKING"),
            ("RECOVERY_REQUIRED", "CHECKING"),
        ] {
            e.insert((a, b));
        }
        e
    }

    #[test]
    fn transition_table_matches_specification_exactly() {
        let actual: BTreeSet<_> = S::ALL
            .iter()
            .flat_map(|a| S::ALL.iter().map(move |b| (*a, *b)))
            .filter(|(a, b)| a.can_transition_to(*b))
            .map(|(a, b)| (a.as_str(), b.as_str()))
            .collect();
        assert_eq!(actual, expected_edges());
    }

    #[test]
    fn happy_path_reaches_ready() -> Result<(), TransitionError> {
        let mut s = S::Unknown;
        while let Some(next) = s.next_on_happy_path() {
            s = s.transition_to(next)?;
        }
        assert_eq!(s, S::Ready);
        Ok(())
    }

    #[test]
    fn no_shortcuts_to_ready() {
        // Ready is reachable only from VerifyingInstallation: a component can
        // never be marked ready without verification.
        let sources: Vec<_> = S::ALL
            .into_iter()
            .filter(|s| s.can_transition_to(S::Ready))
            .collect();
        assert_eq!(sources, vec![S::VerifyingInstallation]);
    }

    #[test]
    fn downloads_require_approval() {
        let sources: Vec<_> = S::ALL
            .into_iter()
            .filter(|s| s.can_transition_to(S::Downloading))
            .collect();
        assert_eq!(sources, vec![S::WaitingForApproval]);
    }

    #[test]
    fn every_state_can_reach_checking_again() {
        // No dead ends: from any state there is a path back to Checking.
        for start in S::ALL {
            let mut seen = HashSet::from([start]);
            let mut queue = VecDeque::from([start]);
            let mut found = start == S::Checking;
            while let Some(cur) = queue.pop_front() {
                for next in S::ALL.into_iter().filter(|n| cur.can_transition_to(*n)) {
                    found |= next == S::Checking;
                    if seen.insert(next) {
                        queue.push_back(next);
                    }
                }
            }
            assert!(found, "{start} cannot reach CHECKING");
        }
    }

    #[test]
    fn no_self_loops() {
        for s in S::ALL {
            assert!(!s.can_transition_to(s), "{s} loops to itself");
        }
    }

    #[test]
    fn illegal_transition_maps_to_conflict() {
        let err = S::Unknown.transition_to(S::Ready).err();
        assert_eq!(
            err,
            Some(TransitionError {
                from: S::Unknown,
                to: S::Ready
            })
        );
        let pd: PdError = TransitionError {
            from: S::Unknown,
            to: S::Ready,
        }
        .into();
        assert_eq!(pd.kind(), ErrorKind::Conflict);
    }

    #[test]
    fn progress_and_classification() {
        assert_eq!(S::Unknown.progress(), Some((0, 11)));
        assert_eq!(S::Ready.progress(), Some((11, 11)));
        assert_eq!(S::Failed.progress(), None);
        for s in S::ALL {
            assert!(
                !(s.is_active() && s.is_failure()),
                "{s} is both active and failed"
            );
        }
    }

    #[test]
    fn serialized_form_matches_as_str() -> Result<(), serde_json::Error> {
        for s in S::ALL {
            assert_eq!(serde_json::to_string(&s)?, format!("\"{}\"", s.as_str()));
        }
        Ok(())
    }
}
