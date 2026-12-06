//! Known-answer self-test (KAT), run once before the first keyed operation.
//!
//! In the spirit of FIPS 140-3 power-on self-tests: every primitive must
//! reproduce a published test vector, or the crate **fails closed**: every
//! keyed operation returns [`CryptoError::SelfTestFailed`]. A miscompiled or
//! corrupted build therefore cannot silently produce weak ciphertext.
//!
//! Vector sources (each was cross-checked against OpenSSL 3.0, and the
//! Argon2 one against the `argon2` crate's own KAT file):
//! - SHA-256: FIPS 180-2 Appendix B ("abc" and the 448-bit message).
//! - AES-256-GCM: NIST CAVP `gcmEncryptExtIV256.rsp` (96-bit IV, 128-bit
//!   plaintext, 128-bit AAD, 128-bit tag).
//! - Argon2id: RFC 9106 §5.3.
//! - Ed25519: RFC 8032 §7.1, TEST 2.

use std::sync::OnceLock;

use crate::aead;
use crate::error::{CryptoError, CryptoResult};
use crate::hash::{Digest32, sha256};
use crate::hex;
use crate::kdf;
use crate::sign::{self, Signature};

/// The algorithms checked, in order.
pub const ALGORITHMS: [&str; 4] = ["SHA-256", "AES-256-GCM", "Argon2id", "Ed25519"];

/// Which algorithm reproduced its vector wrongly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("{algorithm} known-answer test failed")]
pub struct KatFailure {
    pub algorithm: &'static str,
}

pub(crate) struct ShaVector {
    pub(crate) message: &'static [u8],
    pub(crate) digest: &'static str,
}

pub(crate) const SHA256_VECTORS: [ShaVector; 2] = [
    ShaVector {
        message: b"abc",
        digest: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
    },
    ShaVector {
        message: b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq",
        digest: "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1",
    },
];

pub(crate) struct GcmVector {
    pub(crate) key: &'static str,
    pub(crate) nonce: &'static str,
    pub(crate) plaintext: &'static str,
    pub(crate) aad: &'static str,
    pub(crate) ciphertext_and_tag: &'static str,
}

pub(crate) const GCM_VECTOR: GcmVector = GcmVector {
    key: "92e11dcdaa866f5ce790fd24501f92509aacf4cb8b1339d50c9c1240935dd08b",
    nonce: "ac93a1a6145299bde902f21a",
    plaintext: "2d71bcfa914e4ac045b2aa60955fad24",
    aad: "1e0889016f67601c8ebea4943bc23ad6",
    ciphertext_and_tag: "8995ae2e6df3dbf96fac7b7137bae67f eca5aa77d51d4a0a14d9c51e1da474ab",
};

/// RFC 9106 §5.3: password 32 × 0x01, salt 16 × 0x02, secret 8 × 0x03,
/// associated data 12 × 0x04, 32 KiB, 3 passes, 4 lanes, 32-byte tag.
pub(crate) const ARGON2ID_TAG: &str =
    "0d640df58d78766c08c037a34a8b53c9d01ef0452d75b65eb52520e96b01e659";

pub(crate) struct Ed25519Vector {
    pub(crate) seed: &'static str,
    pub(crate) public: &'static str,
    pub(crate) message: &'static str,
    pub(crate) signature: &'static str,
}

pub(crate) const ED25519_VECTOR: Ed25519Vector = Ed25519Vector {
    seed: "4ccd089b28ff96da9db6c346ec114e0f5b8a319f35aba624da8cf6ed4fb8a6fb",
    public: "3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c",
    message: "72",
    signature: "92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da\
                085ac1e43e15996e458f3613d0f11d8c387b2eaeb4302aeeb00d291612bb0c00",
};

pub(crate) fn check_sha256(vectors: &[ShaVector]) -> bool {
    vectors
        .iter()
        .all(|v| Digest32::from_hex(v.digest).is_ok_and(|expected| sha256(v.message) == expected))
}

pub(crate) fn check_gcm(v: &GcmVector) -> bool {
    let run = || -> CryptoResult<bool> {
        let key: [u8; 32] = hex::decode_array(v.key)?;
        let nonce: [u8; aead::NONCE_LEN] = hex::decode_array(v.nonce)?;
        let plaintext = hex::decode(v.plaintext)?;
        let aad = hex::decode(v.aad)?;
        let expected = hex::decode(v.ciphertext_and_tag)?;
        let sealed = aead::raw_seal(&key, &nonce, &aad, &plaintext)?;
        if sealed != expected {
            return Ok(false);
        }
        let opened = aead::raw_open(&key, &nonce, &aad, &sealed)?;
        // Tampering must be detected.
        let mut tampered = sealed;
        tampered[0] ^= 0x80;
        let rejected = aead::raw_open(&key, &nonce, &aad, &tampered).is_err();
        Ok(opened.expose_secret() == plaintext.as_slice() && rejected)
    };
    run().unwrap_or(false)
}

pub(crate) fn check_argon2id(expected_tag: &str) -> bool {
    let mut out = [0u8; 32];
    let derived = kdf::raw_argon2id(
        &[0x01; 32],
        &[0x02; 16],
        &[0x03; 8],
        &[0x04; 12],
        (32, 3, 4),
        &mut out,
    );
    derived.is_ok() && hex::decode(expected_tag).is_ok_and(|t| t == out)
}

pub(crate) fn check_ed25519(v: &Ed25519Vector) -> bool {
    let run = || -> CryptoResult<bool> {
        let seed: [u8; sign::SEED_LEN] = hex::decode_array(v.seed)?;
        let public: [u8; sign::PUBLIC_KEY_LEN] = hex::decode_array(v.public)?;
        let message = hex::decode(v.message)?;
        let expected = Signature::from_hex(v.signature)?;
        let (derived_public, signature) = sign::raw_sign(&seed, &message);
        let signature = Signature::from_bytes(signature);
        let verifies = sign::raw_verify_bytes(&public, &message, &signature).is_ok();
        let mut other = message.clone();
        other.push(0);
        let rejects = sign::raw_verify_bytes(&public, &other, &signature).is_err();
        Ok(derived_public == public && signature == expected && verifies && rejects)
    };
    run().unwrap_or(false)
}

/// Runs every known-answer test now (not cached). Diagnostics and tests use
/// this; keyed operations use the cached startup result.
pub fn run_known_answer_tests() -> Result<(), KatFailure> {
    let results = [
        check_sha256(&SHA256_VECTORS),
        check_gcm(&GCM_VECTOR),
        check_argon2id(ARGON2ID_TAG),
        check_ed25519(&ED25519_VECTOR),
    ];
    match ALGORITHMS.iter().zip(results).find(|(_, ok)| !ok) {
        Some((algorithm, _)) => Err(KatFailure { algorithm }),
        None => Ok(()),
    }
}

static STARTUP: OnceLock<Result<(), KatFailure>> = OnceLock::new();

/// The startup self-test: runs once per process (on first call or first
/// keyed operation), then returns the cached verdict.
pub fn startup_self_test() -> Result<(), KatFailure> {
    *STARTUP.get_or_init(run_known_answer_tests)
}

/// Gate for every keyed operation.
pub(crate) fn ready() -> CryptoResult<()> {
    startup_self_test().map_err(|f| CryptoError::SelfTestFailed(f.algorithm))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_published_vectors_pass() {
        assert_eq!(run_known_answer_tests(), Ok(()));
        assert_eq!(startup_self_test(), Ok(()));
    }

    #[test]
    fn a_wrong_answer_is_detected_for_every_algorithm() {
        let bad_sha = [ShaVector {
            message: b"abc",
            digest: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ae",
        }];
        assert!(!check_sha256(&bad_sha));
        assert!(!check_gcm(&GcmVector {
            ciphertext_and_tag: "8995ae2e6df3dbf96fac7b7137bae67f eca5aa77d51d4a0a14d9c51e1da474ac",
            ..GCM_VECTOR
        }));
        assert!(!check_argon2id(
            "0d640df58d78766c08c037a34a8b53c9d01ef0452d75b65eb52520e96b01e658"
        ));
        assert!(!check_ed25519(&Ed25519Vector {
            message: "73",
            ..ED25519_VECTOR
        }));
        // Unparseable vectors fail too (never "pass by error").
        assert!(!check_gcm(&GcmVector {
            key: "zz",
            ..GCM_VECTOR
        }));
    }
}
