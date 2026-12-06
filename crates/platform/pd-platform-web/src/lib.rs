//! # pd-platform-web
//!
//! [`WebStore`]: the browser build's [`KeyValueStore`]. Browsers have no
//! SQLCipher and no OS key store, so (`FOUNDATION_PLAN` §1.3):
//! - values live in IndexedDB (database `pocketdev`, object store `kv`);
//! - each value is encrypted with AES-256-GCM by WebCrypto under one key
//!   created with `extractable: false`. The key is itself kept in IndexedDB
//!   as a `CryptoKey` object: script can *use* it but can never read its
//!   bytes, so stored data cannot be copied out with its key as raw bytes;
//! - namespace and key are authenticated as associated data, so values
//!   cannot be swapped between keys without detection.
//!
//! What this does not protect against: script running in the app's own
//! origin can still ask the browser to decrypt. Diagnostics says so.
//!
//! [`WebStorageProbe`] writes, reads back, inspects the raw record and
//! deletes a probe value. [`DownloadExporter`] saves health reports as
//! browser downloads and [`WebClipboard`] copies them. Empty on non-wasm
//! targets.
//!
//! [`RemoteGateway`] is the web's execution environment: terminals and
//! command runs on a machine the user controls, through the gateway
//! ([`gateway`]).
//!
//! [`KeyValueStore`]: pd_ports::KeyValueStore
//! [`DownloadExporter`]: crate::DownloadExporter
//! [`WebClipboard`]: crate::WebClipboard
//! [`RemoteGateway`]: gateway

#[cfg(target_arch = "wasm32")]
mod clipboard;
#[cfg(target_arch = "wasm32")]
mod download;
pub mod gateway;
#[cfg(target_arch = "wasm32")]
mod idb;
#[cfg(target_arch = "wasm32")]
mod store;

#[cfg(target_arch = "wasm32")]
pub use clipboard::WebClipboard;
#[cfg(target_arch = "wasm32")]
pub use download::DownloadExporter;
#[cfg(target_arch = "wasm32")]
pub use store::{WebStorageProbe, WebStore};

pub use gateway::GatewayConfig;
#[cfg(target_arch = "wasm32")]
pub use gateway::RemoteGateway;
