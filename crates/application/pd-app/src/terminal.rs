//! The Terminal's own data (U5): its settings, the command history and the
//! imported scripts. Each is one record in the encrypted store
//! (`terminal` / `settings.v1`, `history.v1`, `scripts.v1`), written by
//! [`crate::AppController::save_terminal`].
//!
//! Everything here is plain data and text: no window, no session. The
//! presentation layer reads and changes these, and decides when to save.

use std::fmt::Write as _;

use pd_core::Timestamp;

/// Namespace of the Terminal's records.
pub const TERMINAL_NAMESPACE: &str = "terminal";
/// Key of [`TerminalSettings`].
pub const TERMINAL_SETTINGS_KEY: &str = "settings.v1";
/// Key of the [`History`].
pub const HISTORY_KEY: &str = "history.v1";
/// Key of the [`ScriptLibrary`].
pub const SCRIPTS_KEY: &str = "scripts.v1";

/// The terminal's colours.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TerminalColours {
    /// The app theme's terminal colours.
    #[default]
    FollowTheme,
    Midnight,
    Matrix,
    Sunset,
}

impl TerminalColours {
    pub const ALL: [Self; 4] = [
        Self::FollowTheme,
        Self::Midnight,
        Self::Matrix,
        Self::Sunset,
    ];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::FollowTheme => "App theme",
            Self::Midnight => "Midnight",
            Self::Matrix => "Matrix",
            Self::Sunset => "Sunset",
        }
    }

    const fn slug(self) -> &'static str {
        match self {
            Self::FollowTheme => "theme",
            Self::Midnight => "midnight",
            Self::Matrix => "matrix",
            Self::Sunset => "sunset",
        }
    }
}

/// The cursor's shape when the program has not chosen one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CursorStyle {
    #[default]
    Block,
    Bar,
    Underline,
}

impl CursorStyle {
    pub const ALL: [Self; 3] = [Self::Block, Self::Bar, Self::Underline];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Block => "Block",
            Self::Bar => "Bar",
            Self::Underline => "Underline",
        }
    }

    const fn slug(self) -> &'static str {
        match self {
            Self::Block => "block",
            Self::Bar => "bar",
            Self::Underline => "underline",
        }
    }
}

/// Smallest and largest font size, in pixels.
pub const FONT_RANGE: (u8, u8) = (10, 24);
/// Scrollback choices, in lines.
pub const SCROLLBACK_CHOICES: [u32; 4] = [1_000, 5_000, 10_000, 50_000];

/// Settings for every terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalSettings {
    pub font_px: u8,
    pub colours: TerminalColours,
    pub cursor: CursorStyle,
    /// A short vibration on each on-screen key.
    pub haptics: bool,
    /// The screen stays on while the Terminal is shown.
    pub keep_awake: bool,
    /// New output scrolls the view back to the live screen.
    pub follow_output: bool,
    pub scrollback: u32,
}

impl Default for TerminalSettings {
    fn default() -> Self {
        Self {
            font_px: 14,
            colours: TerminalColours::FollowTheme,
            cursor: CursorStyle::Block,
            haptics: true,
            keep_awake: false,
            follow_output: true,
            scrollback: 10_000,
        }
    }
}

fn on_off(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

impl TerminalSettings {
    /// `name=value` lines, as the app's own settings.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        format!(
            "font.px={}\ncolours={}\ncursor={}\nhaptics={}\nkeep_awake={}\nfollow_output={}\nscrollback={}\n",
            self.font_px,
            self.colours.slug(),
            self.cursor.slug(),
            on_off(self.haptics),
            on_off(self.keep_awake),
            on_off(self.follow_output),
            self.scrollback,
        )
        .into_bytes()
    }

    /// Reads a record; what cannot be read keeps its default.
    #[must_use]
    pub fn decode(bytes: &[u8]) -> Self {
        let mut s = Self::default();
        let text = String::from_utf8_lossy(bytes);
        for line in text.lines() {
            let Some((name, value)) = line.split_once('=') else {
                continue;
            };
            let flag = match value {
                "on" => Some(true),
                "off" => Some(false),
                _ => None,
            };
            match name {
                "font.px" => {
                    if let Ok(px) = value.parse::<u8>()
                        && (FONT_RANGE.0..=FONT_RANGE.1).contains(&px)
                    {
                        s.font_px = px;
                    }
                }
                "colours" => {
                    if let Some(c) = TerminalColours::ALL.into_iter().find(|c| c.slug() == value) {
                        s.colours = c;
                    }
                }
                "cursor" => {
                    if let Some(c) = CursorStyle::ALL.into_iter().find(|c| c.slug() == value) {
                        s.cursor = c;
                    }
                }
                "haptics" => s.haptics = flag.unwrap_or(s.haptics),
                "keep_awake" => s.keep_awake = flag.unwrap_or(s.keep_awake),
                "follow_output" => s.follow_output = flag.unwrap_or(s.follow_output),
                "scrollback" => {
                    if let Ok(n) = value.parse::<u32>()
                        && SCROLLBACK_CHOICES.contains(&n)
                    {
                        s.scrollback = n;
                    }
                }
                _ => {}
            }
        }
        s
    }
}

/// Whether a command looks like it carries a secret, and so is not kept.
#[must_use]
pub fn looks_secret(command: &str) -> bool {
    const WORDS: [&str; 8] = [
        "password",
        "passwd",
        "token",
        "secret",
        "api_key",
        "apikey",
        "private_key",
        "authorization:",
    ];
    let lower = command.to_ascii_lowercase();
    if WORDS.iter().any(|w| lower.contains(w)) {
        return true;
    }
    // `export AWS_KEY=…`, `FOO_KEY=… cmd`
    lower.split_whitespace().any(|word| {
        word.split_once('=')
            .is_some_and(|(name, value)| name.ends_with("key") && !value.is_empty())
    })
}

/// One command from the command line or a plain prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryEntry {
    pub command: String,
    /// The terminal it was typed in (its session number, this run only).
    pub terminal: u64,
    pub at: Timestamp,
}

/// Most commands kept.
pub const HISTORY_LIMIT: usize = 500;

/// Commands, oldest first.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct History {
    entries: Vec<HistoryEntry>,
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            c => out.push(c),
        }
    }
    out
}

fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

impl History {
    #[must_use]
    pub fn entries(&self) -> &[HistoryEntry] {
        &self.entries
    }

    /// Adds a command. Blank ones, a repeat of the last one and ones that
    /// look secret are not kept. Returns whether it was added.
    pub fn add(&mut self, command: &str, terminal: u64, at: Timestamp) -> bool {
        let command = command.trim();
        if command.is_empty() || looks_secret(command) {
            return false;
        }
        if self.entries.last().is_some_and(|e| e.command == command) {
            return false;
        }
        self.entries.push(HistoryEntry {
            command: command.to_owned(),
            terminal,
            at,
        });
        if self.entries.len() > HISTORY_LIMIT {
            let extra = self.entries.len() - HISTORY_LIMIT;
            self.entries.drain(..extra);
        }
        true
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Newest first: those containing `query` (case ignored), from one
    /// terminal or all, each command once.
    #[must_use]
    pub fn search(&self, query: &str, terminal: Option<u64>) -> Vec<&HistoryEntry> {
        let query = query.trim().to_lowercase();
        let mut seen = std::collections::HashSet::new();
        self.entries
            .iter()
            .rev()
            .filter(|e| terminal.is_none_or(|t| e.terminal == t))
            .filter(|e| query.is_empty() || e.command.to_lowercase().contains(&query))
            .filter(|e| seen.insert(e.command.as_str()))
            .collect()
    }

    /// One line per command: `millis \t terminal \t command`.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = String::new();
        for e in &self.entries {
            let _ = writeln!(
                out,
                "{}\t{}\t{}",
                e.at.as_unix_millis(),
                e.terminal,
                escape(&e.command)
            );
        }
        out.into_bytes()
    }

    /// Reads a record, skipping lines it cannot read.
    #[must_use]
    pub fn decode(bytes: &[u8]) -> Self {
        let text = String::from_utf8_lossy(bytes);
        let mut h = Self::default();
        for line in text.lines() {
            let mut parts = line.splitn(3, '\t');
            let (Some(at), Some(term), Some(cmd)) = (parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            let (Ok(at), Ok(terminal)) = (at.parse::<i64>(), term.parse::<u64>()) else {
                continue;
            };
            h.entries.push(HistoryEntry {
                command: unescape(cmd),
                terminal,
                at: Timestamp::from_unix_millis(at),
            });
        }
        if h.entries.len() > HISTORY_LIMIT {
            let extra = h.entries.len() - HISTORY_LIMIT;
            h.entries.drain(..extra);
        }
        h
    }
}

/// Largest script kept, in bytes: it is handed to the shell in one
/// environment variable, which Linux caps at 128 KiB.
pub const MAX_SCRIPT_BYTES: usize = 100 * 1024;
/// Most scripts kept.
pub const MAX_SCRIPTS: usize = 64;

/// An imported script.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Script {
    /// A file name: no folders, no leading dot.
    pub name: String,
    pub content: String,
    pub added: Timestamp,
}

/// Why a script cannot be kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScriptError {
    Empty,
    TooLarge(usize),
    NotText,
}

impl std::fmt::Display for ScriptError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Empty => f.write_str("the script is empty"),
            Self::TooLarge(n) => write!(
                f,
                "the script is {} KB; scripts up to {} KB can be imported",
                n.div_ceil(1024),
                MAX_SCRIPT_BYTES / 1024
            ),
            Self::NotText => f.write_str("this is not a text file"),
        }
    }
}

/// A safe file name for a script: the last path part, with anything but
/// letters, digits, `.`, `-` and `_` replaced.
#[must_use]
pub fn script_name(raw: &str) -> String {
    let last = raw
        .rsplit(['/', '\\'])
        .find(|p| !p.trim().is_empty())
        .unwrap_or("")
        .trim();
    let last = last.split(['?', '#']).next().unwrap_or("");
    let mut name: String = last
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .take(64)
        .collect();
    while name.starts_with('.') {
        name.remove(0);
    }
    if name.is_empty() {
        "script.sh".to_owned()
    } else {
        name
    }
}

/// The program that runs a script, from its name. `None`: it is run
/// directly (a `#!` line, or an executable).
#[must_use]
pub fn interpreter(name: &str) -> Option<&'static str> {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    match ext.as_deref() {
        Some("sh" | "bash") => Some("bash"),
        Some("zsh") => Some("zsh"),
        Some("py") => Some("python3"),
        Some("js" | "mjs" | "cjs") => Some("node"),
        Some("rb") => Some("ruby"),
        Some("pl") => Some("perl"),
        Some("ps1") => Some("pwsh"),
        Some("bat" | "cmd") => Some("cmd"),
        _ => None,
    }
}

fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// The `sh -c` line that copies a script (in `$PD_SCRIPT`) into
/// `~/scripts`, and runs it when `run` is set. `bash` falls back to `sh`
/// where it is missing (Android's own shell). The exit code is the script's.
#[must_use]
pub fn install_command(name: &str, executable: bool, run: bool) -> String {
    let path = format!("\"$HOME/scripts/\"{}", quote(name));
    let mut cmd =
        format!("mkdir -p \"$HOME/scripts\" && printf '%s' \"$PD_SCRIPT\" > {path} || exit 1; ");
    if executable {
        let _ = write!(cmd, "chmod +x {path}; ");
    }
    if !run {
        let _ = write!(cmd, "echo \"Saved to ~/scripts/\"{}", quote(name));
        return cmd;
    }
    let _ = write!(cmd, "echo \"\u{25b6} {}\"; ", name.replace('"', ""));
    match interpreter(name) {
        Some("bash") => {
            let _ = write!(
                cmd,
                "if command -v bash >/dev/null 2>&1; then exec bash {path}; else exec sh {path}; fi"
            );
        }
        Some("cmd") => cmd.push_str("echo 'cmd is not available here' >&2; exit 127"),
        Some(program) => {
            let _ = write!(
                cmd,
                "if command -v {program} >/dev/null 2>&1; then exec {program} {path}; \
             else echo '{program} is not installed here' >&2; exit 127; fi"
            );
        }
        None => {
            let _ = write!(cmd, "chmod +x {path}; exec {path}");
        }
    }
    cmd
}

/// The imported scripts, newest last.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ScriptLibrary {
    scripts: Vec<Script>,
}

impl ScriptLibrary {
    #[must_use]
    pub fn scripts(&self) -> &[Script] {
        &self.scripts
    }

    /// Adds a script (replacing one of the same name). Returns its name.
    ///
    /// # Errors
    /// Empty, too large, or not text.
    pub fn add(
        &mut self,
        raw_name: &str,
        content: &[u8],
        at: Timestamp,
    ) -> Result<String, ScriptError> {
        if content.iter().all(u8::is_ascii_whitespace) {
            return Err(ScriptError::Empty);
        }
        if content.len() > MAX_SCRIPT_BYTES {
            return Err(ScriptError::TooLarge(content.len()));
        }
        if content.contains(&0) {
            return Err(ScriptError::NotText);
        }
        let content = String::from_utf8(content.to_vec()).map_err(|_| ScriptError::NotText)?;
        // Windows line ends break `#!` lines and `sh`.
        let content = content.replace("\r\n", "\n");
        let name = script_name(raw_name);
        self.scripts.retain(|s| s.name != name);
        self.scripts.push(Script {
            name: name.clone(),
            content,
            added: at,
        });
        if self.scripts.len() > MAX_SCRIPTS {
            self.scripts.remove(0);
        }
        Ok(name)
    }

    pub fn remove(&mut self, name: &str) {
        self.scripts.retain(|s| s.name != name);
    }

    #[must_use]
    pub fn get(&self, name: &str) -> Option<&Script> {
        self.scripts.iter().find(|s| s.name == name)
    }

    /// Each script: a header line `name \t millis \t bytes`, then its bytes
    /// and a newline.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for s in &self.scripts {
            out.extend_from_slice(
                format!(
                    "{}\t{}\t{}\n",
                    s.name,
                    s.added.as_unix_millis(),
                    s.content.len()
                )
                .as_bytes(),
            );
            out.extend_from_slice(s.content.as_bytes());
            out.push(b'\n');
        }
        out
    }

    /// Reads a record; it stops at the first part it cannot read.
    #[must_use]
    pub fn decode(bytes: &[u8]) -> Self {
        let mut lib = Self::default();
        let mut rest = bytes;
        while let Some(nl) = rest.iter().position(|b| *b == b'\n') {
            let header = String::from_utf8_lossy(&rest[..nl]).into_owned();
            let mut parts = header.splitn(3, '\t');
            let (Some(name), Some(at), Some(len)) = (parts.next(), parts.next(), parts.next())
            else {
                break;
            };
            let (Ok(at), Ok(len)) = (at.parse::<i64>(), len.parse::<usize>()) else {
                break;
            };
            let body = &rest[nl + 1..];
            if body.len() < len {
                break;
            }
            let Ok(content) = String::from_utf8(body[..len].to_vec()) else {
                break;
            };
            lib.scripts.push(Script {
                name: script_name(name),
                content,
                added: Timestamp::from_unix_millis(at),
            });
            rest = body.get(len + 1..).unwrap_or(&[]);
        }
        lib
    }
}

/// Hosts a script may be fetched from.
pub const SCRIPT_HOSTS: [&str; 3] = [
    "raw.githubusercontent.com",
    "gist.githubusercontent.com",
    "github.com",
];

/// The raw-file address for a GitHub file address: `github.com/o/r/blob/
/// branch/path` becomes `raw.githubusercontent.com/o/r/branch/path`; raw
/// and gist addresses are kept.
///
/// # Errors
/// Not an https address on one of [`SCRIPT_HOSTS`], or not a file.
pub fn github_raw_url(input: &str) -> Result<String, String> {
    const HELP: &str =
        "Use a GitHub file address (github.com/…/blob/… or raw.githubusercontent.com/…)";
    let url = input.trim();
    let url = if url.contains("://") {
        url.to_owned()
    } else {
        format!("https://{url}")
    };
    let Some(rest) = url.strip_prefix("https://") else {
        return Err(HELP.to_owned());
    };
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = host.to_ascii_lowercase();
    if !SCRIPT_HOSTS.contains(&host.as_str()) || path.is_empty() {
        return Err(HELP.to_owned());
    }
    if host != "github.com" {
        return Ok(format!("https://{host}/{path}"));
    }
    let parts: Vec<&str> = path.split('/').collect();
    match parts.as_slice() {
        [owner, repo, "blob" | "raw", branch, file @ ..] if !file.is_empty() => Ok(format!(
            "https://raw.githubusercontent.com/{owner}/{repo}/{branch}/{}",
            file.join("/")
        )),
        _ => Err(HELP.to_owned()),
    }
}

/// Whether an environment variable's value should be hidden.
#[must_use]
pub fn is_secret_name(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    [
        "KEY",
        "TOKEN",
        "SECRET",
        "PASSWORD",
        "PASSWD",
        "AUTH",
        "CREDENTIAL",
        "COOKIE",
        "SESSION",
    ]
    .iter()
    .any(|w| upper.contains(w))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(ms: i64) -> Timestamp {
        Timestamp::from_unix_millis(ms)
    }

    #[test]
    fn settings_round_trip_and_bad_values_keep_defaults() {
        let s = TerminalSettings {
            font_px: 18,
            colours: TerminalColours::Matrix,
            cursor: CursorStyle::Bar,
            haptics: false,
            keep_awake: true,
            follow_output: false,
            scrollback: 50_000,
        };
        assert_eq!(TerminalSettings::decode(&s.encode()), s);
        let bad = TerminalSettings::decode(
            b"font.px=99\ncolours=neon\nscrollback=7\nfuture=1\nhaptics=maybe",
        );
        assert_eq!(bad, TerminalSettings::default());
    }

    #[test]
    fn secrets_are_recognised() {
        for cmd in [
            "export OPENAI_API_KEY=sk-123",
            "AWS_SECRET_ACCESS_KEY=x aws s3 ls",
            "curl -H 'Authorization: Bearer x' https://a",
            "mysql --password=hunter2",
            "gh auth login --with-token",
            "FOO_KEY=abc ./run",
        ] {
            assert!(looks_secret(cmd), "{cmd}");
        }
        for cmd in [
            "ls -la",
            "git push",
            "cargo build --release",
            "echo key",
            "ssh-keygen",
        ] {
            assert!(!looks_secret(cmd), "{cmd}");
        }
    }

    #[test]
    fn history_skips_blanks_repeats_and_secrets_and_searches_newest_first() {
        let mut h = History::default();
        assert!(h.add("ls", 1, at(1)));
        assert!(!h.add("ls", 1, at(2)));
        assert!(!h.add("   ", 1, at(3)));
        assert!(!h.add("export TOKEN=abc", 1, at(4)));
        assert!(h.add("cargo test", 2, at(5)));
        assert!(h.add("ls", 2, at(6)));
        let all: Vec<&str> = h
            .search("", None)
            .iter()
            .map(|e| e.command.as_str())
            .collect();
        assert_eq!(all, ["ls", "cargo test"]);
        let one: Vec<&str> = h
            .search("", Some(1))
            .iter()
            .map(|e| e.command.as_str())
            .collect();
        assert_eq!(one, ["ls"]);
        assert_eq!(h.search("CARGO", None).len(), 1);
        h.clear();
        assert!(h.entries().is_empty());
    }

    #[test]
    fn history_round_trips_odd_text_and_stays_bounded() {
        let mut h = History::default();
        h.add("printf 'a\\tb'\tx", 3, at(10));
        h.add("echo \"two\nlines\"", 3, at(11));
        assert_eq!(History::decode(&h.encode()), h);
        for i in 0..(HISTORY_LIMIT + 20) {
            h.add(&format!("cmd {i}"), 1, at(20));
        }
        assert_eq!(h.entries().len(), HISTORY_LIMIT);
        assert_eq!(
            h.entries()[HISTORY_LIMIT - 1].command,
            format!("cmd {}", HISTORY_LIMIT + 19)
        );
    }

    #[test]
    fn script_names_are_made_safe() {
        assert_eq!(
            script_name("https://raw.githubusercontent.com/a/b/main/run-tests.sh"),
            "run-tests.sh"
        );
        assert_eq!(script_name("../../etc/passwd"), "passwd");
        assert_eq!(script_name("my script (1).py"), "my_script__1_.py");
        assert_eq!(script_name(".hidden"), "hidden");
        assert_eq!(script_name(""), "script.sh");
        assert_eq!(script_name("x.sh?token=1"), "x.sh");
    }

    #[test]
    fn scripts_are_checked_replaced_and_round_trip() {
        let mut lib = ScriptLibrary::default();
        assert_eq!(lib.add("a.sh", b"  \n", at(1)), Err(ScriptError::Empty));
        assert_eq!(
            lib.add("a.bin", b"\x00\x01", at(1)),
            Err(ScriptError::NotText)
        );
        let big = vec![b'a'; MAX_SCRIPT_BYTES + 1];
        assert!(matches!(
            lib.add("big.sh", &big, at(1)),
            Err(ScriptError::TooLarge(_))
        ));
        assert_eq!(
            lib.add("dir/a.sh", b"echo 1\r\n", at(1)).as_deref(),
            Ok("a.sh")
        );
        assert_eq!(
            lib.get("a.sh").map(|s| s.content.as_str()),
            Some("echo 1\n")
        );
        lib.add("a.sh", b"echo 2\n", at(2)).ok();
        lib.add("t.py", b"print('\xc3\xa9\\n')\n", at(3)).ok();
        assert_eq!(lib.scripts().len(), 2);
        assert_eq!(ScriptLibrary::decode(&lib.encode()), lib);
        lib.remove("a.sh");
        assert_eq!(lib.scripts().len(), 1);
    }

    #[test]
    fn scripts_run_with_the_right_program() {
        assert_eq!(interpreter("run-tests.sh"), Some("bash"));
        assert_eq!(interpreter("x.PY"), Some("python3"));
        assert_eq!(interpreter("build"), None);
        let c = install_command("t.py", true, true);
        assert!(c.contains("chmod +x \"$HOME/scripts/\"'t.py'"));
        assert!(c.contains("exec python3"));
        let c = install_command("it's.sh", false, false);
        assert!(!c.contains("chmod"));
        assert!(c.contains(r"'it'\''s.sh'"));
        assert!(c.contains("Saved to"));
    }

    #[test]
    fn the_install_line_works_in_a_real_shell() {
        if !cfg!(unix)
            || std::process::Command::new("sh")
                .arg("-c")
                .arg("true")
                .status()
                .is_err()
        {
            return;
        }
        let home = std::env::temp_dir().join(format!("pd-script-{}", std::process::id()));
        std::fs::create_dir_all(&home).ok();
        let out = std::process::Command::new("sh")
            .arg("-c")
            .arg(install_command("t.sh", true, true))
            .env("HOME", &home)
            .env("PD_SCRIPT", "echo \"hi $1\"; exit 3\n")
            .output()
            .expect("sh runs");
        assert_eq!(out.status.code(), Some(3));
        assert!(String::from_utf8_lossy(&out.stdout).contains("hi"));
        assert!(home.join("scripts/t.sh").exists());
        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn github_addresses_become_raw_ones() {
        assert_eq!(
            github_raw_url("https://github.com/o/r/blob/main/ci/run-tests.sh").as_deref(),
            Ok("https://raw.githubusercontent.com/o/r/main/ci/run-tests.sh")
        );
        assert_eq!(
            github_raw_url("raw.githubusercontent.com/o/r/main/x.py").as_deref(),
            Ok("https://raw.githubusercontent.com/o/r/main/x.py")
        );
        assert!(github_raw_url("https://github.com/o/r").is_err());
        assert!(github_raw_url("http://raw.githubusercontent.com/o/r/main/x").is_err());
        assert!(github_raw_url("https://evil.example/x.sh").is_err());
        assert!(github_raw_url("https://github.com.evil.example/o/r/blob/m/x").is_err());
    }

    #[test]
    fn secret_variables_are_masked() {
        assert!(is_secret_name("GITHUB_TOKEN"));
        assert!(is_secret_name("aws_secret_access_key"));
        assert!(!is_secret_name("PATH"));
        assert!(!is_secret_name("HOME"));
    }
}
