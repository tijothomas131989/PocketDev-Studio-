//! The semantic token set (Constitution §6.3) and how every token is derived
//! from a family's seeds.
//!
//! Text-like tokens are *solved*, not picked: each is the lightest (Light
//! mode) or darkest (Dark mode) tone of its hue that still reaches its
//! contrast target on every surface it can sit on. Contrast is therefore
//! correct by construction, and [`crate::audit`] proves it independently.

use crate::color::{Oklch, Rgba, luminance_contrast, mix};
use crate::family::{ModeSeeds, ThemeMode};

macro_rules! theme_tokens {
    ($($(#[doc = $doc:literal])* $name:ident),* $(,)?) => {
        /// Every colour the UI may use. The Slint global `PocketDevTheme`
        /// has one property per field (`snake_case` → `kebab-case`).
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub struct ThemeTokens {
            $($(#[doc = $doc])* pub $name: Rgba,)*
        }

        impl ThemeTokens {
            /// Field names, in declaration order.
            pub const NAMES: &'static [&'static str] = &[$(stringify!($name)),*];

            /// Visits every token in declaration order.
            pub fn for_each(&self, mut f: impl FnMut(&'static str, Rgba)) {
                $(f(stringify!($name), self.$name);)*
            }

            /// Looks a token up by field name.
            #[must_use]
            pub fn get(&self, name: &str) -> Option<Rgba> {
                match name {
                    $(stringify!($name) => Some(self.$name),)*
                    _ => None,
                }
            }

            /// Per-token OKLab interpolation, for animated theme switches.
            #[must_use]
            pub fn lerp(&self, to: &Self, t: f64) -> Self {
                Self { $($name: mix(self.$name, to.$name, t),)* }
            }
        }
    };
}

theme_tokens! {
    /// Root background, three stops at 135°.
    bg_start, bg_middle, bg_end,
    surface, surface_elevated,
    /// Frosted overlay behind sheets and dialogs (translucent).
    glass_overlay,
    top_bar_start, top_bar_middle, top_bar_end,
    nav_start, nav_middle, nav_end, nav_item, nav_item_selected, nav_indicator,
    /// Type A: normal card.
    card_a_start, card_a_middle, card_a_end, card_a_border, card_a_selected_border, card_a_shadow, card_a_glow,
    /// Type B: highlight card (stronger gradient, glow).
    card_b_start, card_b_middle, card_b_end, card_b_border, card_b_selected_border, card_b_shadow, card_b_glow,
    /// Type C: workstation surface (code, terminal, inspector).
    card_c_start, card_c_middle, card_c_end, card_c_border, card_c_selected_border, card_c_shadow, card_c_glow,
    text_primary, text_secondary, text_muted, text_on_accent, text_heading, text_section_heading, text_caption,
    accent, accent_text, icon, icon_muted, focus_ring,
    /// Primary action / FAB gradient.
    fab_start, fab_middle, fab_end, fab_shadow,
    control_track, control_track_on, control_thumb,
    input_background, input_border, input_border_focused,
    chip_background, chip_selected_background,
    divider,
    status_success, status_warning, status_error, status_info,
    code_background, code_text, code_comment, code_keyword, code_string, code_number, code_line_number, code_selection,
    terminal_background, terminal_foreground, terminal_cursor, terminal_selection,
    ansi_black, ansi_red, ansi_green, ansi_yellow, ansi_blue, ansi_magenta, ansi_cyan, ansi_white,
    ansi_bright_black, ansi_bright_red, ansi_bright_green, ansi_bright_yellow, ansi_bright_blue, ansi_bright_magenta, ansi_bright_cyan, ansi_bright_white,
}

/// Opaque surfaces that body text, icons and controls are placed on. Every
/// text token is solved, and audited, against all of them.
pub const TEXT_SURFACES: &[&str] = &[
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
    "nav_indicator",
    "card_a_start",
    "card_a_middle",
    "card_a_end",
    "card_b_start",
    "card_b_middle",
    "card_b_end",
    "card_c_start",
    "card_c_middle",
    "card_c_end",
    "input_background",
    "chip_background",
];

/// Filled surfaces that carry `text_on_accent`.
pub const ACCENT_FILLS: &[&str] = &[
    "accent",
    "fab_start",
    "fab_middle",
    "fab_end",
    "chip_selected_background",
    "control_track_on",
];

/// Surfaces that code text sits on.
pub const CODE_SURFACES: &[&str] = &[
    "code_background",
    "card_c_start",
    "card_c_middle",
    "card_c_end",
];

/// Hues for semantic colours (OKLCH degrees), shared by every family so that
/// "error" always reads as red.
mod hue {
    pub const SUCCESS: f64 = 150.0;
    pub const WARNING: f64 = 75.0;
    pub const ERROR: f64 = 27.0;
    pub const INFO: f64 = 245.0;
    pub const STRING: f64 = 150.0;
    pub const NUMBER: f64 = 55.0;
    /// ANSI red, green, yellow, blue, magenta, cyan.
    pub const ANSI: [f64; 6] = [27.0, 145.0, 95.0, 260.0, 330.0, 200.0];
}

/// Dark-mode large areas never go below this OKLCH lightness ("dark does
/// not mean black"). The audit enforces the same floor.
pub const DARK_FLOOR_L: f64 = 0.19;

fn tone(l: f64, c: f64, h: f64) -> Rgba {
    Oklch { l, c, h }.to_rgba()
}

/// Shifts OKLCH lightness, keeping chroma and hue.
fn lift(c: Rgba, dl: f64) -> Rgba {
    let o = c.to_oklch();
    tone((o.l + dl).clamp(DARK_FLOOR_L, 1.0), o.c, o.h)
}

/// Shifts lightness and scales chroma, keeping hue: a deeper (or paler) tint
/// of the same colour. Used in Light mode so tinted surfaces keep their own
/// hue even when the accent is complementary (Ivory vs Indigo would
/// otherwise mix to grey).
fn deepen(c: Rgba, dl: f64, chroma_scale: f64) -> Rgba {
    let o = c.to_oklch();
    tone((o.l + dl).clamp(0.0, 1.0), o.c * chroma_scale, o.h)
}

/// Rotates hue and shifts lightness.
fn turn(c: Rgba, dh: f64, dl: f64) -> Rgba {
    let o = c.to_oklch();
    tone((o.l + dl).clamp(0.0, 1.0), o.c, o.h + dh)
}

/// Finds the tone of `hue`/`chroma` closest to mid-grey that reaches
/// `target` contrast against every colour in `on`. Light mode searches dark
/// tones, Dark mode light ones. Returns the most extreme tone if none passes
/// (the audit then reports it).
fn solve(mode: ThemeMode, hue: f64, chroma: f64, on: &[Rgba], target: f64) -> Rgba {
    let lum: Vec<f64> = on.iter().map(|c| c.relative_luminance()).collect();
    let passes = |l: f64| {
        let y = tone(l, chroma, hue).relative_luminance();
        lum.iter().all(|&s| luminance_contrast(y, s) >= target)
    };
    // Contrast against a light (dark) set grows monotonically as the tone
    // gets darker (lighter), so a binary search finds the boundary.
    let (mut ok, mut bad) = match mode {
        ThemeMode::Light => (0.0, 0.75),
        ThemeMode::Dark => (1.0, 0.45),
    };
    if !passes(ok) {
        return tone(ok, chroma, hue);
    }
    for _ in 0..20 {
        let mid = f64::midpoint(ok, bad);
        if passes(mid) {
            ok = mid;
        } else {
            bad = mid;
        }
    }
    tone(ok, chroma, hue)
}

impl ThemeTokens {
    /// Derives all tokens of one appearance from its seeds.
    #[must_use]
    #[allow(clippy::too_many_lines)] // one flat, readable recipe
    pub fn derive(seeds: &ModeSeeds, mode: ThemeMode) -> Self {
        let [b0, b1, b2] = seeds.background;
        let accent = seeds.accent;
        let h = accent.to_oklch().h;
        let light = mode == ThemeMode::Light;
        let white = Rgba::WHITE;
        let grad = |f: &dyn Fn(Rgba) -> Rgba| [f(b0), f(b1), f(b2)];
        let pick = |l: Rgba, d: Rgba| if light { l } else { d };

        let surface = pick(mix(b1, white, 0.40), lift(b1, 0.04));
        let surface_elevated = pick(mix(b0, white, 0.45), lift(b1, 0.08));
        let top_bar = if light {
            grad(&|c| mix(deepen(c, -0.02, 1.3), accent, 0.06))
        } else {
            grad(&|c| mix(lift(c, 0.02), accent, 0.08))
        };
        let nav = if light {
            grad(&|c| mix(deepen(c, -0.01, 1.15), accent, 0.04))
        } else {
            grad(&|c| mix(lift(c, 0.02), accent, 0.06))
        };
        let nav_indicator = mix(nav[1], accent, if light { 0.22 } else { 0.18 });
        let card_a = if light {
            grad(&|c| mix(c, white, 0.25))
        } else {
            grad(&|c| lift(c, 0.05))
        };
        let card_b = if light {
            grad(&|c| mix(deepen(c, -0.03, 1.6), accent, 0.08))
        } else {
            grad(&|c| mix(lift(c, 0.02), accent, 0.12))
        };
        let card_c = if light {
            grad(&|c| mix(c, white, 0.50))
        } else {
            grad(&|c| lift(c, -0.015))
        };
        let input_background = pick(mix(b0, white, 0.80), lift(b1, 0.06));
        let chip_background = mix(surface, accent, 0.12);

        let surfaces = [
            b0,
            b1,
            b2,
            surface,
            surface_elevated,
            top_bar[0],
            top_bar[1],
            top_bar[2],
            nav[0],
            nav[1],
            nav[2],
            nav_indicator,
            card_a[0],
            card_a[1],
            card_a[2],
            card_b[0],
            card_b[1],
            card_b[2],
            card_c[0],
            card_c[1],
            card_c[2],
            input_background,
            chip_background,
        ];
        let text = |hue: f64, chroma: f64, target: f64| solve(mode, hue, chroma, &surfaces, target);

        let text_primary = text(h, 0.025, 7.0);
        let text_secondary = text(h, 0.04, 5.5);
        let text_muted = text(h, 0.035, 4.6);
        let text_caption = text(h, 0.03, 4.6);
        let text_heading = text(h, 0.09, 7.0);
        let text_section_heading = text(h, 0.13, 5.0);
        let accent_text = text(h, 0.18, 4.6);
        let icon = text(h, 0.16, 3.2);
        let icon_muted = text(h, 0.04, 3.2);

        let fab = [turn(accent, -12.0, 0.03), accent, turn(accent, 12.0, -0.04)];
        let fills = [accent, fab[0], fab[1], fab[2]];
        let worst = |c: Rgba| {
            fills
                .iter()
                .map(|&f| crate::color::contrast_ratio(c, f))
                .fold(f64::INFINITY, f64::min)
        };
        let dark_ink = tone(0.18, 0.05, h);
        let text_on_accent = if worst(white) >= worst(dark_ink) {
            white
        } else {
            dark_ink
        };

        let shadow = pick(
            tone(0.25, 0.05, h).with_alpha(0x2E),
            tone(0.08, 0.04, h).with_alpha(0x8C),
        );

        // Workstation materials.
        let code_background = card_c[1];
        let code_on = [code_background, card_c[0], card_c[1], card_c[2]];
        let code = |hue: f64, chroma: f64, target: f64| solve(mode, hue, chroma, &code_on, target);
        let terminal_background = pick(mix(b0, white, 0.40), lift(b0, -0.03));
        let term = |hue: f64, chroma: f64, target: f64| {
            solve(mode, hue, chroma, &[terminal_background], target)
        };
        // Bright ANSI colours are lighter than normal ones in both modes.
        let (normal_target, bright_target) = if light { (6.0, 4.6) } else { (4.6, 7.0) };
        let ansi_normal = hue::ANSI.map(|hh| term(hh, 0.15, normal_target));
        let ansi_bright = hue::ANSI.map(|hh| term(hh, 0.17, bright_target));
        let tb_l = terminal_background.to_oklch().l;
        let (ansi_black, ansi_white, ansi_bright_black, ansi_bright_white) = if light {
            (
                term(h, 0.02, 7.0),
                term(h, 0.01, 3.2),
                term(h, 0.02, 4.6),
                tone(tb_l - 0.06, 0.02, h),
            )
        } else {
            (
                tone(tb_l + 0.08, 0.03, h),
                term(h, 0.01, 5.5),
                term(h, 0.02, 3.2),
                term(h, 0.01, 7.0),
            )
        };

        Self {
            bg_start: b0,
            bg_middle: b1,
            bg_end: b2,
            surface,
            surface_elevated,
            glass_overlay: pick(
                mix(b0, white, 0.5).with_alpha(0xB8),
                lift(b1, 0.02).with_alpha(0xC0),
            ),
            top_bar_start: top_bar[0],
            top_bar_middle: top_bar[1],
            top_bar_end: top_bar[2],
            nav_start: nav[0],
            nav_middle: nav[1],
            nav_end: nav[2],
            nav_item: text_secondary,
            nav_item_selected: accent_text,
            nav_indicator,
            card_a_start: card_a[0],
            card_a_middle: card_a[1],
            card_a_end: card_a[2],
            card_a_border: mix(b1, accent, if light { 0.28 } else { 0.32 }),
            card_a_selected_border: accent_text,
            card_a_shadow: shadow,
            card_a_glow: accent.with_alpha(0x26),
            card_b_start: card_b[0],
            card_b_middle: card_b[1],
            card_b_end: card_b[2],
            card_b_border: mix(b1, accent, 0.50),
            card_b_selected_border: accent_text,
            card_b_shadow: shadow,
            card_b_glow: accent.with_alpha(0x66),
            card_c_start: card_c[0],
            card_c_middle: card_c[1],
            card_c_end: card_c[2],
            card_c_border: mix(card_c[1], text_muted, 0.25),
            card_c_selected_border: accent_text,
            card_c_shadow: shadow,
            card_c_glow: accent.with_alpha(0x1A),
            text_primary,
            text_secondary,
            text_muted,
            text_on_accent,
            text_heading,
            text_section_heading,
            text_caption,
            accent,
            accent_text,
            icon,
            icon_muted,
            focus_ring: accent_text,
            fab_start: fab[0],
            fab_middle: fab[1],
            fab_end: fab[2],
            fab_shadow: turn(accent, 0.0, -0.2).with_alpha(0x59),
            control_track: text(h, 0.03, 3.0),
            control_track_on: accent,
            control_thumb: pick(white, tone(0.96, 0.02, h)),
            input_background,
            input_border: text(h, 0.04, 3.0),
            input_border_focused: accent_text,
            chip_background,
            chip_selected_background: accent,
            divider: mix(text_muted, surface, 0.70),
            status_success: text(hue::SUCCESS, 0.14, 4.6),
            status_warning: text(hue::WARNING, 0.14, 4.6),
            status_error: text(hue::ERROR, 0.17, 4.6),
            status_info: text(hue::INFO, 0.14, 4.6),
            code_background,
            code_text: code(h, 0.02, 7.0),
            code_comment: code(h, 0.03, 4.6),
            code_keyword: code(h, 0.15, 4.6),
            code_string: code(hue::STRING, 0.13, 4.6),
            code_number: code(hue::NUMBER, 0.14, 4.6),
            code_line_number: code(h, 0.03, 4.6),
            code_selection: accent.with_alpha(0x55),
            terminal_background,
            terminal_foreground: term(h, 0.015, 7.0),
            terminal_cursor: term(h, 0.18, 4.6),
            terminal_selection: accent.with_alpha(0x55),
            ansi_black,
            ansi_red: ansi_normal[0],
            ansi_green: ansi_normal[1],
            ansi_yellow: ansi_normal[2],
            ansi_blue: ansi_normal[3],
            ansi_magenta: ansi_normal[4],
            ansi_cyan: ansi_normal[5],
            ansi_white,
            ansi_bright_black,
            ansi_bright_red: ansi_bright[0],
            ansi_bright_green: ansi_bright[1],
            ansi_bright_yellow: ansi_bright[2],
            ansi_bright_blue: ansi_bright[3],
            ansi_bright_magenta: ansi_bright[4],
            ansi_bright_cyan: ansi_bright[5],
            ansi_bright_white,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::contrast_ratio;

    fn violet_dark() -> ModeSeeds {
        ModeSeeds {
            background: [
                Oklch {
                    l: 0.24,
                    c: 0.09,
                    h: 295.0,
                }
                .to_rgba(),
                Oklch {
                    l: 0.30,
                    c: 0.11,
                    h: 320.0,
                }
                .to_rgba(),
                Oklch {
                    l: 0.33,
                    c: 0.12,
                    h: 280.0,
                }
                .to_rgba(),
            ],
            accent: Oklch {
                l: 0.74,
                c: 0.16,
                h: 300.0,
            }
            .to_rgba(),
        }
    }

    #[test]
    fn names_lookup_and_iteration_agree() {
        let t = ThemeTokens::derive(&violet_dark(), ThemeMode::Dark);
        let mut seen = Vec::new();
        t.for_each(|name, value| {
            assert_eq!(t.get(name), Some(value));
            seen.push(name);
        });
        assert_eq!(seen, ThemeTokens::NAMES);
        assert_eq!(t.get("deep_black"), None);
        for list in [TEXT_SURFACES, ACCENT_FILLS, CODE_SURFACES] {
            for name in list {
                assert!(t.get(name).is_some(), "{name} is not a token");
            }
        }
    }

    #[test]
    fn solver_hits_its_target_and_stays_close_to_it() {
        let on = [Rgba::rgb(0xF4, 0xEE, 0xFF), Rgba::rgb(0xE0, 0xD0, 0xFF)];
        let c = solve(ThemeMode::Light, 300.0, 0.03, &on, 4.6);
        let worst = on
            .iter()
            .map(|&s| contrast_ratio(c, s))
            .fold(f64::MAX, f64::min);
        assert!((4.6..5.0).contains(&worst), "{worst}");
    }

    #[test]
    fn lerp_reaches_both_ends() {
        let a = ThemeTokens::derive(&violet_dark(), ThemeMode::Dark);
        let b = ThemeTokens::derive(&violet_dark(), ThemeMode::Light);
        assert_eq!(a.lerp(&b, 0.0), a);
        assert_eq!(a.lerp(&b, 1.0), b);
        assert_ne!(a.lerp(&b, 0.5), a);
    }
}
