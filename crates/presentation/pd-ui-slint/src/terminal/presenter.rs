//! Pure presenters for the Terminal screen (U4/U5): what the header, tabs,
//! inspector strip and sheets say, from the domain's values. No window.

use pd_app::terminal::TerminalColours;
use pd_session::{EnvironmentKind, SessionState};
use pd_terminal::{Palette, Rgb};

/// `PdTerminal.run-state`: 0 none, 1 running, 2 paused, 3 stopped,
/// 4 failed, 5 starting, 6 stopping.
#[must_use]
pub fn run_state(state: Option<&SessionState>, stopping: bool) -> i32 {
    match state {
        None | Some(SessionState::Closed) => 0,
        Some(SessionState::Running | SessionState::Paused) if stopping => 6,
        Some(SessionState::Running) => 1,
        Some(SessionState::Paused) => 2,
        Some(SessionState::Exited(_)) => 3,
        Some(SessionState::Failed(_)) => 4,
        Some(SessionState::Starting) => 5,
    }
}

/// `TerminalTab.state`: 0 starting, 1 running, 2 paused, 3 stopped,
/// 4 failed.
#[must_use]
pub fn tab_state(state: &SessionState) -> i32 {
    match state {
        SessionState::Starting => 0,
        SessionState::Running => 1,
        SessionState::Paused => 2,
        SessionState::Exited(_) | SessionState::Closed => 3,
        SessionState::Failed(_) => 4,
    }
}

/// `TerminalTab.kind` and the tiles' kind: 0 this device, 1 a Linux
/// environment, 2 a remote machine.
#[must_use]
pub fn kind_of(kind: &EnvironmentKind) -> i32 {
    match kind {
        EnvironmentKind::Local => 0,
        EnvironmentKind::Proot => 1,
        EnvironmentKind::RemoteGateway | EnvironmentKind::Ssh => 2,
    }
}

/// The tab's second line: the shell, or how the program ended.
#[must_use]
pub fn tab_detail(state: &SessionState, shell: &str) -> String {
    match state {
        SessionState::Exited(Some(code)) => format!("exit {code}"),
        SessionState::Exited(None) => "stopped".into(),
        SessionState::Failed(_) => "failed".into(),
        _ => shell.to_owned(),
    }
}

/// `00:03:12`, or `1d 02:03:04` past a day.
#[must_use]
pub fn clock_text(ms: u64) -> String {
    let s = ms / 1000;
    let (d, h, m, s) = (s / 86_400, s / 3600 % 24, s / 60 % 60, s % 60);
    if d > 0 {
        format!("{d}d {h:02}:{m:02}:{s:02}")
    } else {
        format!("{h:02}:{m:02}:{s:02}")
    }
}

/// The header's state and uptime.
#[must_use]
pub fn run_label(state: Option<&SessionState>, stopping: bool, uptime_ms: Option<u64>) -> String {
    let up = uptime_ms.map(clock_text);
    match (state, stopping) {
        (None | Some(SessionState::Closed), _) => "No terminal".into(),
        (Some(SessionState::Running | SessionState::Paused), true) => "Stopping…".into(),
        (Some(SessionState::Running), _) => {
            up.map_or("Running".into(), |u| format!("Running · {u}"))
        }
        (Some(SessionState::Paused), _) => up.map_or("Paused".into(), |u| format!("Paused · {u}")),
        (Some(SessionState::Starting), _) => "Starting…".into(),
        (Some(SessionState::Exited(Some(c))), _) => format!("Stopped · exit {c}"),
        (Some(SessionState::Exited(None)), _) => "Stopped".into(),
        (Some(SessionState::Failed(_)), _) => "Failed to start".into(),
    }
}

/// `sh · aarch64 · 80×24`
#[must_use]
pub fn info_line(shell: &str, arch: &str, cols: usize, lines: usize) -> String {
    format!("{shell} · {arch} · {cols}×{lines}")
}

/// `42.1 MB`
#[must_use]
pub fn bytes_text(n: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if n < 1024 {
        return format!("{n} B");
    }
    #[allow(clippy::cast_precision_loss)]
    let mut v = n as f64 / 1024.0;
    let mut unit = 0;
    while v >= 1024.0 && unit + 1 < UNITS.len() {
        v /= 1024.0;
        unit += 1;
    }
    if v >= 100.0 {
        format!("{v:.0} {}", UNITS[unit])
    } else {
        format!("{v:.1} {}", UNITS[unit])
    }
}

/// CPU use between two readings, as a percentage of one core (as `top`).
#[must_use]
pub fn cpu_percent(before_ms: u64, now_ms: u64, elapsed_ms: u64) -> f32 {
    if elapsed_ms == 0 {
        return 0.0;
    }
    #[allow(clippy::cast_precision_loss)]
    let pct = now_ms.saturating_sub(before_ms) as f32 * 100.0 / elapsed_ms as f32;
    pct.max(0.0)
}

/// `3.2%`
#[must_use]
pub fn percent_text(pct: f32) -> String {
    if pct >= 10.0 {
        format!("{pct:.0}%")
    } else {
        format!("{pct:.1}%")
    }
}

/// "just now", "5 min ago", "3 h ago", "2 days ago".
#[must_use]
pub fn age_text(ms: u64) -> String {
    let min = ms / 60_000;
    match min {
        0 => "just now".into(),
        1..=59 => format!("{min} min ago"),
        60..=1439 => format!("{} h ago", min / 60),
        1440..=2879 => "yesterday".into(),
        _ => format!("{} days ago", min / 1440),
    }
}

/// Lines in a copied text, for the toast.
#[must_use]
pub fn copied_toast(text: &str) -> String {
    match text.lines().count() {
        0 => "Nothing to copy yet".into(),
        1 => "Output copied · 1 line".into(),
        n => format!("Output copied · {n} lines"),
    }
}

/// A start folder typed in the New terminal sheet: the working folder to
/// start in (absolute), and a `cd` for the shell to run first (a folder
/// under home, which only the environment can resolve).
#[must_use]
pub fn start_folder(raw: &str) -> (Option<String>, Option<String>) {
    let raw = raw.trim();
    if raw.is_empty() || raw == "~" || raw == "~/" {
        return (None, None);
    }
    if raw.starts_with('/') {
        return (Some(raw.to_owned()), None);
    }
    let rel = raw.strip_prefix("~/").unwrap_or(raw);
    let quoted = format!("'{}'", rel.replace('\'', r"'\''"));
    (None, Some(format!("cd \"$HOME\"/{quoted}\r")))
}

fn hex(v: u32) -> Rgb {
    let [_, r, g, b] = v.to_be_bytes();
    [r, g, b]
}

/// The colours of a terminal scheme; `None` follows the app theme.
#[must_use]
pub fn scheme(colours: TerminalColours) -> Option<(Palette, (Rgb, u8))> {
    let (ansi, fg, bg, cursor, sel): ([u32; 16], u32, u32, u32, u32) = match colours {
        TerminalColours::FollowTheme => return None,
        TerminalColours::Midnight => (
            [
                0x1b_1e_2b, 0xf0_71_78, 0xc3_e8_8d, 0xff_cb_6b, 0x82_aa_ff, 0xc7_92_ea, 0x89_dd_ff,
                0xd0_d6_f0, 0x4b_52_6d, 0xff_8b_92, 0xdd_ff_a7, 0xff_e5_85, 0x9c_c4_ff, 0xe1_ac_ff,
                0xa3_f7_ff, 0xff_ff_ff,
            ],
            0xc8_d3_f5,
            0x0b_10_20,
            0x82_aa_ff,
            0x2a_35_5c,
        ),
        TerminalColours::Matrix => (
            [
                0x00_14_00,
                0x2e_cc_40,
                0x39_ff_14,
                0x9a_ff_4d,
                0x1a_9e_3a,
                0x004c_d964,
                0x7d_ff_9b,
                0xb8_ff_c4,
                0x1f_4d_25,
                0x5c_ff_6e,
                0x8c_ff_7a,
                0xc4_ff_8a,
                0x3d_d1_5c,
                0x7a_ff_93,
                0xa8_ff_bd,
                0xe6_ff_ea,
            ],
            0x33_ff_66,
            0x00_08_00,
            0x39_ff_14,
            0x0f_3d_17,
        ),
        TerminalColours::Sunset => (
            [
                0x2b_1b_2e, 0xff_6b_6b, 0xa8_e6_a1, 0xff_d1_66, 0x7a_a2_f7, 0xff_8f_ab, 0x7f_db_ca,
                0xf8_e1_d0, 0x5a_40_5e, 0xff_8e_8e, 0xc2_f5_bd, 0xff_e0_8a, 0x9a_bc_ff, 0xff_af_c5,
                0xa3_ef_e0, 0xff_f6_ec,
            ],
            0xff_d8_b0,
            0x24_14_26,
            0x00ff_9e64,
            0x5c_34_4f,
        ),
    };
    let palette = Palette {
        ansi: ansi.map(hex),
        foreground: hex(fg),
        background: hex(bg),
        cursor: hex(cursor),
        selection: hex(sel),
    };
    Some((palette, (hex(sel), 200)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn states_map_to_the_screen_and_tabs() {
        assert_eq!(run_state(None, false), 0);
        assert_eq!(run_state(Some(&SessionState::Running), false), 1);
        assert_eq!(run_state(Some(&SessionState::Running), true), 6);
        assert_eq!(run_state(Some(&SessionState::Paused), false), 2);
        assert_eq!(run_state(Some(&SessionState::Exited(Some(0))), false), 3);
        assert_eq!(run_state(Some(&SessionState::Failed("x".into())), false), 4);
        assert_eq!(tab_state(&SessionState::Paused), 2);
        assert_eq!(tab_detail(&SessionState::Exited(Some(2)), "sh"), "exit 2");
        assert_eq!(tab_detail(&SessionState::Running, "sh"), "sh");
        assert_eq!(kind_of(&EnvironmentKind::Proot), 1);
    }

    #[test]
    fn labels_read_well() {
        assert_eq!(clock_text(192_000), "00:03:12");
        assert_eq!(clock_text(90_061_000), "1d 01:01:01");
        assert_eq!(
            run_label(Some(&SessionState::Running), false, Some(5_000)),
            "Running · 00:00:05"
        );
        assert_eq!(
            run_label(Some(&SessionState::Paused), false, Some(5_000)),
            "Paused · 00:00:05"
        );
        assert_eq!(
            run_label(Some(&SessionState::Exited(Some(0))), false, None),
            "Stopped · exit 0"
        );
        assert_eq!(
            run_label(Some(&SessionState::Running), true, None),
            "Stopping…"
        );
        assert_eq!(run_label(None, false, None), "No terminal");
        assert_eq!(info_line("sh", "aarch64", 80, 24), "sh · aarch64 · 80×24");
        assert_eq!(bytes_text(512), "512 B");
        assert_eq!(bytes_text(44_150_000), "42.1 MB");
        assert_eq!(bytes_text(3 << 30), "3.0 GB");
        assert_eq!(percent_text(3.21), "3.2%");
        assert_eq!(percent_text(45.6), "46%");
        assert_eq!(age_text(30_000), "just now");
        assert_eq!(age_text(5 * 60_000), "5 min ago");
        assert_eq!(age_text(3 * 3_600_000), "3 h ago");
        assert_eq!(age_text(5 * 86_400_000), "5 days ago");
        assert_eq!(copied_toast("a\nb\nc"), "Output copied · 3 lines");
        assert_eq!(copied_toast(""), "Nothing to copy yet");
    }

    #[test]
    fn cpu_use_is_per_core() {
        assert!((cpu_percent(1_000, 1_500, 1_000) - 50.0).abs() < 0.01);
        assert!((cpu_percent(1_000, 3_000, 1_000) - 200.0).abs() < 0.01);
        assert!(cpu_percent(5, 1, 1_000).abs() < 0.01);
        assert!(cpu_percent(0, 10, 0).abs() < 0.01);
    }

    #[test]
    fn start_folders_become_a_folder_or_a_cd() {
        assert_eq!(start_folder(""), (None, None));
        assert_eq!(start_folder(" ~ "), (None, None));
        assert_eq!(start_folder("/tmp"), (Some("/tmp".into()), None));
        assert_eq!(
            start_folder("~/projects/app"),
            (None, Some("cd \"$HOME\"/'projects/app'\r".into()))
        );
        assert_eq!(
            start_folder("it's"),
            (None, Some("cd \"$HOME\"/'it'\\''s'\r".into()))
        );
    }

    #[test]
    fn schemes_have_their_own_colours_and_theme_has_none() {
        assert!(scheme(TerminalColours::FollowTheme).is_none());
        for c in [
            TerminalColours::Midnight,
            TerminalColours::Matrix,
            TerminalColours::Sunset,
        ] {
            let (p, _) = scheme(c).expect("a scheme");
            assert_ne!(p.foreground, p.background, "{c:?}");
        }
    }
}
