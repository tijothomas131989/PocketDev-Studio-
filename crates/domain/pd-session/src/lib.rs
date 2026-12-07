//! Terminal sessions (domain layer).
//!
//! A [`SessionInfo`] is one terminal: its identity, the environment it runs
//! in ([`EnvironmentRef`]: this device, a remote gateway, and later PRoot or
//! SSH), its title and its [`SessionState`]. [`Sessions`] is the set of open
//! sessions with the one in front, and enforces the rules: at most
//! [`MAX_SESSIONS`], legal state changes only, titles that are safe to show,
//! and a sensible session in front after one closes.
//!
//! Pure: no I/O. Running the program is the job of an
//! `ExecutionEnvironment` (a port in `pd-ports`), and drawing it is the
//! presentation layer's.

#![forbid(unsafe_code)]

use std::fmt;

use pd_core::{Id, Timestamp};

/// Marker for [`SessionId`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Session {}

/// Identifies one session.
pub type SessionId = Id<Session>;

/// Most sessions open at once (each holds a program, a screen and a
/// scrollback).
pub const MAX_SESSIONS: usize = 8;

/// Longest title, in characters.
pub const MAX_TITLE: usize = 64;

/// Where a session's programs run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnvironmentKind {
    /// This device's own shell (desktop, Android).
    Local,
    /// A machine the user controls, through the WebSocket gateway.
    RemoteGateway,
    /// A Linux userland under PRoot (Stage 4).
    Proot,
    /// An SSH server (later).
    Ssh,
}

impl fmt::Display for EnvironmentKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Local => "this device",
            Self::RemoteGateway => "remote (gateway)",
            Self::Proot => "Linux (PRoot)",
            Self::Ssh => "SSH",
        })
    }
}

/// Which environment, by a stable key (`local`, `gateway:host:port`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct EnvironmentRef {
    pub key: String,
    pub kind: EnvironmentKind,
    /// Shown to the user: "bash", "remote shell via host:7681".
    pub name: String,
}

/// A session's lifecycle.
///
/// ```text
/// Starting ─▶ Running ─▶ Exited ─┐
///    │         ▲  │               ├─▶ Starting (restart)
///    │  Paused ◀──┘ (and back)    │
///    └───────────┴──▶ Failed ─────┘
/// any ─▶ Closed (final); Paused ─▶ Exited / Failed
/// ```
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case", tag = "state", content = "detail")]
pub enum SessionState {
    Starting,
    Running,
    /// Its programs are frozen (`SIGSTOP`, U4's Pause) until Resume.
    Paused,
    /// The program ended; the code is unknown when it was killed by a
    /// signal or the connection closed.
    Exited(Option<i32>),
    /// It could not be started, or the environment failed under it.
    Failed(String),
    /// Closed by the user; final.
    Closed,
}

impl SessionState {
    /// Whether `self → to` is allowed.
    #[must_use]
    pub fn can_transition_to(&self, to: &Self) -> bool {
        use SessionState::{Closed, Exited, Failed, Paused, Running, Starting};
        match (self, to) {
            (Closed, _) => false,
            (_, Closed)
            | (Starting, Running | Failed(_))
            | (Running, Exited(_) | Failed(_) | Paused)
            | (Paused, Running | Exited(_) | Failed(_))
            | (Exited(_) | Failed(_), Starting) => true,
            _ => false,
        }
    }

    /// The program is alive (or about to be).
    #[must_use]
    pub fn is_live(&self) -> bool {
        matches!(self, Self::Starting | Self::Running | Self::Paused)
    }
}

impl fmt::Display for SessionState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Starting => f.write_str("starting"),
            Self::Running => f.write_str("running"),
            Self::Paused => f.write_str("paused"),
            Self::Exited(Some(c)) => write!(f, "ended with code {c}"),
            Self::Exited(None) => f.write_str("ended"),
            Self::Failed(why) => write!(f, "failed: {why}"),
            Self::Closed => f.write_str("closed"),
        }
    }
}

/// One session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionInfo {
    pub id: SessionId,
    pub title: String,
    pub environment: EnvironmentRef,
    pub state: SessionState,
    pub opened: Timestamp,
}

/// Why a change to the sessions was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SessionError {
    #[error("at most {MAX_SESSIONS} sessions can be open")]
    TooMany,
    #[error("no such session")]
    NotFound,
    #[error("a session cannot go from {from} to {to}")]
    IllegalTransition {
        from: SessionState,
        to: SessionState,
    },
}

/// A title that is safe to show: no control characters (a program can set
/// its title through an escape sequence), trimmed, at most [`MAX_TITLE`]
/// characters. Empty when nothing is left.
#[must_use]
pub fn clean_title(raw: &str) -> String {
    let mut out = String::new();
    for c in raw
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_TITLE)
    {
        out.push(c);
    }
    out.trim_end().to_owned()
}

/// The open sessions, in tab order, and the one in front.
#[derive(Debug, Clone, Default)]
pub struct Sessions {
    list: Vec<SessionInfo>,
    active: Option<SessionId>,
    /// Numbers the default titles ("bash 1", "bash 2", …).
    opened_count: u32,
}

impl Sessions {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Opens a session in `Starting` and puts it in front.
    ///
    /// # Errors
    /// [`SessionError::TooMany`] at [`MAX_SESSIONS`].
    pub fn open(
        &mut self,
        id: SessionId,
        environment: EnvironmentRef,
        now: Timestamp,
    ) -> Result<&SessionInfo, SessionError> {
        if self.list.len() >= MAX_SESSIONS {
            return Err(SessionError::TooMany);
        }
        self.opened_count = self.opened_count.saturating_add(1);
        let base = clean_title(&environment.name);
        let title = if base.is_empty() {
            format!("Session {}", self.opened_count)
        } else {
            clean_title(&format!("{base} {}", self.opened_count))
        };
        self.list.push(SessionInfo {
            id,
            title,
            environment,
            state: SessionState::Starting,
            opened: now,
        });
        self.active = Some(id);
        Ok(&self.list[self.list.len() - 1])
    }

    fn index(&self, id: SessionId) -> Result<usize, SessionError> {
        self.list
            .iter()
            .position(|s| s.id == id)
            .ok_or(SessionError::NotFound)
    }

    /// Moves a session to `to`. Closing goes through [`Sessions::close`].
    ///
    /// # Errors
    /// [`SessionError::NotFound`], or [`SessionError::IllegalTransition`].
    pub fn transition(&mut self, id: SessionId, to: SessionState) -> Result<(), SessionError> {
        let i = self.index(id)?;
        let s = &mut self.list[i];
        if to == SessionState::Closed || !s.state.can_transition_to(&to) {
            return Err(SessionError::IllegalTransition {
                from: s.state.clone(),
                to,
            });
        }
        s.state = to;
        Ok(())
    }

    /// Closes a session. The one to its right comes to the front (or to
    /// its left when it was the last); returns the closed session.
    ///
    /// # Errors
    /// [`SessionError::NotFound`].
    pub fn close(&mut self, id: SessionId) -> Result<SessionInfo, SessionError> {
        let i = self.index(id)?;
        let mut closed = self.list.remove(i);
        closed.state = SessionState::Closed;
        if self.active == Some(id) {
            self.active = self
                .list
                .get(i)
                .or_else(|| i.checked_sub(1).and_then(|j| self.list.get(j)))
                .map(|s| s.id);
        }
        Ok(closed)
    }

    /// Puts a session in front.
    ///
    /// # Errors
    /// [`SessionError::NotFound`].
    pub fn activate(&mut self, id: SessionId) -> Result<(), SessionError> {
        self.index(id)?;
        self.active = Some(id);
        Ok(())
    }

    /// Sets a title (from the user or the program); an empty result keeps
    /// the old one. Returns whether it changed.
    ///
    /// # Errors
    /// [`SessionError::NotFound`].
    pub fn rename(&mut self, id: SessionId, title: &str) -> Result<bool, SessionError> {
        let i = self.index(id)?;
        let title = clean_title(title);
        if title.is_empty() || title == self.list[i].title {
            return Ok(false);
        }
        self.list[i].title = title;
        Ok(true)
    }

    /// The sessions in tab order.
    #[must_use]
    pub fn list(&self) -> &[SessionInfo] {
        &self.list
    }

    #[must_use]
    pub fn get(&self, id: SessionId) -> Option<&SessionInfo> {
        self.list.iter().find(|s| s.id == id)
    }

    /// The session in front.
    #[must_use]
    pub fn active(&self) -> Option<&SessionInfo> {
        self.active.and_then(|id| self.get(id))
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.list.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// Whether another session can be opened.
    #[must_use]
    pub fn can_open(&self) -> bool {
        self.list.len() < MAX_SESSIONS
    }
}

#[cfg(test)]
mod tests;
