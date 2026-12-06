//! Incident history: failed checks remembered across runs and restarts.
//!
//! "Current health" is the latest self-check; this is the record of what went
//! wrong before. A check that keeps failing the same way is one incident with
//! a count and first/last times, not a new line per run. History is capped
//! at [`MAX_INCIDENTS`], dropping the oldest.
//!
//! Stored as one record (`diagnostics` / `incidents.v1`): one incident per
//! line, tab-separated `first_ms last_ms count check detail`, with `\\`,
//! tab and newline escaped. Lines that cannot be read are skipped.

use std::fmt::Write as _;

use pd_core::Timestamp;

use crate::snapshot::CheckResult;

pub const INCIDENTS_NAMESPACE: &str = "diagnostics";
pub const INCIDENTS_KEY: &str = "incidents.v1";
/// The most incidents kept.
pub const MAX_INCIDENTS: usize = 50;

/// One remembered failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Incident {
    pub check: String,
    /// What the check reported, user-facing and never secret.
    pub detail: String,
    pub first_seen: Timestamp,
    pub last_seen: Timestamp,
    /// How many runs reported it.
    pub occurrences: u32,
}

/// Adds the failed checks of one run to `history` (oldest first). A failure
/// identical to that check's latest incident extends it instead.
pub fn record(history: &mut Vec<Incident>, checks: &[CheckResult], at: Timestamp) -> usize {
    let mut added = 0;
    for c in checks.iter().filter(|c| !c.passed) {
        let latest = history.iter_mut().rev().find(|i| i.check == c.name);
        match latest {
            Some(i) if i.detail == c.detail => {
                i.last_seen = at;
                i.occurrences = i.occurrences.saturating_add(1);
            }
            _ => {
                history.push(Incident {
                    check: c.name.to_owned(),
                    detail: c.detail.clone(),
                    first_seen: at,
                    last_seen: at,
                    occurrences: 1,
                });
                added += 1;
            }
        }
    }
    trim(history);
    added
}

/// Combines stored history with incidents recorded since start (both oldest
/// first; `newer` happened after `stored`).
pub fn merge(stored: Vec<Incident>, newer: &[Incident]) -> Vec<Incident> {
    let mut all = stored;
    all.extend_from_slice(newer);
    trim(&mut all);
    all
}

fn trim(history: &mut Vec<Incident>) {
    if history.len() > MAX_INCIDENTS {
        history.drain(..history.len() - MAX_INCIDENTS);
    }
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c => out.push(c),
        }
    }
    out
}

fn unescape(s: &str) -> Option<String> {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            out.push(match chars.next()? {
                '\\' => '\\',
                't' => '\t',
                'n' => '\n',
                'r' => '\r',
                _ => return None,
            });
        } else {
            out.push(ch);
        }
    }
    Some(out)
}

/// The stored form.
#[must_use]
pub fn encode(history: &[Incident]) -> Vec<u8> {
    let mut out = String::new();
    for i in history {
        let _ = writeln!(
            out,
            "{}\t{}\t{}\t{}\t{}",
            i.first_seen.as_unix_millis(),
            i.last_seen.as_unix_millis(),
            i.occurrences,
            escape(&i.check),
            escape(&i.detail),
        );
    }
    out.into_bytes()
}

/// Reads a stored record, skipping lines it cannot use. Returns the
/// incidents and how many lines were skipped.
#[must_use]
pub fn decode(bytes: &[u8]) -> (Vec<Incident>, usize) {
    let text = String::from_utf8_lossy(bytes);
    let mut skipped = 0;
    let mut out = Vec::new();
    for line in text.lines().filter(|l| !l.is_empty()) {
        let parse = || -> Option<Incident> {
            let mut f = line.split('\t');
            let first = f.next()?.parse().ok()?;
            let last = f.next()?.parse().ok()?;
            let occurrences = f.next()?.parse().ok()?;
            let check = unescape(f.next()?)?;
            let detail = unescape(f.next()?)?;
            if f.next().is_some() || check.is_empty() {
                return None;
            }
            Some(Incident {
                check,
                detail,
                first_seen: Timestamp::from_unix_millis(first),
                last_seen: Timestamp::from_unix_millis(last),
                occurrences,
            })
        };
        match parse() {
            Some(i) => out.push(i),
            None => skipped += 1,
        }
    }
    trim(&mut out);
    (out, skipped)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(name: &'static str, passed: bool, detail: &str) -> CheckResult {
        CheckResult {
            name,
            passed,
            detail: detail.to_owned(),
        }
    }
    fn at(ms: i64) -> Timestamp {
        Timestamp::from_unix_millis(ms)
    }

    #[test]
    fn passes_are_not_incidents_and_repeats_are_merged() {
        let mut h = Vec::new();
        let run = [check("A", true, "ok"), check("B", false, "disk full")];
        assert_eq!(record(&mut h, &run, at(1)), 1);
        assert_eq!(record(&mut h, &run, at(2)), 0);
        assert_eq!(h.len(), 1);
        assert_eq!(h[0].occurrences, 2);
        assert_eq!((h[0].first_seen, h[0].last_seen), (at(1), at(2)));
        // A different failure of the same check is a new incident.
        assert_eq!(record(&mut h, &[check("B", false, "no key")], at(3)), 1);
        assert_eq!(h.len(), 2);
    }

    #[test]
    fn history_is_capped_keeping_the_newest() {
        let mut h = Vec::new();
        for n in 0..57_i64 {
            // MAX_INCIDENTS (50) + 7
            let detail = format!("failure {n}");
            record(&mut h, &[check("X", false, &detail)], at(n));
        }
        assert_eq!(h.len(), MAX_INCIDENTS);
        assert_eq!(h.last().map(|i| i.detail.as_str()), Some("failure 56"));
        assert_eq!(h.first().map(|i| i.detail.as_str()), Some("failure 7"));
    }

    #[test]
    fn stored_form_round_trips_awkward_text() {
        let mut h = Vec::new();
        record(
            &mut h,
            &[check(
                "Tabs\tand\\slashes",
                false,
                "line one\nline two\r\t—✓",
            )],
            at(-5),
        );
        record(&mut h, &[check("Plain", false, "")], at(1_796_556_795_042));
        let (back, skipped) = decode(&encode(&h));
        assert_eq!(back, h);
        assert_eq!(skipped, 0);
    }

    #[test]
    fn damaged_lines_are_skipped_not_fatal() {
        let good = encode(&[Incident {
            check: "A".into(),
            detail: "d".into(),
            first_seen: at(1),
            last_seen: at(2),
            occurrences: 3,
        }]);
        let mut bytes = b"garbage\n1\t2\tx\tA\td\n1\t2\t3\t\\q\td\n\xff\xfe\n".to_vec();
        bytes.extend_from_slice(&good);
        let (back, skipped) = decode(&bytes);
        assert_eq!(back.len(), 1);
        assert_eq!(skipped, 4);
    }
}
