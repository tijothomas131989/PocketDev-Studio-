//! AES-256-GCM authenticated encryption (NIST SP 800-38D).
//!
//! Use [`encrypt`] / [`decrypt`]: they draw a fresh random 96-bit nonce for
//! every message and store it in a self-describing envelope:
//!
//! ```text
//! envelope = version (1 byte) ‖ nonce (12 bytes) ‖ ciphertext ‖ tag (16 bytes)
//! ```
//!
//! The version byte is authenticated too (it is prepended to the caller's
//! associated data), so it cannot be swapped. Random nonces are safe for up to
//! 2³² messages per key (NIST SP 800-38D §8.3); keys are per database or per
//! secret, far below that.

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Key, Nonce};

use crate::error::{CryptoError, CryptoResult};
use crate::rng;
use crate::secret::{AeadKey, SecretBytes};
use crate::selftest;

pub const NONCE_LEN: usize = 12;
pub const TAG_LEN: usize = 16;
/// Current envelope format.
pub const ENVELOPE_V1: u8 = 1;
const HEADER_LEN: usize = 1 + NONCE_LEN;

/// Encrypts `plaintext`, binding `aad` (associated data: authenticated, not
/// encrypted), into a version-1 envelope with a fresh random nonce.
pub fn encrypt(key: &AeadKey, aad: &[u8], plaintext: &[u8]) -> CryptoResult<Vec<u8>> {
    selftest::ready()?;
    let nonce: [u8; NONCE_LEN] = rng::random_array()?;
    let sealed = raw_seal(key.expose_secret(), &nonce, &envelope_aad(aad), plaintext)?;
    let mut out = Vec::with_capacity(HEADER_LEN + sealed.len());
    out.push(ENVELOPE_V1);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&sealed);
    Ok(out)
}

/// Opens an envelope made by [`encrypt`] with the same key and `aad`.
pub fn decrypt(key: &AeadKey, aad: &[u8], envelope: &[u8]) -> CryptoResult<SecretBytes> {
    selftest::ready()?;
    let (&version, rest) = envelope
        .split_first()
        .ok_or(CryptoError::MalformedEnvelope)?;
    if version != ENVELOPE_V1 {
        return Err(CryptoError::UnsupportedVersion(version));
    }
    if rest.len() < NONCE_LEN + TAG_LEN {
        return Err(CryptoError::MalformedEnvelope);
    }
    let (nonce, sealed) = rest.split_at(NONCE_LEN);
    let nonce: &[u8; NONCE_LEN] = nonce
        .try_into()
        .map_err(|_| CryptoError::MalformedEnvelope)?;
    raw_open(key.expose_secret(), nonce, &envelope_aad(aad), sealed)
}

/// Raw AES-256-GCM with a caller-chosen nonce, for interoperable formats.
/// **A nonce must never repeat under one key.** Prefer [`encrypt`].
pub fn seal_with_nonce(
    key: &AeadKey,
    nonce: &[u8; NONCE_LEN],
    aad: &[u8],
    plaintext: &[u8],
) -> CryptoResult<Vec<u8>> {
    selftest::ready()?;
    raw_seal(key.expose_secret(), nonce, aad, plaintext)
}

/// Opens the output of [`seal_with_nonce`] (`ciphertext ‖ tag`).
pub fn open_with_nonce(
    key: &AeadKey,
    nonce: &[u8; NONCE_LEN],
    aad: &[u8],
    sealed: &[u8],
) -> CryptoResult<SecretBytes> {
    selftest::ready()?;
    raw_open(key.expose_secret(), nonce, aad, sealed)
}

fn envelope_aad(aad: &[u8]) -> Vec<u8> {
    let mut full = Vec::with_capacity(1 + aad.len());
    full.push(ENVELOPE_V1);
    full.extend_from_slice(aad);
    full
}

/// Ungated primitives, used by the known-answer self-test itself.
pub(crate) fn raw_seal(
    key: &[u8; 32],
    nonce: &[u8; NONCE_LEN],
    aad: &[u8],
    plaintext: &[u8],
) -> CryptoResult<Vec<u8>> {
    let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(key));
    cipher
        .encrypt(
            Nonce::from_slice(nonce),
            Payload {
                msg: plaintext,
                aad,
            },
        )
        // Only possible for messages beyond GCM's 64 GiB limit.
        .map_err(|_| CryptoError::MessageTooLong)
}

pub(crate) fn raw_open(
    key: &[u8; 32],
    nonce: &[u8; NONCE_LEN],
    aad: &[u8],
    sealed: &[u8],
) -> CryptoResult<SecretBytes> {
    let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(key));
    cipher
        .decrypt(Nonce::from_slice(nonce), Payload { msg: sealed, aad })
        .map(SecretBytes::new)
        .map_err(|_| CryptoError::AuthenticationFailed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn envelope_round_trip_and_fresh_nonces() -> CryptoResult<()> {
        let key = AeadKey::generate()?;
        let a = encrypt(&key, b"vault://db", b"secret settings")?;
        let b = encrypt(&key, b"vault://db", b"secret settings")?;
        assert_eq!(a[0], ENVELOPE_V1);
        assert_eq!(a.len(), 1 + NONCE_LEN + 15 + TAG_LEN);
        assert_ne!(
            a, b,
            "two encryptions of one message must differ (fresh nonce)"
        );
        assert_eq!(
            decrypt(&key, b"vault://db", &a)?.expose_secret(),
            b"secret settings"
        );
        assert_eq!(
            decrypt(&key, b"vault://db", &b)?.expose_secret(),
            b"secret settings"
        );
        Ok(())
    }

    #[test]
    fn any_change_is_rejected() -> CryptoResult<()> {
        let key = AeadKey::generate()?;
        let other = AeadKey::generate()?;
        let env = encrypt(&key, b"aad", b"payload")?;
        // Flip every single bit of the envelope in turn.
        for i in 0..env.len() {
            for bit in 0..8 {
                let mut bad = env.clone();
                bad[i] ^= 1 << bit;
                let err = decrypt(&key, b"aad", &bad).err();
                if i == 0 {
                    assert!(matches!(err, Some(CryptoError::UnsupportedVersion(_))));
                } else {
                    assert_eq!(
                        err,
                        Some(CryptoError::AuthenticationFailed),
                        "byte {i} bit {bit}"
                    );
                }
            }
        }
        assert_eq!(
            decrypt(&key, b"AAD", &env).err(),
            Some(CryptoError::AuthenticationFailed)
        );
        assert_eq!(
            decrypt(&other, b"aad", &env).err(),
            Some(CryptoError::AuthenticationFailed)
        );
        assert_eq!(
            decrypt(&key, b"aad", &env[..20]).err(),
            Some(CryptoError::MalformedEnvelope)
        );
        assert_eq!(
            decrypt(&key, b"aad", &[]).err(),
            Some(CryptoError::MalformedEnvelope)
        );
        Ok(())
    }

    #[test]
    fn empty_plaintext_is_still_authenticated() -> CryptoResult<()> {
        let key = AeadKey::generate()?;
        let env = encrypt(&key, b"", b"")?;
        assert!(decrypt(&key, b"", &env)?.is_empty());
        assert!(decrypt(&key, b"x", &env).is_err());
        Ok(())
    }
}
