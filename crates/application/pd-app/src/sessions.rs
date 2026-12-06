//! The open terminal sessions, as Diagnostics and the health report show
//! them. The workspace owns the sessions; it tells the controller what is
//! open whenever that changes ([`crate::AppCommand::SessionsChanged`]).

use pd_core::Timestamp;
use pd_session::{EnvironmentKind, SessionInfo, SessionState};

/// One open session, as reported.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSummary {
    /// The tab's title (cleaned by `pd-session`; reports redact it again).
    pub title: String,
    pub environment: EnvironmentKind,
    pub state: SessionState,
    pub opened: Timestamp,
    /// The session in front.
    pub front: bool,
}

impl SessionSummary {
    #[must_use]
    pub fn of(info: &SessionInfo, front: bool) -> Self {
        Self {
            title: info.title.clone(),
            environment: info.environment.kind,
            state: info.state.clone(),
            opened: info.opened,
            front,
        }
    }
}
