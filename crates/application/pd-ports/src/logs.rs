//! Log reader port: read access to recent, already-redacted log records.
//! Implemented by the observability adapter; consumed by self-checks and,
//! from Stage 7, the Diagnostics Center.

use pd_core::Timestamp;

/// Severity, mirroring `tracing` levels without depending on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LogLevel {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
}

/// One log line after redaction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogRecord {
    pub at: Timestamp,
    pub level: LogLevel,
    pub target: String,
    /// Message and fields, already passed through `pd_core::redact`.
    pub text: String,
}

/// Read access to the in-memory log ring.
pub trait LogReader: Send + Sync {
    /// Up to `max` most recent records, oldest first.
    fn recent(&self, max: usize) -> Vec<LogRecord>;
    /// Total records written since start, including evicted ones.
    fn total_written(&self) -> u64;
}
