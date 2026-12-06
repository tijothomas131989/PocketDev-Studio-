//! Operating-system randomness (`getrandom`: `getrandom(2)` on Linux and
//! Android, `SecRandomCopyBytes`/`getentropy` on Apple, `ProcessPrng` on
//! Windows, `crypto.getRandomValues` on the web).

use crate::error::{CryptoError, CryptoResult};

/// Fills `buf` with cryptographically secure random bytes.
pub fn fill_random(buf: &mut [u8]) -> CryptoResult<()> {
    getrandom::fill(buf).map_err(|e| CryptoError::Random(e.to_string()))
}

pub(crate) fn random_array<const N: usize>() -> CryptoResult<[u8; N]> {
    let mut out = [0u8; N];
    fill_random(&mut out)?;
    Ok(out)
}
