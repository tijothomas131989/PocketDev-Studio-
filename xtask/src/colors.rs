//! `check-colors`: no colour literal may appear in a `.slint` file outside the
//! theme layer (`crates/presentation/pd-ui-slint/ui/theme/`). Screens must use
//! `PocketDevTheme` tokens (Constitution §6.1: zero screen-local palettes).
//!
//! Flagged outside the theme layer: hex colours (`#7c3aed`), colour functions
//! (`rgb(`, `rgba(`, `hsv(`, `oklch(`), named `Colors.*` except
//! `Colors.transparent`, and std-widgets' `Palette.*`, which bypasses the theme.
//! Text inside string literals and comments is ignored.

use std::path::{Path, PathBuf};

/// Directory (relative to the workspace root) allowed to define colours.
pub const THEME_DIR: &str = "crates/presentation/pd-ui-slint/ui/theme";

#[derive(Debug, PartialEq, Eq)]
pub struct Finding {
    pub line: usize,
    pub what: String,
}

/// Returns the code of `source` with comments and string contents blanked
/// out (newlines kept, so line numbers stay correct).
fn code_only(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut chars = source.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                out.push('"');
                while let Some(s) = chars.next() {
                    match s {
                        '\\' => {
                            chars.next();
                            out.push(' ');
                        }
                        '"' => break,
                        '\n' => out.push('\n'),
                        _ => out.push(' '),
                    }
                }
                out.push('"');
            }
            '/' if chars.peek() == Some(&'/') => {
                for s in chars.by_ref() {
                    if s == '\n' {
                        out.push('\n');
                        break;
                    }
                }
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let mut prev = ' ';
                for s in chars.by_ref() {
                    if s == '\n' {
                        out.push('\n');
                    }
                    if prev == '*' && s == '/' {
                        break;
                    }
                    prev = s;
                }
            }
            _ => out.push(c),
        }
    }
    out
}

fn is_ident(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

/// Scans one `.slint` source.
pub fn scan(source: &str) -> Vec<Finding> {
    let mut findings = Vec::new();
    for (i, line) in code_only(source).lines().enumerate() {
        let mut report = |what: String| findings.push(Finding { line: i + 1, what });
        let bytes: Vec<char> = line.chars().collect();
        for (pos, &c) in bytes.iter().enumerate() {
            if c != '#' || (pos > 0 && is_ident(bytes[pos - 1])) {
                continue;
            }
            let digits = bytes[pos + 1..]
                .iter()
                .take_while(|d| d.is_ascii_hexdigit())
                .count();
            let after = bytes.get(pos + 1 + digits).copied();
            if matches!(digits, 3 | 4 | 6 | 8) && !after.is_some_and(is_ident) {
                let lit: String = bytes[pos..=pos + digits].iter().collect();
                report(format!("colour literal {lit}"));
            }
        }
        for func in ["rgb(", "rgba(", "hsv(", "oklch("] {
            let mut from = 0;
            while let Some(found) = line[from..].find(func) {
                let at = from + found;
                if !line[..at].chars().next_back().is_some_and(is_ident) {
                    report(format!("colour function {func}…)"));
                }
                from = at + func.len();
            }
        }
        for (prefix, allowed) in [("Colors.", Some("Colors.transparent")), ("Palette.", None)] {
            let mut from = 0;
            while let Some(found) = line[from..].find(prefix) {
                let at = from + found;
                let word_start = !line[..at].chars().next_back().is_some_and(is_ident);
                let rest = &line[at..];
                let is_allowed = allowed
                    .is_some_and(|a| rest.starts_with(a) && !rest[a.len()..].starts_with(is_ident));
                if word_start && !is_allowed {
                    let name: String = rest
                        .chars()
                        .take_while(|&c| is_ident(c) || c == '.')
                        .collect();
                    report(format!("{name} bypasses PocketDevTheme"));
                }
                from = at + prefix.len();
            }
        }
    }
    findings
}

fn slint_files(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if path.is_dir() {
            if name != "target" && !name.starts_with('.') {
                slint_files(&path, out)?;
            }
        } else if path
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("slint"))
        {
            out.push(path);
        }
    }
    Ok(())
}

/// Scans every `.slint` file in `crates/`, `apps/` and `spikes/` outside [`THEME_DIR`].
pub fn check(root: &Path) -> Result<usize, Vec<String>> {
    let mut files = Vec::new();
    for dir in ["crates", "apps", "spikes"] {
        slint_files(&root.join(dir), &mut files).map_err(|e| vec![format!("{dir}: {e}")])?;
    }
    let theme_dir = root.join(THEME_DIR);
    let mut problems = Vec::new();
    let mut scanned = 0;
    for file in files.iter().filter(|f| !f.starts_with(&theme_dir)) {
        scanned += 1;
        let source =
            std::fs::read_to_string(file).map_err(|e| vec![format!("{}: {e}", file.display())])?;
        let shown = file
            .strip_prefix(root)
            .unwrap_or(file)
            .display()
            .to_string();
        problems.extend(
            scan(&source)
                .into_iter()
                .map(|f| format!("{shown}:{}: {}", f.line, f.what)),
        );
    }
    if problems.is_empty() {
        Ok(scanned)
    } else {
        Err(problems)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn whats(src: &str) -> Vec<String> {
        scan(src)
            .into_iter()
            .map(|f| format!("{}: {}", f.line, f.what))
            .collect()
    }

    #[test]
    fn flags_every_kind_of_literal() {
        let src = "Rectangle {\n  background: #7c3aed;\n  border-color: rgba(0, 0, 0, 50%);\n  color: Colors.red;\n  x: Palette.background;\n}";
        assert_eq!(
            whats(src),
            [
                "2: colour literal #7c3aed",
                "3: colour function rgba(…)",
                "4: Colors.red bypasses PocketDevTheme",
                "5: Palette.background bypasses PocketDevTheme"
            ]
        );
    }

    #[test]
    fn ignores_strings_comments_tokens_and_transparent() {
        let src = "// #ffffff in a comment\nText { text: \"#1 // rgb(1,2,3) \\\" #abc\"; }\n/* Colors.red\n #000 */\nRectangle { background: Colors.transparent; color: PocketDevTheme.text-primary; }\nx: my-rgb(1);";
        assert!(whats(src).is_empty(), "{:?}", whats(src));
    }

    #[test]
    fn line_numbers_survive_multiline_comments_and_strings() {
        let src = "/* a\nb */\nText { text: \"x\ny\"; }\nc: #123;";
        assert_eq!(whats(src), ["5: colour literal #123"]);
    }

    #[test]
    fn transparent_prefix_does_not_hide_other_names() {
        assert_eq!(whats("c: Colors.transparentish;").len(), 1);
    }
}
