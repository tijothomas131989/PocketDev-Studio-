//! The health report users copy or export: current health, incident history
//! and recent warnings, as plain text and as JSON.
//!
//! Sanitised twice: log records arrive already redacted, and **every** string
//! that goes into a report passes through [`pd_core::redact`] again here, so
//! a secret that slipped into a check detail or an incident is masked too.
//! The report never contains settings values beyond the appearance, paths
//! beyond what checks report, or anything read from the database.

use std::fmt::Write as _;

use pd_core::redact::redact;
use pd_core::{Platform, Timestamp};
use pd_ports::{LogLevel, LogRecord};

use crate::incidents::Incident;
use crate::snapshot::{AppSnapshot, SelfCheckState};
use crate::toolchains::ToolchainState;
use pd_toolchain::Detection;

/// Which build produced the report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AppInfo {
    pub version: &'static str,
    pub platform: Platform,
}

/// How many warning and error log lines a report carries at most.
pub const MAX_LOG_LINES: usize = 50;

/// Format version of the JSON report.
pub const REPORT_FORMAT: u32 = 1;

fn clean(s: &str) -> String {
    redact(s).into_owned()
}

/// One check as reported.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportCheck {
    pub name: String,
    pub passed: bool,
    pub detail: String,
}

/// One log line as reported.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportLog {
    pub at: Timestamp,
    pub level: &'static str,
    pub target: String,
    pub text: String,
}

/// One open session as reported.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportSession {
    pub title: String,
    /// "this device", "remote (gateway)", …
    pub environment: String,
    /// "running", "ended with code 0", …
    pub state: String,
    pub opened: Timestamp,
    pub front: bool,
}

/// One toolchain as reported.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportToolchain {
    pub id: &'static str,
    pub name: &'static str,
    /// "found", "missing" or "failed".
    pub status: &'static str,
    pub version: Option<String>,
    /// The program that answered (`python3`).
    pub program: Option<String>,
    /// Why it failed.
    pub reason: Option<String>,
}

/// The Runtime Manager's last scan, as reported. The environment is named
/// by its kind only ("remote (gateway)"), never by host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportToolchains {
    /// "scanned", "scanning", "failed", "not scanned" or "no environment".
    pub status: &'static str,
    pub environment: Option<String>,
    pub scanned_at: Option<Timestamp>,
    /// Why the scan failed.
    pub reason: Option<String>,
    pub toolchains: Vec<ReportToolchain>,
}

impl ReportToolchains {
    fn of(state: &ToolchainState) -> Self {
        let empty = |status| Self {
            status,
            environment: None,
            scanned_at: None,
            reason: None,
            toolchains: Vec::new(),
        };
        match state {
            ToolchainState::NoEnvironment => empty("no environment"),
            ToolchainState::NotScanned => empty("not scanned"),
            ToolchainState::Scanning { .. } => empty("scanning"),
            ToolchainState::Failed { reason, .. } => Self {
                reason: Some(clean(reason)),
                ..empty("failed")
            },
            ToolchainState::Done(scan) => Self {
                status: "scanned",
                environment: Some(scan.kind.to_string()),
                scanned_at: Some(scan.finished_at),
                reason: None,
                toolchains: scan
                    .toolchains
                    .iter()
                    .map(|t| {
                        let (status, version, program, reason) = match &t.detection {
                            Detection::Found {
                                program, version, ..
                            } => (
                                "found",
                                version.map(|v| v.to_string()),
                                Some(clean(program)),
                                None,
                            ),
                            Detection::Missing => ("missing", None, None, None),
                            Detection::Failed(why) => ("failed", None, None, Some(clean(why))),
                        };
                        ReportToolchain {
                            id: t.id,
                            name: t.name,
                            status,
                            version,
                            program,
                            reason,
                        }
                    })
                    .collect(),
            },
        }
    }

    fn found(&self) -> usize {
        self.toolchains
            .iter()
            .filter(|t| t.status == "found")
            .count()
    }
}

/// A finished, sanitised report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HealthReport {
    pub generated_at: Timestamp,
    pub app: AppInfo,
    pub appearance: String,
    /// "passed", "failed", "running" or "not run".
    pub health_status: &'static str,
    pub health_checked_at: Option<Timestamp>,
    pub checks: Vec<ReportCheck>,
    /// Newest first.
    pub incidents: Vec<Incident>,
    /// Open terminal sessions, in tab order.
    pub sessions: Vec<ReportSession>,
    pub toolchains: ReportToolchains,
    /// Oldest first.
    pub logs: Vec<ReportLog>,
}

const fn level_name(level: LogLevel) -> &'static str {
    match level {
        LogLevel::Trace => "TRACE",
        LogLevel::Debug => "DEBUG",
        LogLevel::Info => "INFO",
        LogLevel::Warn => "WARN",
        LogLevel::Error => "ERROR",
    }
}

impl HealthReport {
    /// Builds a report from the current state and the log ring.
    #[must_use]
    pub fn build(
        snapshot: &AppSnapshot,
        app: AppInfo,
        logs: &[LogRecord],
        generated_at: Timestamp,
    ) -> Self {
        let (health_status, health_checked_at, checks) = match &snapshot.self_check {
            SelfCheckState::NotRun => ("not run", None, Vec::new()),
            SelfCheckState::Running { .. } => ("running", None, Vec::new()),
            SelfCheckState::Finished(r) => (
                if r.all_passed() { "passed" } else { "failed" },
                Some(r.finished_at),
                r.checks
                    .iter()
                    .map(|c| ReportCheck {
                        name: clean(c.name),
                        passed: c.passed,
                        detail: clean(&c.detail),
                    })
                    .collect(),
            ),
        };
        let mut logs: Vec<ReportLog> = logs
            .iter()
            .filter(|r| r.level >= LogLevel::Warn)
            .map(|r| ReportLog {
                at: r.at,
                level: level_name(r.level),
                target: clean(&r.target),
                text: clean(&r.text),
            })
            .collect();
        if logs.len() > MAX_LOG_LINES {
            logs.drain(..logs.len() - MAX_LOG_LINES);
        }
        Self {
            generated_at,
            app,
            appearance: snapshot.appearance.to_string(),
            health_status,
            health_checked_at,
            checks,
            incidents: snapshot
                .incidents
                .iter()
                .rev()
                .map(|i| Incident {
                    check: clean(&i.check),
                    detail: clean(&i.detail),
                    ..i.clone()
                })
                .collect(),
            sessions: snapshot
                .sessions
                .iter()
                .map(|s| ReportSession {
                    title: clean(&s.title),
                    environment: s.environment.to_string(),
                    state: clean(&s.state.to_string()),
                    opened: s.opened,
                    front: s.front,
                })
                .collect(),
            toolchains: ReportToolchains::of(&snapshot.toolchains),
            logs,
        }
    }

    /// File name stem, e.g. `pocketdev-health-20261206-113315`.
    #[must_use]
    pub fn file_stem(&self) -> String {
        let t = self.generated_at.to_utc_string();
        // "2026-12-06T11:33:15.042Z" → "20261206-113315"
        let digits: String = t.chars().take(19).filter(char::is_ascii_digit).collect();
        let (date, time) = digits.split_at(digits.len().min(8));
        format!("pocketdev-health-{date}-{time}")
    }

    /// Plain text, for the clipboard and the `.txt` export.
    #[must_use]
    pub fn to_text(&self) -> String {
        let mut o = String::new();
        let _ = writeln!(o, "PocketDev Studio health report");
        let _ = writeln!(o, "Generated: {}", self.generated_at.to_utc_string());
        let _ = writeln!(
            o,
            "App: {} on {}",
            self.app.version,
            self.app.platform.name()
        );
        let _ = writeln!(o, "Appearance: {}", self.appearance);
        let _ = writeln!(o);
        let _ = writeln!(o, "CURRENT HEALTH");
        match self.health_checked_at {
            Some(at) => {
                let failed = self.checks.iter().filter(|c| !c.passed).count();
                let _ = writeln!(
                    o,
                    "Status: {} ({} of {} checks failed), checked {}",
                    self.health_status,
                    failed,
                    self.checks.len(),
                    at.to_utc_string()
                );
            }
            None => {
                let _ = writeln!(o, "Status: {}", self.health_status);
            }
        }
        for c in &self.checks {
            let verdict = if c.passed { "PASS" } else { "FAIL" };
            let _ = writeln!(o, "  {verdict}  {}: {}", c.name, c.detail);
        }
        let _ = writeln!(o);
        let _ = writeln!(o, "INCIDENT HISTORY ({})", self.incidents.len());
        if self.incidents.is_empty() {
            let _ = writeln!(o, "  No incidents recorded.");
        }
        for i in &self.incidents {
            let _ = writeln!(
                o,
                "  {}  {}: {} (seen {}×, first {})",
                i.last_seen.to_utc_string(),
                i.check,
                i.detail,
                i.occurrences,
                i.first_seen.to_utc_string()
            );
        }
        let _ = writeln!(o);
        let _ = writeln!(o, "OPEN SESSIONS ({})", self.sessions.len());
        if self.sessions.is_empty() {
            let _ = writeln!(o, "  None.");
        }
        for s in &self.sessions {
            let _ = writeln!(
                o,
                "  {} {}: {} on {}, opened {}",
                if s.front { "*" } else { "-" },
                s.title,
                s.state,
                s.environment,
                s.opened.to_utc_string()
            );
        }
        let _ = writeln!(o);
        self.toolchains_text(&mut o);
        let _ = writeln!(o);
        let _ = writeln!(o, "RECENT WARNINGS AND ERRORS ({})", self.logs.len());
        if self.logs.is_empty() {
            let _ = writeln!(o, "  None.");
        }
        for l in &self.logs {
            let _ = writeln!(
                o,
                "  {} {:<5} {}: {}",
                l.at.to_utc_string(),
                l.level,
                l.target,
                l.text
            );
        }
        o
    }

    fn toolchains_text(&self, o: &mut String) {
        let t = &self.toolchains;
        match (&t.environment, t.scanned_at) {
            (Some(env), Some(at)) => {
                let _ = writeln!(
                    o,
                    "TOOLCHAINS ({} of {} found on {env}, scanned {})",
                    t.found(),
                    t.toolchains.len(),
                    at.to_utc_string()
                );
            }
            _ => {
                let _ = writeln!(o, "TOOLCHAINS ({})", t.status);
            }
        }
        if let Some(r) = &t.reason {
            let _ = writeln!(o, "  Scan failed: {r}");
        }
        for tc in &t.toolchains {
            let _ = match (tc.status, &tc.version, &tc.program, &tc.reason) {
                ("found", v, p, _) => writeln!(
                    o,
                    "  + {} {} ({})",
                    tc.name,
                    v.as_deref().unwrap_or("version unknown"),
                    p.as_deref().unwrap_or("")
                ),
                ("failed", _, _, r) => {
                    writeln!(o, "  ! {}: {}", tc.name, r.as_deref().unwrap_or("failed"))
                }
                _ => writeln!(o, "  - {}: not found", tc.name),
            };
        }
    }

    /// JSON, for the `.json` export. Stable field names; `format` changes
    /// when they do.
    #[must_use]
    pub fn to_json(&self) -> String {
        let mut o = String::from("{\n");
        let _ = writeln!(o, "  \"format\": {REPORT_FORMAT},");
        let _ = writeln!(
            o,
            "  \"generated_at\": {},",
            json_str(&self.generated_at.to_utc_string())
        );
        let _ = writeln!(
            o,
            "  \"app\": {{\"version\": {}, \"platform\": {}}},",
            json_str(self.app.version),
            json_str(self.app.platform.name())
        );
        let _ = writeln!(o, "  \"appearance\": {},", json_str(&self.appearance));
        let _ = writeln!(o, "  \"current_health\": {{");
        let _ = writeln!(o, "    \"status\": {},", json_str(self.health_status));
        let _ = writeln!(
            o,
            "    \"checked_at\": {},",
            self.health_checked_at
                .map_or_else(|| "null".to_owned(), |t| json_str(&t.to_utc_string()))
        );
        let checks: Vec<String> = self
            .checks
            .iter()
            .map(|c| {
                format!(
                    "{{\"name\": {}, \"passed\": {}, \"detail\": {}}}",
                    json_str(&c.name),
                    c.passed,
                    json_str(&c.detail)
                )
            })
            .collect();
        let _ = writeln!(o, "    \"checks\": {}", json_array(&checks, 6));
        let _ = writeln!(o, "  }},");
        let incidents: Vec<String> = self
            .incidents
            .iter()
            .map(|i| {
                format!(
                    "{{\"check\": {}, \"detail\": {}, \"first_seen\": {}, \"last_seen\": {}, \"occurrences\": {}}}",
                    json_str(&i.check),
                    json_str(&i.detail),
                    json_str(&i.first_seen.to_utc_string()),
                    json_str(&i.last_seen.to_utc_string()),
                    i.occurrences
                )
            })
            .collect();
        let _ = writeln!(o, "  \"incident_history\": {},", json_array(&incidents, 4));
        let sessions: Vec<String> = self
            .sessions
            .iter()
            .map(|s| {
                format!(
                    "{{\"title\": {}, \"environment\": {}, \"state\": {}, \"opened\": {}, \"front\": {}}}",
                    json_str(&s.title),
                    json_str(&s.environment),
                    json_str(&s.state),
                    json_str(&s.opened.to_utc_string()),
                    s.front
                )
            })
            .collect();
        let _ = writeln!(o, "  \"open_sessions\": {},", json_array(&sessions, 4));
        self.toolchains_json(&mut o);
        let logs: Vec<String> = self
            .logs
            .iter()
            .map(|l| {
                format!(
                    "{{\"at\": {}, \"level\": {}, \"target\": {}, \"text\": {}}}",
                    json_str(&l.at.to_utc_string()),
                    json_str(l.level),
                    json_str(&l.target),
                    json_str(&l.text)
                )
            })
            .collect();
        let _ = writeln!(o, "  \"recent_warnings\": {}", json_array(&logs, 4));
        o.push_str("}\n");
        o
    }
}

/// A JSON string literal (RFC 8259 escaping).
fn json_opt(s: Option<&str>) -> String {
    s.map_or_else(|| "null".to_owned(), json_str)
}

impl HealthReport {
    fn toolchains_json(&self, o: &mut String) {
        let t = &self.toolchains;
        let items: Vec<String> = t
            .toolchains
            .iter()
            .map(|tc| {
                format!(
                    "{{\"id\": {}, \"name\": {}, \"status\": {}, \"version\": {}, \"program\": {}, \"reason\": {}}}",
                    json_str(tc.id),
                    json_str(tc.name),
                    json_str(tc.status),
                    json_opt(tc.version.as_deref()),
                    json_opt(tc.program.as_deref()),
                    json_opt(tc.reason.as_deref())
                )
            })
            .collect();
        let _ = writeln!(o, "  \"toolchains\": {{");
        let _ = writeln!(o, "    \"status\": {},", json_str(t.status));
        let _ = writeln!(
            o,
            "    \"environment\": {},",
            json_opt(t.environment.as_deref())
        );
        let _ = writeln!(
            o,
            "    \"scanned_at\": {},",
            json_opt(t.scanned_at.map(Timestamp::to_utc_string).as_deref())
        );
        let _ = writeln!(o, "    \"reason\": {},", json_opt(t.reason.as_deref()));
        let _ = writeln!(o, "    \"items\": {}", json_array(&items, 6));
        let _ = writeln!(o, "  }},");
    }
}

fn json_str(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for ch in s.chars() {
        match ch {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if u32::from(c) < 0x20 || c == '\u{2028}' || c == '\u{2029}' => {
                let _ = write!(o, "\\u{:04x}", u32::from(c));
            }
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

fn json_array(items: &[String], indent: usize) -> String {
    if items.is_empty() {
        return "[]".to_owned();
    }
    let pad = " ".repeat(indent);
    let close = " ".repeat(indent.saturating_sub(2));
    format!("[\n{pad}{}\n{close}]", items.join(&format!(",\n{pad}")))
}

#[cfg(test)]
mod tests {
    use pd_theme_model::Appearance;

    use pd_session::{EnvironmentKind, SessionState};

    use super::*;
    use crate::sessions::SessionSummary;
    use crate::snapshot::{CheckResult, SelfCheckReport};

    const SECRET: &str = "sk-ant-api03-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";

    fn toolchain(id: &'static str, detection: Detection) -> crate::ToolchainStatus {
        let t = pd_toolchain::find(id).unwrap_or_else(|| panic!("{id}"));
        crate::ToolchainStatus {
            id,
            name: t.name,
            category: t.category,
            detection,
        }
    }

    fn sample() -> HealthReport {
        let mut s = AppSnapshot::initial();
        s.appearance = Appearance::default();
        s.self_check = SelfCheckState::Finished(SelfCheckReport {
            checks: vec![
                CheckResult {
                    name: "Encrypted storage",
                    passed: true,
                    detail: "SQLCipher 4.20.0, WAL".into(),
                },
                CheckResult {
                    name: "Network",
                    passed: false,
                    // A secret that leaked into a detail must not leave.
                    detail: format!("request failed with key {SECRET} \"quoted\"\ttab"),
                },
            ],
            finished_at: Timestamp::from_unix_millis(1_796_556_795_042),
        });
        s.incidents = vec![
            Incident {
                check: "Old".into(),
                detail: "older".into(),
                first_seen: Timestamp::from_unix_millis(1),
                last_seen: Timestamp::from_unix_millis(2),
                occurrences: 1,
            },
            Incident {
                check: "Network".into(),
                detail: format!("Authorization: Bearer {SECRET}"),
                first_seen: Timestamp::from_unix_millis(3),
                last_seen: Timestamp::from_unix_millis(4),
                occurrences: 2,
            },
        ];
        s.sessions = vec![
            SessionSummary {
                // A program can put anything in its title, a token too.
                title: format!("curl -H 'Authorization: Bearer {SECRET}'"),
                environment: EnvironmentKind::Local,
                state: SessionState::Running,
                opened: Timestamp::from_unix_millis(7),
                front: true,
            },
            SessionSummary {
                title: "build".into(),
                environment: EnvironmentKind::RemoteGateway,
                state: SessionState::Exited(Some(2)),
                opened: Timestamp::from_unix_millis(8),
                front: false,
            },
        ];
        s.toolchains = ToolchainState::Done(crate::toolchains::ToolchainScan {
            // The host never reaches a report; the kind does.
            environment: "devbox.internal:7681, remote (gateway)".into(),
            kind: EnvironmentKind::RemoteGateway,
            finished_at: Timestamp::from_unix_millis(9),
            elapsed: std::time::Duration::ZERO,
            toolchains: vec![
                toolchain(
                    "python",
                    Detection::Found {
                        program: "python3".into(),
                        version: pd_toolchain::Version::parse("3.12.1"),
                        line: "Python 3.12.1".into(),
                    },
                ),
                toolchain("go", Detection::Missing),
                toolchain(
                    "make",
                    Detection::Failed(format!("make exited with code 2: token={SECRET}")),
                ),
            ],
        });
        let logs = vec![
            LogRecord {
                at: Timestamp::from_unix_millis(5),
                level: LogLevel::Info,
                target: "pd::app".into(),
                text: "info lines are not in reports".into(),
            },
            LogRecord {
                at: Timestamp::from_unix_millis(6),
                level: LogLevel::Warn,
                target: "pd::net".into(),
                text: format!("GITHUB_TOKEN={SECRET}"),
            },
        ];
        HealthReport::build(
            &s,
            AppInfo {
                version: "0.1.0",
                platform: Platform::Linux,
            },
            &logs,
            Timestamp::from_unix_millis(1_796_556_795_042),
        )
    }

    #[test]
    fn no_secret_reaches_either_format() {
        let r = sample();
        for out in [r.to_text(), r.to_json()] {
            assert!(!out.contains("AAAAAAAAAAAAAAAA"), "secret leaked:\n{out}");
            assert!(out.contains("REDACTED"), "nothing was redacted:\n{out}");
        }
    }

    #[test]
    fn text_separates_current_health_from_history() {
        let t = sample().to_text();
        let current = t.find("CURRENT HEALTH").unwrap_or(usize::MAX);
        let history = t.find("INCIDENT HISTORY (2)").unwrap_or(usize::MAX);
        let warnings = t
            .find("RECENT WARNINGS AND ERRORS (1)")
            .unwrap_or(usize::MAX);
        let sessions = t.find("OPEN SESSIONS (2)").unwrap_or(usize::MAX);
        assert!(
            current < history && history < sessions && sessions < warnings,
            "{t}"
        );
        assert!(
            t.contains("  - build: ended with code 2 on remote (gateway), opened"),
            "{t}"
        );
        assert!(t.contains("Status: failed (1 of 2 checks failed)"), "{t}");
        assert!(t.contains("  FAIL  Network: "), "{t}");
        // Newest incident first.
        assert!(
            t.find("Network: Authorization") < t.find("Old: older"),
            "{t}"
        );
        assert!(!t.contains("info lines"), "{t}");
        let toolchains = t
            .find("TOOLCHAINS (1 of 3 found on remote (gateway), scanned 1970-01-01T00:00:00.009Z)")
            .unwrap_or(usize::MAX);
        assert!(sessions < toolchains && toolchains < warnings, "{t}");
        assert!(t.contains("  + Python 3.12.1 (python3)\n"), "{t}");
        assert!(t.contains("  - Go: not found\n"), "{t}");
        assert!(t.contains("  ! Make: make exited with code 2: "), "{t}");
        assert!(!t.contains("devbox"), "the host stays out:\n{t}");
    }

    #[test]
    fn json_is_valid_and_complete() {
        let r = sample();
        let v: serde_json::Value = match serde_json::from_str(&r.to_json()) {
            Ok(v) => v,
            Err(e) => panic!("invalid JSON ({e}):\n{}", r.to_json()),
        };
        assert_eq!(v["format"], 1);
        assert_eq!(v["generated_at"], "2026-12-06T11:33:15.042Z");
        assert_eq!(v["app"]["platform"], "Linux");
        assert_eq!(v["current_health"]["status"], "failed");
        assert_eq!(v["current_health"]["checks"][1]["passed"], false);
        assert!(
            v["current_health"]["checks"][1]["detail"]
                .as_str()
                .is_some_and(|d| d.contains("\"quoted\"\ttab"))
        );
        assert_eq!(v["incident_history"][0]["occurrences"], 2);
        assert_eq!(v["recent_warnings"][0]["level"], "WARN");
        assert_eq!(v["open_sessions"][0]["front"], true);
        assert_eq!(v["open_sessions"][0]["environment"], "this device");
        assert_eq!(v["open_sessions"][1]["state"], "ended with code 2");
        let tc = &v["toolchains"];
        assert_eq!(tc["status"], "scanned");
        assert_eq!(tc["environment"], "remote (gateway)");
        assert_eq!(tc["items"][0]["version"], "3.12.1");
        assert_eq!(tc["items"][0]["program"], "python3");
        assert_eq!(tc["items"][1]["status"], "missing");
        assert_eq!(tc["items"][1]["version"], serde_json::Value::Null);
        assert_eq!(tc["items"][2]["status"], "failed");
        assert!(!r.to_json().contains("devbox"));

        // An empty report is valid too.
        let empty = HealthReport::build(&AppSnapshot::initial(), r.app, &[], Timestamp::EPOCH);
        let v: serde_json::Value = serde_json::from_str(&empty.to_json()).unwrap_or_default();
        assert_eq!(v["current_health"]["status"], "not run");
        assert_eq!(v["current_health"]["checked_at"], serde_json::Value::Null);
        assert_eq!(v["incident_history"], serde_json::json!([]));
        assert_eq!(v["open_sessions"], serde_json::json!([]));
        assert_eq!(v["toolchains"]["status"], "no environment");
        assert_eq!(v["toolchains"]["items"], serde_json::json!([]));
        assert!(empty.to_text().contains("TOOLCHAINS (no environment)"));
    }

    #[test]
    fn json_escapes_control_characters() {
        assert_eq!(json_str("a\u{1}b\u{2028}"), "\"a\\u0001b\\u2028\"");
    }

    #[test]
    fn file_stem_is_sortable_and_safe() {
        assert_eq!(sample().file_stem(), "pocketdev-health-20261206-113315");
    }
}
