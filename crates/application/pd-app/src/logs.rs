//! The Diagnostics Center's log aggregator (Stage 7).
//!
//! The Stage 0 tracing sink keeps the newest records, already redacted, in
//! a bounded ring. This module turns them into what the Logs view shows:
//! records grouped into **areas** (the installer, PRoot, the terminal…),
//! a count of warnings and errors per area, and the records that match a
//! filter (level, area, text). Pure: it reads records it is given.

use pd_core::Timestamp;
use pd_ports::{LogLevel, LogRecord};

/// Most records the view lists; the rest are counted.
pub const MAX_LINES: usize = 200;

/// Which levels to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LevelFilter {
    /// Everything the ring holds, debug included.
    All,
    /// Info, warnings and errors.
    #[default]
    Info,
    /// Warnings and errors.
    Warnings,
    Errors,
}

impl LevelFilter {
    pub const ALL: [Self; 4] = [Self::All, Self::Info, Self::Warnings, Self::Errors];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Info => "Info",
            Self::Warnings => "Warnings",
            Self::Errors => "Errors",
        }
    }

    const fn admits(self, level: LogLevel) -> bool {
        match self {
            Self::All => true,
            Self::Info => matches!(level, LogLevel::Info | LogLevel::Warn | LogLevel::Error),
            Self::Warnings => matches!(level, LogLevel::Warn | LogLevel::Error),
            Self::Errors => matches!(level, LogLevel::Error),
        }
    }
}

/// What the Logs view shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LogFilter {
    pub level: LevelFilter,
    /// An area id ([`area_of`]); `None` for every area.
    pub area: Option<String>,
    /// Matched without regard to case against the text and the target.
    pub text: String,
}

/// The area a record belongs to: `pd::install` → `install`. Records from
/// other crates (the windowing system, TLS…) are `libraries`.
///
/// Modules that serve one area share its id (`pd::pty` is the terminal's).
#[must_use]
pub fn area_of(target: &str) -> &str {
    let area = target
        .strip_prefix("pd::")
        .map_or("libraries", |rest| rest.split("::").next().unwrap_or(rest));
    match area {
        "pty" => "terminal",
        "net" => "gateway",
        other => other,
    }
}

/// An area's name for people.
#[must_use]
pub fn area_name(area: &str) -> String {
    let known = match area {
        "app" => "App",
        "install" => "Installer",
        "proot" => "PRoot",
        "terminal" => "Terminal",
        "session" => "Sessions",
        "exec" => "Programs",
        "settings" => "Settings",
        "gateway" => "Gateway",
        "self_check" => "Self-check",
        "runtime" => "Runtime Manager",
        "report" => "Health report",
        "observability" => "Logging",
        "panic" => "Crashes",
        "ui" => "Interface",
        "spike" => "Experiments",
        "libraries" => "Libraries",
        other => return other.replace('_', " "),
    };
    known.to_owned()
}

/// One area's records in the ring.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AreaSummary {
    pub area: String,
    pub name: String,
    pub records: usize,
    pub warnings: usize,
    pub errors: usize,
}

/// One record, as listed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogLine {
    pub at: Timestamp,
    pub level: LogLevel,
    pub area: String,
    pub text: String,
}

/// What the Logs view shows for one filter.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LogView {
    /// Every area in the ring: errors first, then warnings, then by name.
    pub areas: Vec<AreaSummary>,
    /// Matching records, newest first, at most [`MAX_LINES`].
    pub lines: Vec<LogLine>,
    /// Matching records in all (more than `lines` when cut).
    pub matched: usize,
    /// Records in the ring.
    pub held: usize,
    /// Records written since start; more than `held` once the ring has
    /// dropped its oldest.
    pub written: u64,
}

fn matches(record: &LogRecord, filter: &LogFilter, needle: &str) -> bool {
    filter.level.admits(record.level)
        && filter
            .area
            .as_deref()
            .is_none_or(|a| area_of(&record.target) == a)
        && (needle.is_empty()
            || record.text.to_lowercase().contains(needle)
            || record.target.to_lowercase().contains(needle))
}

/// Groups and filters `records` (oldest first, as the ring returns them).
#[must_use]
pub fn aggregate(records: &[LogRecord], written: u64, filter: &LogFilter) -> LogView {
    let mut areas: Vec<AreaSummary> = Vec::new();
    for record in records {
        let area = area_of(&record.target);
        let summary = if let Some(s) = areas.iter_mut().find(|s| s.area == area) {
            s
        } else {
            areas.push(AreaSummary {
                area: area.to_owned(),
                name: area_name(area),
                records: 0,
                warnings: 0,
                errors: 0,
            });
            areas.last_mut().unwrap_or_else(|| unreachable!())
        };
        summary.records += 1;
        match record.level {
            LogLevel::Warn => summary.warnings += 1,
            LogLevel::Error => summary.errors += 1,
            _ => {}
        }
    }
    areas.sort_by(|a, b| {
        b.errors
            .cmp(&a.errors)
            .then(b.warnings.cmp(&a.warnings))
            .then_with(|| a.name.cmp(&b.name))
    });
    let needle = filter.text.trim().to_lowercase();
    let mut matched = 0;
    let mut lines = Vec::new();
    for record in records.iter().rev() {
        if !matches(record, filter, &needle) {
            continue;
        }
        matched += 1;
        if lines.len() < MAX_LINES {
            lines.push(LogLine {
                at: record.at,
                level: record.level,
                area: area_name(area_of(&record.target)),
                text: record.text.clone(),
            });
        }
    }
    LogView {
        areas,
        lines,
        matched,
        held: records.len(),
        written,
    }
}

/// A level's fixed-width tag (`WARN `).
#[must_use]
pub const fn level_tag(level: LogLevel) -> &'static str {
    match level {
        LogLevel::Trace => "TRACE",
        LogLevel::Debug => "DEBUG",
        LogLevel::Info => "INFO ",
        LogLevel::Warn => "WARN ",
        LogLevel::Error => "ERROR",
    }
}

/// Every matching record as text, oldest first, for the clipboard:
/// `2026-12-07T13:08:47.016Z WARN  Installer  text`. The text was redacted
/// when it was logged.
#[must_use]
pub fn to_text(records: &[LogRecord], filter: &LogFilter) -> (String, usize) {
    let needle = filter.text.trim().to_lowercase();
    let mut out = String::new();
    let mut n = 0;
    for record in records.iter().filter(|r| matches(r, filter, &needle)) {
        n += 1;
        out.push_str(&record.at.to_utc_string());
        out.push(' ');
        out.push_str(level_tag(record.level));
        out.push(' ');
        out.push_str(&area_name(area_of(&record.target)));
        out.push_str("  ");
        out.push_str(&record.text);
        out.push('\n');
    }
    (out, n)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(ms: i64, level: LogLevel, target: &str, text: &str) -> LogRecord {
        LogRecord {
            at: Timestamp::from_unix_millis(ms),
            level,
            target: target.into(),
            text: text.into(),
        }
    }

    fn sample() -> Vec<LogRecord> {
        vec![
            rec(1_000, LogLevel::Info, "pd::app", "started"),
            rec(2_000, LogLevel::Debug, "pd::terminal", "resize 80x24"),
            rec(
                3_000,
                LogLevel::Warn,
                "pd::install",
                "ubuntu: download stalled",
            ),
            rec(4_000, LogLevel::Info, "pd::install", "ubuntu installed"),
            rec(5_000, LogLevel::Error, "pd::proot", "loader missing"),
            rec(
                6_000,
                LogLevel::Warn,
                "winit::window",
                "XRandR reported 0mm",
            ),
            rec(7_000, LogLevel::Info, "pd::pty", "opened bash"),
        ]
    }

    #[test]
    fn records_group_into_named_areas() {
        assert_eq!(area_of("pd::install"), "install");
        assert_eq!(area_of("pd::install::fetch"), "install");
        assert_eq!(area_of("winit::window"), "libraries");
        assert_eq!(area_of("pd::pty"), "terminal");
        assert_eq!(area_name("self_check"), "Self-check");
        assert_eq!(area_name("brand_new"), "brand new");

        let view = aggregate(&sample(), 7, &LogFilter::default());
        let summary: Vec<(&str, usize, usize, usize)> = view
            .areas
            .iter()
            .map(|a| (a.name.as_str(), a.records, a.warnings, a.errors))
            .collect();
        // Errors first, then warnings, then by name; pty and terminal are one.
        assert_eq!(
            summary,
            [
                ("PRoot", 1, 0, 1),
                ("Installer", 2, 1, 0),
                ("Libraries", 1, 1, 0),
                ("App", 1, 0, 0),
                ("Terminal", 2, 0, 0),
            ]
        );
        assert_eq!((view.held, view.written), (7, 7));
    }

    #[test]
    fn the_filter_picks_level_area_and_text() {
        let records = sample();
        let texts = |filter: &LogFilter| -> Vec<String> {
            aggregate(&records, 7, filter)
                .lines
                .into_iter()
                .map(|l| l.text)
                .collect()
        };
        // Default: info and up, newest first; debug is left out.
        assert_eq!(
            texts(&LogFilter::default()),
            [
                "opened bash",
                "XRandR reported 0mm",
                "loader missing",
                "ubuntu installed",
                "ubuntu: download stalled",
                "started"
            ]
        );
        let all = LogFilter {
            level: LevelFilter::All,
            ..LogFilter::default()
        };
        assert_eq!(texts(&all).len(), 7);
        let warnings = LogFilter {
            level: LevelFilter::Warnings,
            ..LogFilter::default()
        };
        assert_eq!(
            texts(&warnings),
            [
                "XRandR reported 0mm",
                "loader missing",
                "ubuntu: download stalled"
            ]
        );
        let installer = LogFilter {
            area: Some("install".into()),
            ..LogFilter::default()
        };
        assert_eq!(
            texts(&installer),
            ["ubuntu installed", "ubuntu: download stalled"]
        );
        // Text matches without regard to case, in the text or the target.
        let search = LogFilter {
            text: "  UBUNTU ".into(),
            ..LogFilter::default()
        };
        assert_eq!(texts(&search).len(), 2);
        let by_target = LogFilter {
            text: "winit".into(),
            ..LogFilter::default()
        };
        assert_eq!(texts(&by_target), ["XRandR reported 0mm"]);
    }

    #[test]
    fn long_logs_are_cut_but_counted() {
        let records: Vec<LogRecord> = (0..500)
            .map(|i| rec(i, LogLevel::Info, "pd::app", &format!("line {i}")))
            .collect();
        let view = aggregate(&records, 9_000, &LogFilter::default());
        assert_eq!(view.lines.len(), MAX_LINES);
        assert_eq!(view.matched, 500);
        assert_eq!(view.lines[0].text, "line 499", "newest first");
        assert_eq!(view.written, 9_000);
    }

    #[test]
    fn copied_text_is_oldest_first_with_time_level_and_area() {
        let filter = LogFilter {
            level: LevelFilter::Warnings,
            ..LogFilter::default()
        };
        let (text, n) = to_text(&sample(), &filter);
        assert_eq!(n, 3);
        assert_eq!(
            text,
            "1970-01-01T00:00:03.000Z WARN  Installer  ubuntu: download stalled\n\
             1970-01-01T00:00:05.000Z ERROR PRoot  loader missing\n\
             1970-01-01T00:00:06.000Z WARN  Libraries  XRandR reported 0mm\n"
        );
    }
}
