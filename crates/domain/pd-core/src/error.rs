//! Workspace-wide error model.
//!
//! Errors carry a stable [`ErrorKind`] (used by the UI, diagnostics and retry
//! policy) plus a human-readable context message. Messages must never contain
//! secrets: callers pass `vault://` references, never secret values.

use std::borrow::Cow;
use std::fmt;

/// Result alias used across all PocketDev crates.
pub type PdResult<T> = Result<T, PdError>;

/// Stable error classification. New variants may be added; match with a
/// wildcard arm outside this crate.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    /// Input failed validation (bad path, malformed config, ...).
    InvalidInput,
    /// A requested entity does not exist.
    NotFound,
    /// The operation conflicts with current state (e.g. illegal transition).
    Conflict,
    /// The platform or user policy denied the operation.
    PermissionDenied,
    /// A dependency (network, runtime, device) is temporarily unavailable.
    Unavailable,
    /// Checksum, signature or database integrity verification failed.
    Integrity,
    /// The operation was cancelled by the user or by shutdown.
    Cancelled,
    /// The capability is not supported on this platform (honesty rule).
    Unsupported,
    /// An invariant was violated: a bug in PocketDev Studio itself.
    Internal,
}

impl ErrorKind {
    /// Whether retrying the same operation later could reasonably succeed.
    #[must_use]
    pub const fn is_retryable(self) -> bool {
        matches!(self, Self::Unavailable)
    }

    /// Stable `snake_case` identifier used in logs and exported reports.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidInput => "invalid_input",
            Self::NotFound => "not_found",
            Self::Conflict => "conflict",
            Self::PermissionDenied => "permission_denied",
            Self::Unavailable => "unavailable",
            Self::Integrity => "integrity",
            Self::Cancelled => "cancelled",
            Self::Unsupported => "unsupported",
            Self::Internal => "internal",
        }
    }
}

impl fmt::Display for ErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The single error type that crosses layer boundaries.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{kind}: {context}")]
pub struct PdError {
    kind: ErrorKind,
    context: Cow<'static, str>,
}

impl PdError {
    /// Creates an error of `kind` with a context message.
    #[must_use]
    pub fn new(kind: ErrorKind, context: impl Into<Cow<'static, str>>) -> Self {
        Self {
            kind,
            context: context.into(),
        }
    }

    /// The stable classification.
    #[must_use]
    pub const fn kind(&self) -> ErrorKind {
        self.kind
    }

    /// The human-readable context.
    #[must_use]
    pub fn context(&self) -> &str {
        &self.context
    }

    /// Shorthand for [`ErrorKind::InvalidInput`].
    #[must_use]
    pub fn invalid_input(context: impl Into<Cow<'static, str>>) -> Self {
        Self::new(ErrorKind::InvalidInput, context)
    }

    /// Shorthand for [`ErrorKind::Conflict`].
    #[must_use]
    pub fn conflict(context: impl Into<Cow<'static, str>>) -> Self {
        Self::new(ErrorKind::Conflict, context)
    }

    /// Shorthand for [`ErrorKind::Unsupported`].
    #[must_use]
    pub fn unsupported(context: impl Into<Cow<'static, str>>) -> Self {
        Self::new(ErrorKind::Unsupported, context)
    }

    /// Shorthand for [`ErrorKind::Internal`].
    #[must_use]
    pub fn internal(context: impl Into<Cow<'static, str>>) -> Self {
        Self::new(ErrorKind::Internal, context)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_includes_kind_and_context() {
        let e = PdError::invalid_input("path escapes workspace");
        assert_eq!(e.to_string(), "invalid_input: path escapes workspace");
        assert_eq!(e.kind(), ErrorKind::InvalidInput);
    }

    #[test]
    fn only_unavailable_is_retryable() {
        assert!(ErrorKind::Unavailable.is_retryable());
        assert!(!ErrorKind::Integrity.is_retryable());
        assert!(!ErrorKind::Internal.is_retryable());
    }

    #[test]
    fn kind_serializes_to_stable_identifier() -> Result<(), serde_json::Error> {
        let json = serde_json::to_string(&ErrorKind::PermissionDenied)?;
        assert_eq!(json, "\"permission_denied\"");
        assert_eq!(ErrorKind::PermissionDenied.as_str(), "permission_denied");
        Ok(())
    }
}
