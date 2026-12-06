//! Colour science: sRGB, OKLab / OKLCH (Björn Ottosson, 2020) and WCAG 2.x
//! contrast. Pure `f64` math, no dependencies.
//!
//! OKLab is perceptually uniform, so it is used for mixing, interpolation
//! and colour differences: `ΔE_ok` of about 0.02 is the threshold where two
//! flat colours start to look different.

use std::fmt;

use serde::Deserialize;

/// An 8-bit sRGB colour with straight (non-premultiplied) alpha.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
#[serde(try_from = "String")]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

/// A colour string that is neither `#RRGGBB`, `#RRGGBBAA` nor `oklch(L C H)`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid colour {0:?}: expected #RRGGBB, #RRGGBBAA or oklch(L C H)")]
pub struct ColorParseError(pub String);

impl Rgba {
    pub const WHITE: Self = Self::rgb(0xFF, 0xFF, 0xFF);
    pub const BLACK: Self = Self::rgb(0, 0, 0);

    /// An opaque colour.
    #[must_use]
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 0xFF }
    }

    #[must_use]
    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    /// The same colour with a different alpha.
    #[must_use]
    pub const fn with_alpha(self, a: u8) -> Self {
        Self { a, ..self }
    }

    /// Parses `#RRGGBB`, `#RRGGBBAA` or `oklch(L C H)` (L in 0–1, H in
    /// degrees). OKLCH values outside the sRGB gamut are mapped into it by
    /// reducing chroma, which keeps lightness and hue.
    pub fn parse(text: &str) -> Result<Self, ColorParseError> {
        let err = || ColorParseError(text.to_owned());
        let t = text.trim();
        if let Some(hex) = t.strip_prefix('#') {
            let byte = |i: usize| {
                hex.get(i..i + 2)
                    .and_then(|s| u8::from_str_radix(s, 16).ok())
                    .ok_or_else(err)
            };
            return match hex.len() {
                6 => Ok(Self::rgb(byte(0)?, byte(2)?, byte(4)?)),
                8 => Ok(Self::new(byte(0)?, byte(2)?, byte(4)?, byte(6)?)),
                _ => Err(err()),
            };
        }
        let inner = t
            .strip_prefix("oklch(")
            .and_then(|s| s.strip_suffix(')'))
            .ok_or_else(err)?;
        let parts: Vec<f64> = inner
            .split_whitespace()
            .map(str::parse)
            .collect::<Result<_, _>>()
            .map_err(|_| err())?;
        match parts[..] {
            [l, c, h] if (0.0..=1.0).contains(&l) && (0.0..=0.5).contains(&c) => {
                Ok(Oklch { l, c, h }.to_rgba())
            }
            _ => Err(err()),
        }
    }

    /// `#RRGGBB` for opaque colours, otherwise `#RRGGBBAA`.
    #[must_use]
    pub fn to_hex(self) -> String {
        if self.a == 0xFF {
            format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
        } else {
            format!("#{:02X}{:02X}{:02X}{:02X}", self.r, self.g, self.b, self.a)
        }
    }

    fn linear(self) -> [f64; 3] {
        [decode(self.r), decode(self.g), decode(self.b)]
    }

    /// WCAG 2.x relative luminance (alpha ignored).
    #[must_use]
    pub fn relative_luminance(self) -> f64 {
        let [r, g, b] = self.linear();
        0.2126 * r + 0.7152 * g + 0.0722 * b
    }

    #[must_use]
    #[allow(clippy::many_single_char_names)] // mirrors the published equations
    pub fn to_oklab(self) -> Oklab {
        let [r, g, b] = self.linear();
        let l = (0.412_221_470_8 * r + 0.536_332_536_3 * g + 0.051_445_992_9 * b).cbrt();
        let m = (0.211_903_498_2 * r + 0.680_699_545_1 * g + 0.107_396_956_6 * b).cbrt();
        let s = (0.088_302_461_9 * r + 0.281_718_837_6 * g + 0.629_978_700_5 * b).cbrt();
        Oklab {
            l: 0.210_454_255_3 * l + 0.793_617_785_0 * m - 0.004_072_046_8 * s,
            a: 1.977_998_495_1 * l - 2.428_592_205_0 * m + 0.450_593_709_9 * s,
            b: 0.025_904_037_1 * l + 0.782_771_766_2 * m - 0.808_675_766_0 * s,
        }
    }

    #[must_use]
    pub fn to_oklch(self) -> Oklch {
        self.to_oklab().to_oklch()
    }
}

impl fmt::Debug for Rgba {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

impl fmt::Display for Rgba {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

impl TryFrom<String> for Rgba {
    type Error = ColorParseError;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value)
    }
}

/// WCAG 2.x contrast ratio between two opaque colours (1.0 to 21.0).
#[must_use]
pub fn contrast_ratio(a: Rgba, b: Rgba) -> f64 {
    luminance_contrast(a.relative_luminance(), b.relative_luminance())
}

/// Contrast ratio from two relative luminances.
#[must_use]
pub fn luminance_contrast(ya: f64, yb: f64) -> f64 {
    let (hi, lo) = if ya >= yb { (ya, yb) } else { (yb, ya) };
    (hi + 0.05) / (lo + 0.05)
}

/// Interpolates in OKLab (`t = 0` gives `a`, `t = 1` gives `b`). Alpha is
/// interpolated linearly. Used for both token derivation and animation.
#[must_use]
#[allow(clippy::many_single_char_names)]
pub fn mix(a: Rgba, b: Rgba, t: f64) -> Rgba {
    let t = t.clamp(0.0, 1.0);
    let (x, y) = (a.to_oklab(), b.to_oklab());
    let lerp = |p: f64, q: f64| p + (q - p) * t;
    Oklab {
        l: lerp(x.l, y.l),
        a: lerp(x.a, y.a),
        b: lerp(x.b, y.b),
    }
    .to_rgba()
    .with_alpha(to_u8(lerp(f64::from(a.a), f64::from(b.a)) / 255.0))
}

/// A colour in the OKLab space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Oklab {
    pub l: f64,
    pub a: f64,
    pub b: f64,
}

impl Oklab {
    /// Euclidean distance: the perceptual colour difference `ΔE_ok`.
    #[must_use]
    pub fn delta_e(self, other: Self) -> f64 {
        ((self.l - other.l).powi(2) + (self.a - other.a).powi(2) + (self.b - other.b).powi(2))
            .sqrt()
    }

    #[must_use]
    pub fn to_oklch(self) -> Oklch {
        let c = self.a.hypot(self.b);
        let h = self.b.atan2(self.a).to_degrees().rem_euclid(360.0);
        Oklch { l: self.l, c, h }
    }

    fn to_linear(self) -> [f64; 3] {
        let l = (self.l + 0.396_337_777_4 * self.a + 0.215_803_757_3 * self.b).powi(3);
        let m = (self.l - 0.105_561_345_8 * self.a - 0.063_854_172_8 * self.b).powi(3);
        let s = (self.l - 0.089_484_177_5 * self.a - 1.291_485_548_0 * self.b).powi(3);
        [
            4.076_741_662_1 * l - 3.307_711_591_3 * m + 0.230_969_929_2 * s,
            -1.268_438_004_6 * l + 2.609_757_401_1 * m - 0.341_319_396_5 * s,
            -0.004_196_086_3 * l - 0.703_418_614_7 * m + 1.707_614_701_0 * s,
        ]
    }

    /// Converts to sRGB, clipping any out-of-gamut channel.
    #[must_use]
    pub fn to_rgba(self) -> Rgba {
        let [r, g, b] = self.to_linear();
        Rgba::rgb(to_u8(encode(r)), to_u8(encode(g)), to_u8(encode(b)))
    }

    fn in_gamut(self) -> bool {
        const EPS: f64 = 1e-6;
        self.to_linear()
            .iter()
            .all(|&c| (-EPS..=1.0 + EPS).contains(&c))
    }
}

/// OKLCH: lightness 0–1, chroma (0 is grey), hue in degrees.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Oklch {
    pub l: f64,
    pub c: f64,
    pub h: f64,
}

impl Oklch {
    #[must_use]
    pub fn to_oklab(self) -> Oklab {
        let (sin, cos) = self.h.to_radians().sin_cos();
        Oklab {
            l: self.l,
            a: self.c * cos,
            b: self.c * sin,
        }
    }

    /// Converts to sRGB. Out-of-gamut colours keep their lightness and hue
    /// and lose just enough chroma to fit (binary search).
    #[must_use]
    pub fn to_rgba(self) -> Rgba {
        let base = Self {
            l: self.l.clamp(0.0, 1.0),
            c: self.c.max(0.0),
            h: self.h,
        };
        if base.to_oklab().in_gamut() {
            return base.to_oklab().to_rgba();
        }
        let (mut lo, mut hi) = (0.0, base.c);
        for _ in 0..24 {
            let mid = f64::midpoint(lo, hi);
            let candidate = Self { c: mid, ..base };
            if candidate.to_oklab().in_gamut() {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        Self { c: lo, ..base }.to_oklab().to_rgba()
    }
}

/// Shortest angle between two hues, in degrees (0–180).
#[must_use]
pub fn hue_distance(a: f64, b: f64) -> f64 {
    let d = (a - b).rem_euclid(360.0);
    d.min(360.0 - d)
}

fn decode(c: u8) -> f64 {
    let c = f64::from(c) / 255.0;
    if c <= 0.040_45 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn encode(l: f64) -> f64 {
    if l <= 0.003_130_8 {
        12.92 * l
    } else {
        1.055 * l.powf(1.0 / 2.4) - 0.055
    }
}

/// Maps 0.0–1.0 to 0–255, clamping and rounding.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn to_u8(x: f64) -> u8 {
    // Clamped to 0..=255 before the cast, so it cannot truncate or wrap.
    (x.clamp(0.0, 1.0) * 255.0).round() as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64, eps: f64) -> bool {
        (a - b).abs() <= eps
    }

    #[test]
    fn parses_hex_and_oklch() {
        assert_eq!(Rgba::parse("#7C3AED"), Ok(Rgba::rgb(0x7C, 0x3A, 0xED)));
        assert_eq!(
            Rgba::parse("#11223344"),
            Ok(Rgba::new(0x11, 0x22, 0x33, 0x44))
        );
        assert_eq!(Rgba::parse("oklch(1 0 0)"), Ok(Rgba::WHITE));
        assert_eq!(Rgba::parse("oklch(0 0 0)"), Ok(Rgba::BLACK));
        for bad in [
            "",
            "#12345",
            "#GG0000",
            "oklch(0.5 0.1)",
            "oklch(2 0 0)",
            "red",
        ] {
            assert!(Rgba::parse(bad).is_err(), "{bad:?} should not parse");
        }
        assert_eq!(Rgba::rgb(1, 2, 3).to_hex(), "#010203");
        assert_eq!(Rgba::new(1, 2, 3, 4).to_hex(), "#01020304");
    }

    #[test]
    fn wcag_reference_values() {
        assert!(close(contrast_ratio(Rgba::BLACK, Rgba::WHITE), 21.0, 1e-9));
        assert!(close(contrast_ratio(Rgba::WHITE, Rgba::WHITE), 1.0, 1e-9));
        // #777777 on white is the classic ~4.48:1 "just fails AA" case.
        let grey = Rgba::rgb(0x77, 0x77, 0x77);
        assert!(close(contrast_ratio(grey, Rgba::WHITE), 4.48, 0.01));
        assert!(close(
            contrast_ratio(grey, Rgba::WHITE),
            contrast_ratio(Rgba::WHITE, grey),
            0.0
        ));
    }

    #[test]
    fn oklab_reference_values() {
        // Reference values from Ottosson's OKLab definition.
        let white = Rgba::WHITE.to_oklab();
        assert!(close(white.l, 1.0, 1e-4) && close(white.a, 0.0, 1e-4));
        let red = Rgba::rgb(255, 0, 0).to_oklch();
        assert!(close(red.l, 0.628, 1e-3), "{red:?}");
        assert!(close(red.c, 0.2577, 1e-3), "{red:?}");
        assert!(close(red.h, 29.23, 0.1), "{red:?}");
    }

    #[test]
    fn round_trips_every_channel_value() {
        for v in (0..=255).step_by(5) {
            for c in [
                Rgba::rgb(v, 0, 0),
                Rgba::rgb(0, v, 0),
                Rgba::rgb(0, 0, v),
                Rgba::rgb(v, v, v),
            ] {
                assert_eq!(c.to_oklab().to_rgba(), c);
                assert_eq!(c.to_oklch().to_rgba(), c);
            }
        }
    }

    #[test]
    fn out_of_gamut_oklch_keeps_lightness_and_hue() {
        let wanted = Oklch {
            l: 0.9,
            c: 0.4,
            h: 140.0,
        };
        let got = wanted.to_rgba().to_oklch();
        assert!(close(got.l, 0.9, 0.01), "{got:?}");
        assert!(hue_distance(got.h, 140.0) < 2.0, "{got:?}");
        assert!(got.c < 0.4);
    }

    #[test]
    fn mix_endpoints_and_alpha() {
        let a = Rgba::rgb(10, 200, 30);
        let b = Rgba::new(240, 20, 90, 0);
        assert_eq!(mix(a, b, 0.0), a);
        assert_eq!(mix(a, b, 1.0), b);
        assert_eq!(mix(a, b, 0.5).a, 128);
        assert_eq!(mix(a, b, -3.0), a, "t is clamped");
    }

    #[test]
    fn hue_distance_wraps() {
        assert!(close(hue_distance(350.0, 10.0), 20.0, 1e-9));
        assert!(close(hue_distance(10.0, 190.0), 180.0, 1e-9));
        assert!(close(hue_distance(-30.0, 30.0), 60.0, 1e-9));
    }
}
