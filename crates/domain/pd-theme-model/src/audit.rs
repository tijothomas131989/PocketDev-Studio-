//! The automated 20-appearance theme audit (roadmap "Every-Build Checklist").
//!
//! Rules, all measured, none eyeballed:
//! 1. **Contrast** (WCAG 2.x): body text ≥ 4.5:1, primary text and headings
//!    ≥ 7:1, icons and control boundaries ≥ 3:1, on every surface they use.
//! 2. **Visible gradients**: adjacent stops of every 3-stop gradient differ
//!    by `ΔE_ok` ≥ [`MIN_STOP_DELTA`].
//! 3. **Dark keeps its hue**: dark large areas are never near-black
//!    (L ≥ [`DARK_FLOOR_L`]), never grey (C ≥ [`DARK_MIN_CHROMA`]) and stay
//!    within [`DARK_MAX_HUE_DRIFT`]° of the family accent.
//! 4. **Light is genuinely light and tinted**: L ≥ [`LIGHT_MIN_L`], C ≥
//!    [`LIGHT_MIN_CHROMA`], never plain white.
//! 5. **Families are distinguishable** in each mode (see [`distinctness`]).

use std::fmt;

use crate::color::{Rgba, contrast_ratio, hue_distance};
use crate::family::{Appearance, ThemeMode};
use crate::tokens::{ACCENT_FILLS, CODE_SURFACES, TEXT_SURFACES, ThemeTokens};

pub use crate::tokens::DARK_FLOOR_L;

/// Minimum `ΔE_ok` between adjacent gradient stops.
pub const MIN_STOP_DELTA: f64 = 0.025;
/// Minimum OKLCH chroma of dark large areas.
pub const DARK_MIN_CHROMA: f64 = 0.03;
/// Maximum OKLCH lightness of dark large areas.
pub const DARK_MAX_L: f64 = 0.55;
/// Maximum hue drift of dark large areas from the family accent, in degrees.
pub const DARK_MAX_HUE_DRIFT: f64 = 50.0;
/// Minimum OKLCH lightness of light large areas.
pub const LIGHT_MIN_L: f64 = 0.80;
/// Minimum OKLCH chroma of light large areas (tinted, not sterile white).
pub const LIGHT_MIN_CHROMA: f64 = 0.008;
/// Minimum [`distinctness`] between two families in the same mode.
pub const MIN_FAMILY_DISTANCE: f64 = 0.06;

/// One failed rule.
#[derive(Debug, Clone, PartialEq)]
pub struct AuditIssue {
    pub appearance: Appearance,
    pub rule: &'static str,
    pub detail: String,
}

impl fmt::Display for AuditIssue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}] {}: {}", self.appearance, self.rule, self.detail)
    }
}

/// Large areas checked by the identity rules (3 and 4).
pub const LARGE_AREAS: &[&str] = &[
    "bg_start",
    "bg_middle",
    "bg_end",
    "surface",
    "surface_elevated",
    "top_bar_start",
    "top_bar_middle",
    "top_bar_end",
    "nav_start",
    "nav_middle",
    "nav_end",
    "card_a_start",
    "card_a_middle",
    "card_a_end",
    "card_b_start",
    "card_b_middle",
    "card_b_end",
    "card_c_start",
    "card_c_middle",
    "card_c_end",
    "code_background",
    "terminal_background",
];

/// Gradients that must visibly progress (rule 2). Card C and the workstation
/// surfaces are excluded on purpose: dense code reads better on a calm
/// surface (Constitution §6.3, "excluded where harmful").
pub const GRADIENTS: &[(&str, [&str; 3])] = &[
    ("background", ["bg_start", "bg_middle", "bg_end"]),
    (
        "top bar",
        ["top_bar_start", "top_bar_middle", "top_bar_end"],
    ),
    ("navigation", ["nav_start", "nav_middle", "nav_end"]),
    ("card A", ["card_a_start", "card_a_middle", "card_a_end"]),
    ("card B", ["card_b_start", "card_b_middle", "card_b_end"]),
    ("primary action", ["fab_start", "fab_middle", "fab_end"]),
];

/// `(foreground, backgrounds, minimum ratio)` for rule 1, shared by both modes.
fn contrast_rules() -> Vec<(&'static str, &'static [&'static str], f64)> {
    let mut rules: Vec<(&str, &[&str], f64)> = vec![
        ("text_primary", TEXT_SURFACES, 7.0),
        ("text_heading", TEXT_SURFACES, 7.0),
        ("text_secondary", TEXT_SURFACES, 4.5),
        ("text_muted", TEXT_SURFACES, 4.5),
        ("text_caption", TEXT_SURFACES, 4.5),
        ("text_section_heading", TEXT_SURFACES, 4.5),
        ("accent_text", TEXT_SURFACES, 4.5),
        ("nav_item", TEXT_SURFACES, 4.5),
        ("nav_item_selected", TEXT_SURFACES, 4.5),
        ("status_success", TEXT_SURFACES, 4.5),
        ("status_warning", TEXT_SURFACES, 4.5),
        ("status_error", TEXT_SURFACES, 4.5),
        ("status_info", TEXT_SURFACES, 4.5),
        ("icon", TEXT_SURFACES, 3.0),
        ("icon_muted", TEXT_SURFACES, 3.0),
        ("focus_ring", TEXT_SURFACES, 3.0),
        ("input_border", TEXT_SURFACES, 3.0),
        ("control_track", TEXT_SURFACES, 3.0),
        ("text_on_accent", ACCENT_FILLS, 4.5),
        ("code_text", CODE_SURFACES, 7.0),
        ("code_comment", CODE_SURFACES, 4.5),
        ("code_keyword", CODE_SURFACES, 4.5),
        ("code_string", CODE_SURFACES, 4.5),
        ("code_number", CODE_SURFACES, 4.5),
        ("code_line_number", CODE_SURFACES, 4.5),
        ("terminal_foreground", &["terminal_background"], 7.0),
        ("terminal_cursor", &["terminal_background"], 3.0),
    ];
    for ansi in [
        "ansi_red",
        "ansi_green",
        "ansi_yellow",
        "ansi_blue",
        "ansi_magenta",
        "ansi_cyan",
        "ansi_bright_red",
        "ansi_bright_green",
        "ansi_bright_yellow",
        "ansi_bright_blue",
        "ansi_bright_magenta",
        "ansi_bright_cyan",
    ] {
        rules.push((ansi, &["terminal_background"], 4.5));
    }
    rules
}

fn get(t: &ThemeTokens, name: &str) -> Rgba {
    // Every name used here is covered by the `names_lookup…` unit test.
    t.get(name).unwrap_or(Rgba::BLACK)
}

/// Checks rules 1–4 for one appearance.
#[must_use]
pub fn audit(appearance: Appearance, t: &ThemeTokens) -> Vec<AuditIssue> {
    let mut issues = Vec::new();
    let mut fail = |rule: &'static str, detail: String| {
        issues.push(AuditIssue {
            appearance,
            rule,
            detail,
        });
    };

    let mut rules = contrast_rules();
    // The "black" and "white" ANSI slots: only the ones meant to be read.
    match appearance.mode {
        ThemeMode::Dark => rules.extend([
            ("ansi_white", &["terminal_background"][..], 4.5),
            ("ansi_bright_white", &["terminal_background"][..], 4.5),
            ("ansi_bright_black", &["terminal_background"][..], 3.0),
        ]),
        ThemeMode::Light => rules.extend([
            ("ansi_black", &["terminal_background"][..], 4.5),
            ("ansi_bright_black", &["terminal_background"][..], 4.5),
            ("ansi_white", &["terminal_background"][..], 3.0),
        ]),
    }
    for (fg, bgs, min) in rules {
        let fg_color = get(t, fg);
        for bg in bgs {
            let ratio = contrast_ratio(fg_color, get(t, bg));
            if ratio < min {
                fail(
                    "contrast",
                    format!("{fg} on {bg} is {ratio:.2}:1, needs {min}:1"),
                );
            }
        }
    }

    for (name, [a, b, c]) in GRADIENTS {
        let [a, b, c] = [get(t, a), get(t, b), get(t, c)].map(Rgba::to_oklab);
        let (d1, d2) = (a.delta_e(b), b.delta_e(c));
        if d1.min(d2) < MIN_STOP_DELTA {
            fail(
                "gradient",
                format!("{name} stops differ by ΔE {d1:.3} / {d2:.3}, needs {MIN_STOP_DELTA}"),
            );
        }
    }

    let family_hue = t.accent.to_oklch().h;
    for name in LARGE_AREAS {
        let c = get(t, name);
        let o = c.to_oklch();
        match appearance.mode {
            ThemeMode::Dark => {
                if o.l < DARK_FLOOR_L - 1e-3 || o.l > DARK_MAX_L {
                    fail(
                        "dark identity",
                        format!("{name} {c} has lightness {:.3}", o.l),
                    );
                }
                if o.c < DARK_MIN_CHROMA {
                    fail(
                        "dark identity",
                        format!("{name} {c} is greyish (chroma {:.3})", o.c),
                    );
                }
                let drift = hue_distance(o.h, family_hue);
                if drift > DARK_MAX_HUE_DRIFT {
                    fail(
                        "dark identity",
                        format!("{name} {c} hue drifts {drift:.0}° from the family"),
                    );
                }
            }
            ThemeMode::Light => {
                if o.l < LIGHT_MIN_L {
                    fail(
                        "light identity",
                        format!("{name} {c} has lightness {:.3}", o.l),
                    );
                }
                if o.c < LIGHT_MIN_CHROMA || c == Rgba::WHITE {
                    fail(
                        "light identity",
                        format!("{name} {c} is untinted (chroma {:.3})", o.c),
                    );
                }
            }
        }
    }
    issues
}

/// How different two appearances of the same mode look: the mean `ΔE_ok` of
/// their accent and their three background stops.
#[must_use]
pub fn distinctness(a: &ThemeTokens, b: &ThemeTokens) -> f64 {
    let pairs = [
        (a.accent, b.accent),
        (a.bg_start, b.bg_start),
        (a.bg_middle, b.bg_middle),
        (a.bg_end, b.bg_end),
    ];
    let total: f64 = pairs
        .iter()
        .map(|(x, y)| x.to_oklab().delta_e(y.to_oklab()))
        .sum();
    total / 4.0
}

/// Runs every rule over a complete set of appearances, including rule 5
/// across families. Returns all issues (empty means the theme set passes).
#[must_use]
pub fn audit_all(appearances: &[(Appearance, ThemeTokens)]) -> Vec<AuditIssue> {
    let mut issues: Vec<AuditIssue> = appearances.iter().flat_map(|(a, t)| audit(*a, t)).collect();
    for (i, (a, ta)) in appearances.iter().enumerate() {
        for (b, tb) in &appearances[i + 1..] {
            if a.mode != b.mode || a.family == b.family {
                continue;
            }
            let d = distinctness(ta, tb);
            if d < MIN_FAMILY_DISTANCE {
                issues.push(AuditIssue {
                    appearance: *a,
                    rule: "distinct families",
                    detail: format!(
                        "too close to {} (distance {d:.3}, needs {MIN_FAMILY_DISTANCE})",
                        b.family
                    ),
                });
            }
        }
    }
    issues
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::Oklch;
    use crate::family::{ModeSeeds, ThemeFamily};

    fn seeds(bg: [(f64, f64, f64); 3], accent: (f64, f64, f64)) -> ModeSeeds {
        let c = |(l, c, h)| Oklch { l, c, h }.to_rgba();
        ModeSeeds {
            background: bg.map(c),
            accent: c(accent),
        }
    }

    fn sample(mode: ThemeMode) -> ThemeTokens {
        let s = match mode {
            ThemeMode::Dark => seeds(
                [
                    (0.24, 0.09, 295.0),
                    (0.30, 0.11, 320.0),
                    (0.34, 0.12, 280.0),
                ],
                (0.74, 0.16, 300.0),
            ),
            ThemeMode::Light => seeds(
                [
                    (0.965, 0.025, 300.0),
                    (0.925, 0.05, 305.0),
                    (0.885, 0.07, 295.0),
                ],
                (0.52, 0.22, 300.0),
            ),
        };
        ThemeTokens::derive(&s, mode)
    }

    #[test]
    fn well_formed_seeds_pass_every_rule() {
        for mode in ThemeMode::ALL {
            let issues = audit(
                Appearance::new(ThemeFamily::PureViolet, mode),
                &sample(mode),
            );
            assert!(issues.is_empty(), "{mode}: {issues:#?}");
        }
    }

    #[test]
    fn black_dark_theme_is_rejected() {
        let s = seeds(
            [(0.05, 0.0, 0.0), (0.08, 0.0, 0.0), (0.10, 0.0, 0.0)],
            (0.74, 0.16, 300.0),
        );
        let t = ThemeTokens::derive(&s, ThemeMode::Dark);
        let issues = audit(
            Appearance::new(ThemeFamily::PureViolet, ThemeMode::Dark),
            &t,
        );
        assert!(
            issues.iter().any(|i| i.rule == "dark identity"),
            "{issues:#?}"
        );
    }

    #[test]
    fn flat_gradient_and_white_light_theme_are_rejected() {
        let s = seeds(
            [(1.0, 0.0, 0.0), (1.0, 0.0, 0.0), (1.0, 0.0, 0.0)],
            (0.52, 0.22, 300.0),
        );
        let t = ThemeTokens::derive(&s, ThemeMode::Light);
        let issues = audit(
            Appearance::new(ThemeFamily::PureViolet, ThemeMode::Light),
            &t,
        );
        assert!(issues.iter().any(|i| i.rule == "gradient"));
        assert!(issues.iter().any(|i| i.rule == "light identity"));
    }

    #[test]
    fn weak_contrast_is_reported_with_the_pair() {
        let mut t = sample(ThemeMode::Light);
        t.text_muted = t.bg_middle;
        let issues = audit(
            Appearance::new(ThemeFamily::PureViolet, ThemeMode::Light),
            &t,
        );
        assert!(
            issues
                .iter()
                .any(|i| i.rule == "contrast" && i.detail.starts_with("text_muted on")),
            "{issues:#?}"
        );
    }

    #[test]
    fn identical_families_are_not_distinct() {
        let t = sample(ThemeMode::Dark);
        let set = [
            (Appearance::new(ThemeFamily::PureViolet, ThemeMode::Dark), t),
            (
                Appearance::new(ThemeFamily::OrchidMagenta, ThemeMode::Dark),
                t,
            ),
        ];
        assert!(distinctness(&t, &t) < 1e-9);
        assert!(
            audit_all(&set)
                .iter()
                .any(|i| i.rule == "distinct families")
        );
    }
}
