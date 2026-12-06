//! Secret redaction: the last line of defence before text leaves the process.
//!
//! Every log line, diagnostic export and agent prompt passes through
//! [`redact`]. It is deliberately **over-eager**: masking a harmless value is
//! acceptable, and leaking a key is not. `vault://` references are never
//! masked because they are pointers, not secrets.
//!
//! Detected:
//! - PEM private-key blocks
//! - passwords in URLs (`scheme://user:password@host`)
//! - `Bearer`, `Basic` and `Token` authorization values
//! - values of sensitive keys (`password=…`, `"api_key": "…"`, `GITHUB_TOKEN=…`)
//! - well-known token formats (OpenAI/Anthropic `sk-`, GitHub, GitLab, Slack,
//!   AWS access key IDs, Google API keys, Hugging Face, npm, `PyPI`, JWTs)
//!
//! Pure and allocation-free when nothing matches (returns `Cow::Borrowed`).

use std::borrow::Cow;

/// Replacement text for every masked span.
pub const MASK: &str = "[REDACTED]";

/// Lower-case fragments that mark a key as sensitive.
const SENSITIVE_KEY_PARTS: &[&str] = &[
    "password",
    "passwd",
    "passphrase",
    "secret",
    "token",
    "apikey",
    "api_key",
    "api-key",
    "access_key",
    "private_key",
    "authorization",
    "credential",
    "cookie",
    "session_key",
];

/// Well-known token prefixes and the minimum number of token characters that
/// must follow the prefix.
const TOKEN_PREFIXES: &[(&str, usize)] = &[
    ("sk-", 20),
    ("ghp_", 30),
    ("gho_", 30),
    ("ghu_", 30),
    ("ghs_", 30),
    ("ghr_", 30),
    ("github_pat_", 20),
    ("glpat-", 20),
    ("xoxb-", 10),
    ("xoxp-", 10),
    ("xoxa-", 10),
    ("xapp-", 10),
    ("AKIA", 16),
    ("ASIA", 16),
    ("AIza", 30),
    ("hf_", 30),
    ("npm_", 30),
    ("pypi-", 30),
];

const AUTH_SCHEMES: &[&str] = &["bearer", "basic", "token"];

/// Returns `text` with every detected secret replaced by [`MASK`].
#[must_use]
pub fn redact(text: &str) -> Cow<'_, str> {
    let mut spans = Vec::new();
    pem_blocks(text, &mut spans);
    url_passwords(text, &mut spans);
    auth_scheme_values(text, &mut spans);
    sensitive_key_values(text, &mut spans);
    token_formats(text, &mut spans);
    if spans.is_empty() {
        return Cow::Borrowed(text);
    }

    spans.sort_unstable();
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    for (start, end) in spans {
        if end <= cursor {
            continue; // fully inside an earlier span
        }
        let start = start.max(cursor);
        if start > cursor {
            out.push_str(&text[cursor..start]);
            out.push_str(MASK);
        } else if !out.ends_with(MASK) {
            out.push_str(MASK);
        }
        cursor = end;
    }
    out.push_str(&text[cursor..]);
    Cow::Owned(out)
}

/// Runs the redactor over a built-in corpus and reports the first failure.
/// Used by the runtime self-check (Diagnostics subsystem 14, "secret
/// redaction test") so a regression is visible on the user's device, not only
/// in CI. Sample secrets are assembled at runtime so that no secret-shaped
/// literal exists in the source tree.
pub fn self_test() -> Result<usize, String> {
    let samples = sample_secrets();
    for (context, secret) in &samples {
        let line = context.replace("{}", secret);
        let redacted = redact(&line);
        if redacted.contains(secret.as_str()) {
            return Err(format!(
                "secret survived redaction in a `{}` sample",
                kind_of(context)
            ));
        }
    }
    let safe = "loaded vault://ai/openai with 3 retries";
    if redact(safe) != safe {
        return Err("a vault:// reference or plain text was altered".to_owned());
    }
    Ok(samples.len())
}

fn kind_of(context: &str) -> &str {
    context.split(['=', ':', ' ']).next().unwrap_or("?")
}

/// `(context with "{}" placeholder, secret)` pairs.
fn sample_secrets() -> Vec<(String, String)> {
    let alnum = |n: usize| "a1B2c3D4e5".chars().cycle().take(n).collect::<String>();
    vec![
        ("OPENAI_API_KEY={}".into(), format!("sk-{}", alnum(40))),
        (
            "push with {} failed".into(),
            format!("{}{}", "ghp", "_") + &alnum(36),
        ),
        (
            "aws key {} rotated".into(),
            format!("{}{}", "AK", "IA") + &"ABCDEFGH23456789"[..16],
        ),
        ("Authorization: Bearer {}".into(), alnum(32)),
        (
            "{\"password\": \"{}\"}".into(),
            "hunter2-correct-horse".into(),
        ),
        (
            "git clone https://bob:{}@example.com/r.git".into(),
            "pa55w0rd!".into(),
        ),
        ("db_password = {}".into(), "s3cr3t".into()),
        ("token={}&page=2".into(), alnum(12)),
        (
            "jwt {} expired".into(),
            format!("eyJ{}.eyJ{}.{}", alnum(16), alnum(16), alnum(20)),
        ),
        (
            "key:\n{}\n".into(),
            format!(
                "-----BEGIN {} KEY-----\nMIIB{}\n-----END {} KEY-----",
                "PRIVATE",
                alnum(40),
                "PRIVATE"
            ),
        ),
    ]
}

// ── detectors: each pushes (start, end) byte ranges into `spans` ──────────

fn is_token_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.')
}

/// Finds `needle` case-insensitively (ASCII) at or after `from`.
fn find_ci(hay: &str, needle: &str, from: usize) -> Option<usize> {
    let h = hay.as_bytes();
    let n = needle.as_bytes();
    if n.is_empty() || h.len() < n.len() {
        return None;
    }
    (from..=h.len() - n.len()).find(|&i| h[i..i + n.len()].eq_ignore_ascii_case(n))
}

fn pem_blocks(text: &str, spans: &mut Vec<(usize, usize)>) {
    let mut from = 0;
    while let Some(begin) = text[from..].find("-----BEGIN ").map(|i| i + from) {
        let header_end = text[begin + 11..]
            .find("-----")
            .map_or(text.len(), |i| i + begin + 11);
        let header = &text[begin..header_end];
        if !header.contains("PRIVATE KEY") {
            from = header_end;
            continue;
        }
        let end = text[header_end..]
            .find("-----END ")
            .and_then(|e| {
                let e = e + header_end;
                text[e + 9..].find("-----").map(|t| t + e + 9 + 5)
            })
            .unwrap_or(text.len());
        spans.push((begin, end));
        from = end;
    }
}

fn url_passwords(text: &str, spans: &mut Vec<(usize, usize)>) {
    let b = text.as_bytes();
    let mut from = 0;
    while let Some(sep) = text[from..].find("://").map(|i| i + from) {
        let start = sep + 3;
        let authority_end = b[start..]
            .iter()
            .position(|c| {
                matches!(c, b'/' | b'?' | b'#' | b'"' | b'\'' | b'<' | b'>')
                    || c.is_ascii_whitespace()
            })
            .map_or(b.len(), |p| p + start);
        if let Some(at) = text[start..authority_end].rfind('@').map(|p| p + start)
            && let Some(colon) = text[start..at].find(':').map(|p| p + start)
            && colon + 1 < at
        {
            spans.push((colon + 1, at));
        }
        from = start;
    }
}

fn auth_scheme_values(text: &str, spans: &mut Vec<(usize, usize)>) {
    let b = text.as_bytes();
    for scheme in AUTH_SCHEMES {
        let mut from = 0;
        while let Some(pos) = find_ci(text, scheme, from) {
            from = pos + scheme.len();
            let boundary_before = pos == 0 || !b[pos - 1].is_ascii_alphanumeric();
            if !boundary_before || b.get(from) != Some(&b' ') {
                continue;
            }
            let start = from + b[from..].iter().take_while(|c| **c == b' ').count();
            let len = b[start..]
                .iter()
                .take_while(|c| {
                    c.is_ascii_alphanumeric()
                        || matches!(c, b'-' | b'.' | b'_' | b'~' | b'+' | b'/' | b'=')
                })
                .count();
            if len >= 8 {
                spans.push((start, start + len));
            }
        }
    }
}

fn sensitive_key_values(text: &str, spans: &mut Vec<(usize, usize)>) {
    let b = text.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if !is_ident_byte(b[i]) || (i > 0 && is_ident_byte(b[i - 1])) {
            i += 1;
            continue;
        }
        let key_end = i + b[i..].iter().take_while(|c| is_ident_byte(**c)).count();
        let key = text[i..key_end].to_ascii_lowercase();
        i = key_end;
        if !SENSITIVE_KEY_PARTS.iter().any(|p| key.contains(p)) {
            continue;
        }
        // Optional closing quote of a JSON/YAML key, spaces, then `=` or `:`.
        let mut j = key_end;
        if matches!(b.get(j), Some(b'"' | b'\'')) {
            j += 1;
        }
        j += b[j..].iter().take_while(|c| **c == b' ').count();
        if !matches!(b.get(j), Some(b'=' | b':')) {
            continue;
        }
        j += 1;
        if b.get(j) == Some(&b'>') {
            j += 1; // `=>`
        }
        j += b[j..].iter().take_while(|c| **c == b' ').count();
        let (start, end) = if let Some(q @ (b'"' | b'\'')) = b.get(j) {
            let start = j + 1;
            let end = b[start..]
                .iter()
                .position(|c| c == q)
                .map_or(b.len(), |p| p + start);
            (start, end)
        } else {
            let end = b[j..]
                .iter()
                .position(|c| {
                    c.is_ascii_whitespace()
                        || matches!(c, b',' | b';' | b'&' | b'}' | b')' | b']' | b'"' | b'\'')
                })
                .map_or(b.len(), |p| p + j);
            (j, end)
        };
        // Already-masked values and vault:// references are safe (idempotence).
        let value = &text[start..];
        if end > start && !value.starts_with("vault://") && !value.starts_with(MASK) {
            spans.push((start, end));
            i = end;
        }
    }
}

fn token_formats(text: &str, spans: &mut Vec<(usize, usize)>) {
    let b = text.as_bytes();
    for (prefix, min) in TOKEN_PREFIXES {
        let mut from = 0;
        while let Some(pos) = text[from..].find(prefix).map(|p| p + from) {
            from = pos + prefix.len();
            if pos > 0 && is_token_byte(b[pos - 1]) {
                continue;
            }
            let len = b[from..].iter().take_while(|c| is_token_byte(**c)).count();
            if len >= *min {
                spans.push((pos, from + len));
                from += len;
            }
        }
    }
    // JWT: three base64url segments, the first two starting with "eyJ".
    let mut from = 0;
    while let Some(pos) = text[from..].find("eyJ").map(|p| p + from) {
        from = pos + 3;
        if pos > 0 && is_token_byte(b[pos - 1]) {
            continue;
        }
        let len = b[pos..]
            .iter()
            .take_while(|c| is_token_byte(**c) || **c == b'.')
            .count();
        let token = &text[pos..pos + len];
        if token.matches('.').count() >= 2 && len >= 30 {
            spans.push((pos, pos + len));
            from = pos + len;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_corpus_passes() {
        assert_eq!(self_test(), Ok(10));
    }

    #[test]
    fn plain_text_is_borrowed_unchanged() {
        for s in [
            "",
            "cargo build finished in 3.2s",
            "author=alice",
            "PWD=/home/u",
            "tokenize the input",
        ] {
            assert!(matches!(redact(s), Cow::Borrowed(_)), "{s:?} was modified");
        }
    }

    #[test]
    fn key_value_forms() {
        assert_eq!(
            redact("GITHUB_TOKEN=abc123 next"),
            "GITHUB_TOKEN=[REDACTED] next"
        );
        assert_eq!(redact("password: hunter2"), "password: [REDACTED]");
        assert_eq!(
            redact(r#"{"api_key": "k-1", "n": 2}"#),
            r#"{"api_key": "[REDACTED]", "n": 2}"#
        );
        assert_eq!(
            redact("client_secret => 'xyz'"),
            "client_secret => '[REDACTED]'"
        );
        assert_eq!(redact("?token=t0k&page=2"), "?token=[REDACTED]&page=2");
    }

    #[test]
    fn vault_references_survive() {
        let s = "api_key=vault://ai/openai";
        assert_eq!(redact(s), s);
    }

    #[test]
    fn authorization_headers() {
        let tok = "Zm9vYmFyYmF6cXV4";
        assert_eq!(
            redact(&format!("Authorization: Basic {tok}")),
            "Authorization: [REDACTED] [REDACTED]"
        );
        assert_eq!(redact(&format!("bearer {tok}")), "bearer [REDACTED]");
        assert_eq!(redact("token expired"), "token expired"); // prose, short word
    }

    #[test]
    fn url_userinfo_password_only() {
        assert_eq!(
            redact("https://bob:pa55@example.com/x"),
            "https://bob:[REDACTED]@example.com/x"
        );
        assert_eq!(
            redact("https://bob@example.com/x"),
            "https://bob@example.com/x"
        );
        assert_eq!(redact("ssh://git@host:22/repo"), "ssh://git@host:22/repo");
    }

    #[test]
    fn known_token_formats() {
        let sk = format!("sk-{}", "x".repeat(30));
        assert_eq!(redact(&format!("key {sk} used")), "key [REDACTED] used");
        let gh = format!("{}{}", "gh", "p_") + &"Z".repeat(36);
        assert_eq!(redact(&format!("({gh})")), "([REDACTED])");
        // Too short to be a real token: left alone.
        assert_eq!(redact("sk-short"), "sk-short");
        // Embedded in a longer word: not a token boundary.
        assert_eq!(
            redact(&format!("task-{}", "y".repeat(30))),
            format!("task-{}", "y".repeat(30))
        );
    }

    #[test]
    fn pem_private_key_block() {
        let pem = format!(
            "-----BEGIN {k}-----\nABC\n-----END {k}-----",
            k = "RSA PRIVATE KEY"
        );
        assert_eq!(
            redact(&format!("before\n{pem}\nafter")),
            "before\n[REDACTED]\nafter"
        );
        let cert = "-----BEGIN CERTIFICATE-----\nABC\n-----END CERTIFICATE-----";
        assert_eq!(redact(cert), cert, "public certificates are not secrets");
        let truncated = format!("-----BEGIN {}-----\nABC", "PRIVATE KEY");
        assert_eq!(redact(&truncated), "[REDACTED]");
    }

    #[test]
    fn overlapping_detections_merge_into_one_mask() {
        let sk = format!("sk-{}", "q".repeat(30));
        assert_eq!(
            redact(&format!("OPENAI_API_KEY={sk}")),
            "OPENAI_API_KEY=[REDACTED]"
        );
    }

    #[test]
    fn redaction_is_idempotent_and_utf8_safe() {
        let input = format!("ключ password=пароль and token={} ✓", "t".repeat(10));
        let once = redact(&input).into_owned();
        assert_eq!(redact(&once), once);
        assert!(!once.contains("пароль"));
        assert!(once.starts_with("ключ") && once.ends_with('✓'));
    }
}
