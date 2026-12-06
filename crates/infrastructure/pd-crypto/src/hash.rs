//! Streaming SHA-256 (FIPS 180-4), for verifying downloads of any size with
//! bounded memory.

use std::fmt;
use std::io::{self, Read};

use sha2::{Digest as _, Sha256};
use subtle::ConstantTimeEq as _;

use crate::error::CryptoResult;
use crate::hex;

/// Bytes read per step by [`sha256_reader`]: bounded memory for any input.
pub const READ_CHUNK: usize = 64 * 1024;

/// A SHA-256 digest. Public data, so it can be printed (as hex).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Digest32([u8; 32]);

impl Digest32 {
    #[must_use]
    pub const fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    #[must_use]
    pub fn to_hex(&self) -> String {
        hex::encode(&self.0)
    }

    /// Parses 64 hex digits (either case; whitespace ignored).
    pub fn from_hex(text: &str) -> CryptoResult<Self> {
        hex::decode_array(text).map(Self)
    }

    /// Constant-time comparison, for checking a digest against an expected
    /// value an attacker might probe.
    #[must_use]
    pub fn ct_eq(&self, other: &Self) -> bool {
        self.0.ct_eq(&other.0).into()
    }
}

impl fmt::Debug for Digest32 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Digest32({})", self.to_hex())
    }
}

impl fmt::Display for Digest32 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

/// Incremental SHA-256: feed it chunks as they arrive.
#[derive(Clone, Default)]
pub struct Sha256Stream {
    inner: Sha256,
    bytes: u64,
}

impl fmt::Debug for Sha256Stream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Sha256Stream")
            .field("bytes_hashed", &self.bytes)
            .finish_non_exhaustive()
    }
}

impl Sha256Stream {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn update(&mut self, chunk: &[u8]) {
        self.inner.update(chunk);
        self.bytes += chunk.len() as u64;
    }

    /// Total bytes hashed so far.
    #[must_use]
    pub const fn bytes_hashed(&self) -> u64 {
        self.bytes
    }

    #[must_use]
    pub fn finalize(self) -> Digest32 {
        Digest32(self.inner.finalize().into())
    }
}

/// One-shot SHA-256.
#[must_use]
pub fn sha256(data: &[u8]) -> Digest32 {
    let mut s = Sha256Stream::new();
    s.update(data);
    s.finalize()
}

/// Hashes everything `reader` yields, [`READ_CHUNK`] bytes at a time.
/// Returns the digest and the number of bytes read.
pub fn sha256_reader(mut reader: impl Read) -> io::Result<(Digest32, u64)> {
    let mut buf = vec![0u8; READ_CHUNK];
    let mut stream = Sha256Stream::new();
    loop {
        match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => stream.update(&buf[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    let n = stream.bytes_hashed();
    Ok((stream.finalize(), n))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reader that returns at most 7 bytes per call and is interrupted once.
    struct Trickle<'a> {
        data: &'a [u8],
        interrupted: bool,
    }
    impl Read for Trickle<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if !self.interrupted {
                self.interrupted = true;
                return Err(io::Error::from(io::ErrorKind::Interrupted));
            }
            let n = self.data.len().min(buf.len()).min(7);
            buf[..n].copy_from_slice(&self.data[..n]);
            self.data = &self.data[n..];
            Ok(n)
        }
    }

    #[test]
    fn streaming_equals_one_shot_for_any_chunking() -> CryptoResult<()> {
        let data: Vec<u8> = (0..200_000u32).map(|i| (i * 31 % 251) as u8).collect();
        let whole = sha256(&data);
        for chunk in [1, 63, 64, 65, 4096, READ_CHUNK + 1] {
            let mut s = Sha256Stream::new();
            for c in data.chunks(chunk) {
                s.update(c);
            }
            assert_eq!(s.bytes_hashed(), 200_000);
            assert_eq!(s.finalize(), whole, "chunk {chunk}");
        }
        let (d, n) = sha256_reader(Trickle {
            data: &data,
            interrupted: false,
        })
        .map_err(|_| crate::CryptoError::InvalidHex)?;
        assert_eq!((d, n), (whole, 200_000));
        Ok(())
    }

    #[test]
    fn hex_and_constant_time_compare() -> CryptoResult<()> {
        let d = sha256(b"abc");
        assert_eq!(Digest32::from_hex(&d.to_hex().to_uppercase())?, d);
        assert!(d.ct_eq(&sha256(b"abc")));
        assert!(!d.ct_eq(&sha256(b"abd")));
        assert_eq!(format!("{d}").len(), 64);
        Ok(())
    }
}
