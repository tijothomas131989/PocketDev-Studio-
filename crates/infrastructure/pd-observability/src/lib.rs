//! # pd-observability — Logging with mandatory redaction
//!
//! One `tracing` subscriber for the whole app:
//!
//! ```text
//! tracing::info!(…) ─▶ RedactingLayer ─▶ pd_core::redact ─┬─▶ LogRing (in memory, bounded)
//!                                                         └─▶ console (stderr / browser console)
//! ```
//!
//! Text is redacted **before** it is stored or printed, so no sink ever sees
//! a secret (Constitution: zero secrets in logs). The [`LogRing`] implements
//! the `LogReader` port for self-checks and the Diagnostics Center.
//!
//! Android logcat and Apple unified logging need FFI and will be added as
//! `crates/platform/*` sinks; until then those platforms log to the ring
//! (and stderr).
#![forbid(unsafe_code)]

mod layer;
mod ring;

use std::sync::Arc;

use pd_core::{PdError, PdResult};
use pd_ports::{Clock, LogLevel};

pub use layer::RedactingLayer;
pub use ring::LogRing;

/// Logging configuration chosen by the composition root.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ObservabilityConfig {
    /// Most verbose level recorded.
    pub max_level: LogLevel,
    /// Records kept in memory; older ones are evicted.
    pub ring_capacity: usize,
    /// Also write to stderr (native) or the browser console (web).
    pub console: bool,
}

impl Default for ObservabilityConfig {
    fn default() -> Self {
        Self {
            max_level: if cfg!(debug_assertions) {
                LogLevel::Debug
            } else {
                LogLevel::Info
            },
            ring_capacity: 2_048,
            console: true,
        }
    }
}

/// Installs the global subscriber and the panic hook. Call once, first thing
/// in `main`. Returns the ring for the `LogReader` port.
pub fn init(config: ObservabilityConfig, clock: Arc<dyn Clock>) -> PdResult<Arc<LogRing>> {
    use tracing_subscriber::layer::SubscriberExt as _;

    let ring = Arc::new(LogRing::new(config.ring_capacity));
    let layer = RedactingLayer::new(Arc::clone(&ring), clock, config.max_level, config.console);
    let subscriber = tracing_subscriber::registry().with(layer);
    tracing::subscriber::set_global_default(subscriber)
        .map_err(|_| PdError::conflict("logging was already initialised"))?;
    install_panic_hook();
    tracing::info!(target: "pd::observability", "logging initialised");
    Ok(ring)
}

/// Routes panic messages through the redacting logger before the default
/// hook runs, so a crash report can never print a secret it captured.
fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        tracing::error!(target: "pd::panic", "{info}");
        previous(info);
    }));
}
