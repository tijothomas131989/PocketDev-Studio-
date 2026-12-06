# ADR 0004: Theme engine (seeds → derived tokens → build-time audit)

- Status: Accepted (milestone 0.4)
- Context: Constitution §6 (10 families × Light/Dark = 20 appearances), roadmap Stage 0 item 3,
  FOUNDATION_PLAN findings 10 and 11.

## Decision

1. **Seeds, not palettes, are the source of truth.** Each `themes/<family>.toml` holds five
   colours per mode, written in OKLCH: three background stops and the accent. A designer edits
   these; nothing else is written by hand.
2. **Every other token (93 per appearance) is derived** in the domain crate `pd-theme-model`,
   with OKLab mixing and OKLCH lightness and chroma shifts. Text-like tokens are **solved**:
   a binary search finds the tone of the family hue, closest to mid-grey, that meets its
   contrast target on *every* surface it can sit on. Contrast is correct by construction.
3. **The audit is a build gate.** `pd-ui-slint/build.rs` derives all 20 appearances and runs
   `pd_theme_model::audit_all`. Any issue fails compilation with a precise message (for example
   `[Imperial Gold · Dark] contrast: text_primary on card_b_end is 5.33:1, needs 7:1`). The
   rules:
   - WCAG contrast: primary text and headings ≥ 7:1; body, status and code text ≥ 4.5:1;
     icons, focus ring, input borders and switch tracks ≥ 3:1; ANSI colours ≥ 4.5:1.
   - Visible gradients: adjacent stops differ by ΔE_ok ≥ 0.025.
   - Dark identity: large areas have L ≥ 0.19, chroma ≥ 0.03, and stay within 50° of the
     family hue (no black, no grey, no brown drift).
   - Light identity: large areas have L ≥ 0.80, chroma ≥ 0.008, and are never pure white.
   - Distinct families: mean ΔE_ok of accent plus background stops ≥ 0.06 in each mode.
4. **Generated artefacts** (in `OUT_DIR`): `pd-theme.slint`, the `PocketDevTheme` global with one
   `color` property per token, and `theme_tokens.rs`, a static `[[ThemeTokens; 2]; 10]` table
   plus the Rust → Slint setter. Runtime cost of choosing a theme: a table lookup.
5. **Switching is a Rust-side tween.** `ThemeAnimator` interpolates every token in OKLab over
   240 ms (cubic ease-out) and writes it to the global on each 16 ms timer tick. A switch that
   arrives mid-transition starts from the colours on screen. Reduced Motion makes the switch
   instant, and every Slint-side animation reads `PdMotion` durations. The window is never
   rebuilt, so UI state survives.
6. **Only the theme layer knows colours.** `ui/theme/` holds the token import, the gradient
   brushes (`PdBrush`), the motion and metrics globals, and themed components (cards A/B/C,
   top bar, primary button, switch, swatch, text field, status pill, busy indicator).
   `cargo xtask check-colors`, run in `ci` and in the CI gate, rejects hex literals, colour
   functions, `Colors.*` (except `transparent`) and std-widgets `Palette.*` anywhere else.

## Why

- Hand-maintaining 1,860 values (20 × 93) drifts, and contrast reviews by eye miss failures. The
  first full audit run found 58 real issues: dark highlight cards too light for 7:1 text,
  Ivory's warm stops mixing with its complementary indigo accent into grey, flat light
  gradients, and families too close together. All were fixed in the derivation or the seeds
  before anything shipped.
- OKLab interpolation keeps mid-transition colours perceptually even; sRGB interpolation
  between complementary colours passes through muddy greys.
- Doing the tween in Rust keeps one code path for every platform (including wasm, where
  `std::time::Instant` is unavailable: the animator counts timer ticks), and makes reduced
  motion a single switch.

## Consequences

- Adding a token means: add it to the `theme_tokens!` list, derive it, and add an audit rule
  when it carries text. The Slint global and setter regenerate automatically.
- The light-mode minimum lightness is 0.80 (not 0.85). Accent-tinted highlight surfaces such as
  #CBBBF9 sit near 0.83 and are clearly light; the gallery review confirms this.
- On a slow device a transition takes longer rather than skipping frames (fixed increment per
  tick). That is acceptable for a 240 ms effect.
- `pd-ui-slint` compiles its Slint UI with debug metadata in debug builds only, so UI tests can
  find elements by accessible label and tap them with real pointer events.
