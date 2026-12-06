//! # pd-core — Domain layer
//!
//! The innermost Clean Architecture layer of PocketDev Studio. It holds pure
//! types and rules only: no I/O, no async runtime, no UI, no OS access.
//! Every other layer may depend on this crate; this crate depends on nothing
//! internal (enforced by `cargo xtask check-layers`).
#![forbid(unsafe_code)]

pub mod error;
pub mod id;
pub mod install_state;
pub mod layout;
pub mod platform;
pub mod redact;
pub mod time;

pub use error::{ErrorKind, PdError, PdResult};
pub use id::Id;
pub use install_state::{InstallState, TransitionError};
pub use layout::{MAX_FONT_SCALE, NavigationChrome, Route, WindowSizeClass};
pub use platform::{Capability, Platform, Support};
pub use time::Timestamp;
