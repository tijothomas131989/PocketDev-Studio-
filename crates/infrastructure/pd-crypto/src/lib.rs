//! # pd-crypto — Cryptography adapter
//!
//! The primitives the rest of PocketDev Studio builds on (`FOUNDATION_PLAN`
//! §2, milestone 0.6), all from the audited `RustCrypto` and `dalek` crates:
//!
//! | Need                         | Primitive                     | Module   |
//! |------------------------------|-------------------------------|----------|
//! | Encrypt data and secrets     | AES-256-GCM (versioned envelope) | [`aead`] |
//! | Keys from passwords          | Argon2id (RFC 9106)           | [`kdf`]  |
//! | Verify downloads             | streaming SHA-256             | [`hash`] |
//! | Verify catalogs and packages | Ed25519 (RFC 8032, strict)    | [`sign`] |
//!
//! Safety properties:
//! - **Fail closed:** a known-answer self-test runs before the first keyed
//!   operation; if any primitive gives a wrong answer, all keyed operations
//!   refuse to run ([`selftest`]).
//! - **Secrets cannot leak by formatting:** secret types zero their memory on
//!   drop and implement neither `Debug`, `Display`, `Clone` nor `Serialize`
//!   (checked by `tests/no_secret_leaks.rs`).
//! - **No unsafe code**, and randomness comes only from the OS
//!   (`getrandom`). On `wasm32-unknown-unknown` the web app enables
//!   `getrandom`'s `wasm_js` backend (`crypto.getRandomValues`).
#![forbid(unsafe_code)]

pub mod aead;
mod error;
pub mod hash;
mod hex;
pub mod kdf;
mod probe;
mod rng;
mod secret;
pub mod selftest;
pub mod sign;

pub use aead::{decrypt, encrypt};
pub use error::{CryptoError, CryptoResult};
pub use hash::{Digest32, Sha256Stream, sha256, sha256_reader};
pub use kdf::{KdfParams, Salt, derive_key};
pub use probe::{KDF_SLOW_MS, KdfTimingProbe, KnownAnswerProbe};
pub use rng::fill_random;
pub use secret::{AeadKey, KEY_LEN, SecretBytes};
pub use selftest::{KatFailure, run_known_answer_tests, startup_self_test};
pub use sign::{Signature, SigningKey, VerifyingKey};
