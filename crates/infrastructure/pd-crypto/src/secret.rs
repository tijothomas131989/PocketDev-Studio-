//! Secret-holding types.
//!
//! Rules, checked by `tests/no_secret_leaks.rs`:
//! - memory is zeroed when the value is dropped (`zeroize`);
//! - no `Debug`, `Display`, `Clone`, `Copy` or `serde::Serialize`, so a
//!   secret cannot reach a log line, an error message or a file by accident;
//! - the bytes are reachable only through a method named `expose_secret`,
//!   which makes every use visible in review.

use zeroize::{Zeroize, Zeroizing};

use crate::error::{CryptoError, CryptoResult};
use crate::rng;

/// Length of an AES-256 key.
pub const KEY_LEN: usize = 32;

/// A 256-bit symmetric key for AES-256-GCM.
#[allow(missing_debug_implementations)] // secret: must never be printable
pub struct AeadKey(Zeroizing<[u8; KEY_LEN]>);

impl AeadKey {
    /// A fresh random key from the operating system.
    pub fn generate() -> CryptoResult<Self> {
        Ok(Self(Zeroizing::new(rng::random_array()?)))
    }

    /// Takes ownership of key bytes and wipes the array it was given.
    /// (Copies the caller made earlier are the caller's to wipe.)
    #[must_use]
    pub fn from_bytes(mut bytes: [u8; KEY_LEN]) -> Self {
        let key = Self(Zeroizing::new(bytes));
        bytes.zeroize();
        key
    }

    /// Copies key bytes out of a slice, which must be exactly 32 bytes.
    pub fn from_slice(bytes: &[u8]) -> CryptoResult<Self> {
        let array: [u8; KEY_LEN] = bytes.try_into().map_err(|_| CryptoError::InvalidLength {
            what: "key",
            expected: KEY_LEN,
            actual: bytes.len(),
        })?;
        Ok(Self::from_bytes(array))
    }

    /// The raw key. Keep the borrow short; never log or store it in clear.
    #[must_use]
    pub fn expose_secret(&self) -> &[u8; KEY_LEN] {
        &self.0
    }
}

/// Secret bytes of any length: passwords, decrypted plaintext, key seeds.
#[allow(missing_debug_implementations)] // secret: must never be printable
pub struct SecretBytes(Zeroizing<Vec<u8>>);

impl SecretBytes {
    /// Takes ownership of `bytes` (no copy is made).
    #[must_use]
    pub fn new(bytes: Vec<u8>) -> Self {
        Self(Zeroizing::new(bytes))
    }

    #[must_use]
    pub fn from_slice(bytes: &[u8]) -> Self {
        Self::new(bytes.to_vec())
    }

    /// Takes ownership of a password string (no copy is made).
    #[must_use]
    pub fn from_password(password: String) -> Self {
        Self::new(password.into_bytes())
    }

    #[must_use]
    pub fn expose_secret(&self) -> &[u8] {
        &self.0
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_random_and_lengths_are_checked() -> CryptoResult<()> {
        let a = AeadKey::generate()?;
        let b = AeadKey::generate()?;
        assert_ne!(a.expose_secret(), b.expose_secret());
        assert_ne!(a.expose_secret(), &[0u8; KEY_LEN]);
        assert_eq!(
            AeadKey::from_slice(&[1u8; 31]).err(),
            Some(CryptoError::InvalidLength {
                what: "key",
                expected: 32,
                actual: 31
            })
        );
        let s = SecretBytes::from_password("hunter2".to_owned());
        assert_eq!(s.expose_secret(), b"hunter2");
        assert_eq!(s.len(), 7);
        Ok(())
    }
}
