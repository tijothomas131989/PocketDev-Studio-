//! The `tracing` layer that formats, redacts and stores every event.

use std::fmt::{self, Write as _};
use std::sync::Arc;

use pd_core::redact::redact;
use pd_ports::{Clock, LogLevel, LogRecord};
use tracing::field::{Field, Visit};
use tracing::{Event, Level, Metadata, Subscriber};
use tracing_subscriber::layer::{Context, Layer};

use crate::ring::LogRing;

/// Formats each event, redacts it, then stores it and optionally prints it.
pub struct RedactingLayer {
    ring: Arc<LogRing>,
    clock: Arc<dyn Clock>,
    max_level: Level,
    console: bool,
}

impl fmt::Debug for RedactingLayer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RedactingLayer")
            .field("max_level", &self.max_level)
            .field("console", &self.console)
            .finish_non_exhaustive()
    }
}

const fn to_tracing(level: LogLevel) -> Level {
    match level {
        LogLevel::Trace => Level::TRACE,
        LogLevel::Debug => Level::DEBUG,
        LogLevel::Info => Level::INFO,
        LogLevel::Warn => Level::WARN,
        LogLevel::Error => Level::ERROR,
    }
}

fn to_port(level: Level) -> LogLevel {
    match level {
        Level::TRACE => LogLevel::Trace,
        Level::DEBUG => LogLevel::Debug,
        Level::INFO => LogLevel::Info,
        Level::WARN => LogLevel::Warn,
        _ => LogLevel::Error,
    }
}

impl RedactingLayer {
    #[must_use]
    pub fn new(
        ring: Arc<LogRing>,
        clock: Arc<dyn Clock>,
        max_level: LogLevel,
        console: bool,
    ) -> Self {
        Self {
            ring,
            clock,
            max_level: to_tracing(max_level),
            console,
        }
    }
}

/// Third-party crates (winit, Slint, Tokio, …) are recorded only at this
/// level or above, so their internals never crowd PocketDev's own records out
/// of the bounded ring.
const THIRD_PARTY_MAX: Level = Level::WARN;

/// PocketDev's own events use targets starting with `pd` (`pd::app`, `pd_ports`, …).
fn is_own_target(target: &str) -> bool {
    target == "pd" || target.starts_with("pd::") || target.starts_with("pd_")
}

impl RedactingLayer {
    fn accepts(&self, meta: &Metadata<'_>) -> bool {
        // In `tracing`, more verbose levels compare greater.
        let limit = if is_own_target(meta.target()) {
            self.max_level
        } else {
            self.max_level.min(THIRD_PARTY_MAX)
        };
        *meta.level() <= limit
    }
}

impl<S: Subscriber> Layer<S> for RedactingLayer {
    fn enabled(&self, metadata: &Metadata<'_>, _ctx: Context<'_, S>) -> bool {
        self.accepts(metadata)
    }

    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let meta = event.metadata();
        if !self.accepts(meta) {
            return;
        }
        let mut visitor = TextVisitor::default();
        event.record(&mut visitor);
        let record = LogRecord {
            at: self.clock.now(),
            level: to_port(*meta.level()),
            target: meta.target().to_owned(),
            // Redaction happens here, before the text reaches any sink.
            text: redact(&visitor.finish()).into_owned(),
        };
        if self.console {
            console::write(&record);
        }
        self.ring.push(record);
    }
}

/// Collects `message` plus `key=value` fields into one line.
#[derive(Default)]
struct TextVisitor {
    message: String,
    fields: String,
}

impl TextVisitor {
    fn finish(self) -> String {
        match (self.message.is_empty(), self.fields.is_empty()) {
            (_, true) => self.message,
            (true, false) => self.fields,
            (false, false) => format!("{} {}", self.message, self.fields),
        }
    }

    fn field_sep(&mut self) {
        if !self.fields.is_empty() {
            self.fields.push(' ');
        }
    }
}

impl Visit for TextVisitor {
    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "message" {
            self.message.push_str(value);
        } else {
            self.field_sep();
            let _ = write!(self.fields, "{}={value}", field.name());
        }
    }

    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        if field.name() == "message" {
            let _ = write!(self.message, "{value:?}");
        } else {
            self.field_sep();
            let _ = write!(self.fields, "{}={value:?}", field.name());
        }
    }
}

/// `HH:MM:SS.mmm` (UTC) from Unix milliseconds, without a date library.
// logcat adds its own time and level, so Android does not format lines.
#[cfg_attr(target_os = "android", allow(dead_code))]
pub(crate) fn clock_time(ms: i64) -> String {
    let day_ms = ms.rem_euclid(86_400_000);
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        day_ms / 3_600_000,
        day_ms / 60_000 % 60,
        day_ms / 1_000 % 60,
        day_ms % 1_000
    )
}

// logcat adds its own time and level, so Android does not format lines.
#[cfg_attr(target_os = "android", allow(dead_code))]
fn level_label(level: LogLevel) -> &'static str {
    match level {
        LogLevel::Trace => "TRACE",
        LogLevel::Debug => "DEBUG",
        LogLevel::Info => "INFO ",
        LogLevel::Warn => "WARN ",
        LogLevel::Error => "ERROR",
    }
}

// logcat adds its own time and level, so Android does not format lines.
#[cfg_attr(target_os = "android", allow(dead_code))]
fn format_line(r: &LogRecord) -> String {
    format!(
        "{} {} {}: {}",
        clock_time(r.at.as_unix_millis()),
        level_label(r.level),
        r.target,
        r.text
    )
}

/// Android discards stderr: lines go to logcat (tag `PocketDev`).
#[cfg(target_os = "android")]
mod console {
    use pd_platform_android::logcat::{self, Priority};
    use pd_ports::LogLevel;

    pub(super) fn write(r: &pd_ports::LogRecord) {
        let priority = match r.level {
            LogLevel::Error => Priority::Error,
            LogLevel::Warn => Priority::Warn,
            LogLevel::Info => Priority::Info,
            _ => Priority::Debug,
        };
        logcat::write(priority, "PocketDev", &format!("{}: {}", r.target, r.text));
    }
}

#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
mod console {
    use std::io::Write as _;

    pub(super) fn write(r: &pd_ports::LogRecord) {
        // Logging must never fail the caller; a closed stderr is ignored.
        let _ = writeln!(std::io::stderr().lock(), "{}", super::format_line(r));
    }
}

#[cfg(target_arch = "wasm32")]
mod console {
    use pd_ports::LogLevel;
    use wasm_bindgen::JsValue;

    pub(super) fn write(r: &pd_ports::LogRecord) {
        let line = JsValue::from_str(&super::format_line(r));
        match r.level {
            LogLevel::Error => web_sys::console::error_1(&line),
            LogLevel::Warn => web_sys::console::warn_1(&line),
            _ => web_sys::console::log_1(&line),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicI64, Ordering};

    use pd_core::Timestamp;
    use pd_ports::LogReader as _;
    use tracing_subscriber::layer::SubscriberExt as _;

    use super::*;

    struct TestClock(AtomicI64);
    impl Clock for TestClock {
        fn now(&self) -> Timestamp {
            Timestamp::from_unix_millis(self.0.fetch_add(1, Ordering::Relaxed))
        }
    }

    fn with_layer(max: LogLevel, f: impl FnOnce()) -> Arc<LogRing> {
        let ring = Arc::new(LogRing::new(100));
        let clock = Arc::new(TestClock(AtomicI64::new(0)));
        let layer = RedactingLayer::new(Arc::clone(&ring), clock, max, false);
        tracing::subscriber::with_default(tracing_subscriber::registry().with(layer), f);
        ring
    }

    #[test]
    fn secrets_in_messages_and_fields_never_reach_the_ring() {
        let key = format!("sk-{}", "z".repeat(32));
        let ring = with_layer(LogLevel::Info, || {
            tracing::info!(target: "pd::test", "calling api with {key}");
            tracing::info!(target: "pd::test", api_key = %key, attempt = 2, "retrying");
            tracing::warn!(target: "pd::test", password = "hunter2", "login failed");
        });
        let lines = ring.recent(10);
        assert_eq!(lines.len(), 3);
        for r in &lines {
            assert!(
                !r.text.contains(&key) && !r.text.contains("hunter2"),
                "leaked: {}",
                r.text
            );
            assert!(r.text.contains("[REDACTED]"), "not masked: {}", r.text);
        }
        assert_eq!(lines[1].text, "retrying api_key=[REDACTED] attempt=2");
        assert_eq!(lines[2].level, LogLevel::Warn);
        assert_eq!(lines[2].target, "pd::test");
    }

    #[test]
    fn level_filter_drops_verbose_events() {
        let ring = with_layer(LogLevel::Info, || {
            tracing::debug!(target: "pd::app", "hidden");
            tracing::trace!(target: "pd::app", "hidden");
            tracing::error!(target: "pd::app", "shown");
        });
        let texts: Vec<_> = ring.recent(10).into_iter().map(|r| r.text).collect();
        assert_eq!(texts, ["shown"]);
    }

    #[test]
    fn third_party_targets_are_capped_at_warn() {
        let ring = with_layer(LogLevel::Debug, || {
            tracing::debug!(target: "pd::app", "own debug");
            tracing::info!(target: "winit::window", "noise");
            tracing::warn!(target: "winit::window", "third-party warning");
        });
        let texts: Vec<_> = ring.recent(10).into_iter().map(|r| r.text).collect();
        assert_eq!(texts, ["own debug", "third-party warning"]);
        assert!(is_own_target("pd_ports::cancel") && !is_own_target("pdf_reader"));
    }

    #[test]
    fn clock_time_formatting() {
        assert_eq!(clock_time(0), "00:00:00.000");
        assert_eq!(clock_time(86_399_999), "23:59:59.999");
        assert_eq!(clock_time(3_723_004), "01:02:03.004");
        assert_eq!(clock_time(-1), "23:59:59.999");
    }
}
