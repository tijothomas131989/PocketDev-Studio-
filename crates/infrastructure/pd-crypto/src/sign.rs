//! Ed25519 signatures (RFC 8032), for verifying signed catalogs and
//! packages.

use std::fmt;

use ed25519_dalek::{
    Signer as _, SigningKey as DalekSigningKey, VerifyingKey as DalekVerifyingKey,
};
use zeroize::Zeroizing;

use crate::error::{CryptoError, CryptoResult};
use crate::hex;
use crate::rng;
use crate::selftest;

pub const PUBLIC_KEY_LEN: usize = 32;
pub const SIGNATURE_LEN: usize = 64;
pub const SEED_LEN: usize = 32;

/// A private signing key. Zeroed on drop; no `Debug`/`Display`/`Clone`.
#[allow(missing_debug_implementations)] // secret: must never be printable
pub struct SigningKey(DalekSigningKey);

impl SigningKey {
    pub fn generate() -> CryptoResult<Self> {
        let seed = Zeroizing::new(rng::random_array::<SEED_LEN>()?);
        Ok(Self(DalekSigningKey::from_bytes(&seed)))
    }

    /// Restores a key from its 32-byte seed (RFC 8032 "secret key").
    #[must_use]
    pub fn from_seed(seed: &[u8; SEED_LEN]) -> Self {
        Self(DalekSigningKey::from_bytes(seed))
    }

    /// The seed, for storing the key encrypted. Never log it.
    #[must_use]
    pub fn expose_secret_seed(&self) -> Zeroizing<[u8; SEED_LEN]> {
        Zeroizing::new(self.0.to_bytes())
    }

    #[must_use]
    pub fn verifying_key(&self) -> VerifyingKey {
        VerifyingKey(self.0.verifying_key())
    }

    pub fn sign(&self, message: &[u8]) -> CryptoResult<Signature> {
        selftest::ready()?;
        Ok(Signature(self.0.sign(message).to_bytes()))
    }
}

/// A public key. Public data, so it can be printed and copied.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct VerifyingKey(DalekVerifyingKey);

impl VerifyingKey {
    /// Rejects encodings that are not a valid curve point.
    pub fn from_bytes(bytes: &[u8; PUBLIC_KEY_LEN]) -> CryptoResult<Self> {
        DalekVerifyingKey::from_bytes(bytes)
            .map(Self)
            .map_err(|_| CryptoError::InvalidPublicKey)
    }

    pub fn from_hex(text: &str) -> CryptoResult<Self> {
        Self::from_bytes(&hex::decode_array(text)?)
    }

    #[must_use]
    pub fn to_bytes(&self) -> [u8; PUBLIC_KEY_LEN] {
        self.0.to_bytes()
    }

    /// Strict verification: rejects small-order keys and non-canonical
    /// signatures (no signature malleability).
    pub fn verify(&self, message: &[u8], signature: &Signature) -> CryptoResult<()> {
        selftest::ready()?;
        raw_verify(&self.0, message, signature)
    }
}

impl fmt::Debug for VerifyingKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "VerifyingKey({})", hex::encode(&self.to_bytes()))
    }
}

/// A detached signature. Public data.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Signature([u8; SIGNATURE_LEN]);

impl Signature {
    #[must_use]
    pub const fn from_bytes(bytes: [u8; SIGNATURE_LEN]) -> Self {
        Self(bytes)
    }

    pub fn from_hex(text: &str) -> CryptoResult<Self> {
        hex::decode_array(text).map(Self)
    }

    #[must_use]
    pub const fn to_bytes(&self) -> [u8; SIGNATURE_LEN] {
        self.0
    }
}

impl fmt::Debug for Signature {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Signature({})", hex::encode(&self.0))
    }
}

pub(crate) fn raw_sign(
    seed: &[u8; SEED_LEN],
    message: &[u8],
) -> ([u8; PUBLIC_KEY_LEN], [u8; SIGNATURE_LEN]) {
    let key = DalekSigningKey::from_bytes(seed);
    (key.verifying_key().to_bytes(), key.sign(message).to_bytes())
}

pub(crate) fn raw_verify(
    key: &DalekVerifyingKey,
    message: &[u8],
    signature: &Signature,
) -> CryptoResult<()> {
    let sig = ed25519_dalek::Signature::from_bytes(&signature.0);
    key.verify_strict(message, &sig)
        .map_err(|_| CryptoError::BadSignature)
}

pub(crate) fn raw_verify_bytes(
    public: &[u8; PUBLIC_KEY_LEN],
    message: &[u8],
    signature: &Signature,
) -> CryptoResult<()> {
    let key = DalekVerifyingKey::from_bytes(public).map_err(|_| CryptoError::InvalidPublicKey)?;
    raw_verify(&key, message, signature)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sign_verify_and_reject_tampering() -> CryptoResult<()> {
        let key = SigningKey::generate()?;
        let public = key.verifying_key();
        let sig = key.sign(b"catalog v1")?;
        public.verify(b"catalog v1", &sig)?;
        assert_eq!(
            public.verify(b"catalog v2", &sig),
            Err(CryptoError::BadSignature)
        );
        let mut bad = sig.to_bytes();
        bad[10] ^= 1;
        assert_eq!(
            public.verify(b"catalog v1", &Signature::from_bytes(bad)),
            Err(CryptoError::BadSignature)
        );
        let stranger = SigningKey::generate()?.verifying_key();
        assert_eq!(
            stranger.verify(b"catalog v1", &sig),
            Err(CryptoError::BadSignature)
        );
        // The seed restores the same key.
        let restored = SigningKey::from_seed(&key.expose_secret_seed());
        assert_eq!(restored.verifying_key(), public);
        Ok(())
    }

    #[test]
    fn rejects_small_order_public_keys() {
        // The identity point (y = 1) has small order: strict verification
        // must refuse it, even with a "signature" that would pass loosely.
        let mut identity = [0u8; 32];
        identity[0] = 1;
        let sig = Signature::from_bytes([0u8; 64]);
        let result = VerifyingKey::from_bytes(&identity).and_then(|k| k.verify(b"", &sig));
        assert!(result.is_err());
    }
}
