//! Errors. Messages never contain key, password or plaintext material.

/// Every failure a `pd-crypto` operation can report.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CryptoError {
    /// The startup known-answer self-test failed, so every keyed operation
    /// is refused (fail closed).
    #[error("cryptography is disabled: the {0} known-answer self-test failed")]
    SelfTestFailed(&'static str),
    /// Decryption found the ciphertext, nonce, associated data or key wrong.
    #[error("authentication failed: the data was altered or the key is wrong")]
    AuthenticationFailed,
    /// The envelope is too short or otherwise not an envelope.
    #[error("malformed ciphertext envelope")]
    MalformedEnvelope,
    /// The envelope was written by a format version this build cannot read.
    #[error("unsupported ciphertext envelope version {0}")]
    UnsupportedVersion(u8),
    /// A key, nonce, salt or signature had the wrong number of bytes.
    #[error("invalid {what} length: expected {expected} bytes, got {actual}")]
    InvalidLength {
        what: &'static str,
        expected: usize,
        actual: usize,
    },
    /// A message beyond AES-GCM's limit for one key and nonce (about 64 GiB).
    #[error("message too long to encrypt in one piece")]
    MessageTooLong,
    /// Key-derivation parameters below the safety floor.
    #[error("key derivation parameters are too weak: {0}")]
    WeakKdfParams(&'static str),
    /// The Argon2 implementation rejected its input.
    #[error("key derivation failed: {0}")]
    Kdf(String),
    /// An Ed25519 signature did not verify.
    #[error("signature verification failed")]
    BadSignature,
    /// Bytes that are not a valid Ed25519 public key.
    #[error("invalid public key")]
    InvalidPublicKey,
    /// The operating system's random number generator failed.
    #[error("the system random number generator failed: {0}")]
    Random(String),
    /// Text that is not lowercase or uppercase hexadecimal of the right length.
    #[error("invalid hexadecimal")]
    InvalidHex,
}

pub type CryptoResult<T> = Result<T, CryptoError>;
