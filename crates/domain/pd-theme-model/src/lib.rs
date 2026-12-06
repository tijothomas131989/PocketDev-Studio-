//! # pd-theme-model — The theme engine's domain
//!
//! Pure, dependency-free model of the 10-family × Light/Dark theme system
//! (Engineering Constitution §6):
//!
//! ```text
//! themes/<family>.toml ──▶ ThemeFile::validate ──▶ PaletteSeeds (5 colours per mode)
//!                                                     │ ThemeTokens::derive (OKLCH, contrast solver)
//!                                                     ▼
//!                                              ThemeTokens (93 colours) ──▶ audit()
//! ```
//!
//! The presentation layer's build script runs this at compile time, fails
//! the build on any audit issue, and generates the Slint `PocketDevTheme`
//! global and a static token table. No colour is hand-maintained twice.
#![forbid(unsafe_code)]

pub mod audit;
pub mod color;
mod family;
mod tokens;

pub use audit::{AuditIssue, audit, audit_all, distinctness};
pub use color::{ColorParseError, Oklab, Oklch, Rgba, contrast_ratio, mix};
pub use family::{
    Appearance, ModeSeeds, PaletteSeeds, ThemeFamily, ThemeFile, ThemeFileError, ThemeMode,
};
pub use tokens::{ACCENT_FILLS, CODE_SURFACES, TEXT_SURFACES, ThemeTokens};
