# ADR 0006: Cryptography core (`pd-crypto`)

- Status: Accepted (milestone 0.6)
- Context: FOUNDATION_PLAN §2 (crate list and crypto stack) and §3 (milestone 0.6), the
  Constitution's secret-handling and honest-verification laws.

## Decision

1. **Audited primitives only, one crate.** `pd-crypto` (infrastructure) wraps `aes-gcm` 0.10,
   `argon2` 0.5, `sha2` 0.11 (RustCrypto) and `ed25519-dalek` 3 (dalek). Nothing is
   implemented by hand. Default features are off and randomness comes straight from
   `getrandom` (the OS generator), so there is no second RNG stack. Only the web app enables
   `getrandom`'s `wasm_js` backend; libraries never do. The crate is `#![forbid(unsafe_code)]`.
2. **Fail closed on a bad build.** A known-answer self-test runs once (cached in a `OnceLock`)
   before the first keyed operation. It checks SHA-256 (FIPS 180-2 "abc" and the 448-bit
   message), AES-256-GCM (a NIST CAVP GCM vector with associated data), Argon2id (RFC 9106
   §5.3) and Ed25519 (RFC 8032 §7.1 test 2, sign and verify). If any answer is wrong,
   `encrypt`, `decrypt`, `derive_key` and `sign` return `SelfTestFailed` for the rest of the
   process. Every vector was cross-checked against OpenSSL 3 before it was committed, and a
   test feeds each algorithm a wrong expected answer to prove the comparison can fail.
3. **One authenticated envelope.** `encrypt(key, aad, plaintext)` returns
   `version(1) ‖ nonce(12) ‖ ciphertext ‖ tag(16)` with a fresh random 96-bit nonce. The
   version byte is prepended to the associated data, so it is authenticated too. Unknown
   versions are refused as unsupported, not guessed at. With random nonces, one key encrypts at
   most 2³² messages (NIST SP 800-38D); the vault (0.7) rotates data keys well below that.
4. **Secrets cannot be printed or copied by accident.** `AeadKey`, `SecretBytes` and
   `SigningKey` hold their bytes in `Zeroizing` buffers (wiped on drop). They implement none
   of `Debug`, `Display`, `Clone`, `Copy` or `Serialize`; the bytes are reachable only through
   methods named `expose_secret*`. `tests/no_secret_leaks.rs` checks this at compile time with
   a trait-detection trick, and it has a positive control (public types such as `Digest32`
   and `VerifyingKey` must be detected) so the detector itself cannot silently break.
   Error messages never contain key, password or plaintext material.
5. **Argon2id profiles, stored with the data.** `KdfParams::MOBILE` is OWASP's 19 MiB × 2
   passes option; it keeps peak memory low enough that a backgrounded phone app is unlikely
   to be killed. `KdfParams::DESKTOP` is 64 MiB × 3. Both use one lane, because the crate runs
   lanes one after another. Parameters are serialisable and travel with what they protect, so
   they can be raised later. `validate()` refuses anything below OWASP's weakest option
   (7 MiB, memory × passes ≥ 35 MiB) and absurd values.
6. **Strict signature checks.** Verification uses `verify_strict` (rejects small-order keys and
   non-canonical signatures), so a signature cannot be altered without detection.
7. **Self-check probes through a port.** `pd-ports` gained `HealthProbe` with a cost (`Light`
   or `Heavy`). The startup self-check runs light probes; "Run self-check again" runs all of
   them. Composition roots register:
   - every platform: `KnownAnswerProbe` (light);
   - desktop: `KdfTimingProbe` with the desktop profile (heavy);
   - mobile: `KdfTimingProbe` with the mobile profile (heavy).

   On a phone, the "Key derivation speed" row is the timing measurement the gate asks for.
   The web app has no timing probe, because Argon2 there would block its only (UI) thread.
   `pd-app` catches a panicking probe and reports it as failed instead of crashing.

## Why

- A wrong primitive (a miscompiled target, a bad dependency update) is worse than none: the
  self-test makes that visible at startup on every device, and refuses to protect data with
  it.
- Making secrets unprintable at the type level stops log leaks; redaction in the log pipeline
  (0.3) is the second line of defence.

## Consequences

- `cargo-deny` flagged RUSTSEC-2026-0620 (an AVX-512 backend arithmetic bug) in
  `curve25519-dalek` 4.1.3, which `ed25519-dalek` 2.x pulled in. Stable builds never selected
  that backend, but the gate was fixed rather than waived: `ed25519-dalek` 3.0 brings
  `curve25519-dalek` 5.1 (patched). Moving our own `sha2` to 0.11 at the same time keeps one
  SHA-2 copy in the build.
- The wasm build failed on `1 << 36` (a 64 GiB length reported as `usize`). That code was
  written for 64-bit targets only; it is now a dedicated `MessageTooLong` error. CI now
  checks `pd-crypto` on 32-bit armv7 Android as well as the 64-bit targets; the web job
  covers wasm32.
- Not yet included, by plan: X25519 key agreement (arrives with sync or SSH), OS keystores
  and key wrapping (`pd-vault`, 0.7) and WebCrypto non-extractable keys on web (0.7). The
  plan's `secrecy` crate is replaced by the crate's own wrappers, which also forbid `Clone`
  and `Serialize`.
- The gate's "Argon2 timing on a low-end phone" needs a real device. The probe that measures it
  ships in the Android and iOS builds; the measured values from this container and from CI are
  recorded in PROGRESS.
