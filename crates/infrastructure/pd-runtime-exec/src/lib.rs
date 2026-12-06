//! # pd-runtime-exec — Executor and clock adapters
//!
//! - [`TokioExecutor`] (native): a multi-threaded Tokio runtime on dedicated
//!   `pd-worker` threads, separate from the Slint UI thread.
//! - `WasmExecutor` (web): `wasm_bindgen_futures::spawn_local` on the browser
//!   event loop. The browser has one thread, so tasks must yield to stay
//!   responsive.
//! - [`SystemClock`]: `SystemTime` on native, `Date.now()` on the web (where
//!   `SystemTime::now()` panics).
#![forbid(unsafe_code)]

mod clock;
#[cfg(not(target_arch = "wasm32"))]
mod native;
#[cfg(target_arch = "wasm32")]
mod web;

pub use clock::SystemClock;
#[cfg(not(target_arch = "wasm32"))]
pub use native::TokioExecutor;
#[cfg(target_arch = "wasm32")]
pub use web::WasmExecutor;
