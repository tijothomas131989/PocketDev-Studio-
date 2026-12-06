//! Minimal hexadecimal encoding for public values (digests, public keys).

use crate::error::{CryptoError, CryptoResult};

const DIGITS: &[u8; 16] = b"0123456789abcdef";

pub(crate) fn encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(char::from(DIGITS[usize::from(b >> 4)]));
        out.push(char::from(DIGITS[usize::from(b & 0x0f)]));
    }
    out
}

fn nibble(c: u8) -> CryptoResult<u8> {
    match c {
        b'0'..=b'9' => Ok(c - b'0'),
        b'a'..=b'f' => Ok(c - b'a' + 10),
        b'A'..=b'F' => Ok(c - b'A' + 10),
        _ => Err(CryptoError::InvalidHex),
    }
}

/// Decodes hex, ignoring ASCII whitespace (so vectors can be wrapped).
pub(crate) fn decode(text: &str) -> CryptoResult<Vec<u8>> {
    let digits: Vec<u8> = text.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if !digits.len().is_multiple_of(2) {
        return Err(CryptoError::InvalidHex);
    }
    digits
        .chunks_exact(2)
        .map(|pair| Ok((nibble(pair[0])? << 4) | nibble(pair[1])?))
        .collect()
}

pub(crate) fn decode_array<const N: usize>(text: &str) -> CryptoResult<[u8; N]> {
    decode(text)?
        .try_into()
        .map_err(|_| CryptoError::InvalidHex)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_rejects_bad_input() {
        let bytes = [0x00, 0x0f, 0xa5, 0xff];
        assert_eq!(encode(&bytes), "000fa5ff");
        assert_eq!(decode("00 0F a5\nFF"), Ok(bytes.to_vec()));
        assert_eq!(decode("abc"), Err(CryptoError::InvalidHex));
        assert_eq!(decode("zz"), Err(CryptoError::InvalidHex));
        assert_eq!(decode_array::<2>("0102"), Ok([1, 2]));
        assert_eq!(decode_array::<2>("010203"), Err(CryptoError::InvalidHex));
    }
}
