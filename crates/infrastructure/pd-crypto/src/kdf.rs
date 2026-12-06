//! Argon2id password-based key derivation (RFC 9106).
//!
//! Parameters are stored next to whatever they protect (they are not
//! secret), so they can be raised later without breaking old data.
//!
//! Profiles follow the OWASP Password Storage Cheat Sheet (2023), whose
//! Argon2id options trade memory for passes at equal strength:
//! 46 MiB × 1, 19 MiB × 2, 12 MiB × 3, 9 MiB × 4, 7 MiB × 5.

use argon2::{Algorithm, Argon2, AssociatedData, ParamsBuilder, Version};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::error::{CryptoError, CryptoResult};
use crate::hex;
use crate::rng;
use crate::secret::{AeadKey, KEY_LEN, SecretBytes};
use crate::selftest;

/// Salt length (RFC 9106 recommends 16 bytes).
pub const SALT_LEN: usize = 16;

/// Smallest memory cost accepted (OWASP's 7 MiB × 5 option).
pub const MIN_MEMORY_KIB: u32 = 7 * 1024;
/// Smallest memory × passes product accepted (the 7 MiB × 5 option).
pub const MIN_MEMORY_PASSES_KIB: u64 = 7 * 1024 * 5;

/// Argon2id cost parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct KdfParams {
    /// Memory per derivation, in KiB.
    pub memory_kib: u32,
    /// Passes over memory (`t`).
    pub iterations: u32,
    /// Lanes (`p`). The implementation runs lanes one after another, so
    /// more lanes do not use more cores; keep 1.
    pub lanes: u32,
}

impl KdfParams {
    /// Phones and tablets: OWASP's 19 MiB × 2 option. Lower peak memory than
    /// 46 MiB × 1, so the OS is less likely to kill a backgrounded app.
    pub const MOBILE: Self = Self {
        memory_kib: 19 * 1024,
        iterations: 2,
        lanes: 1,
    };

    /// Desktops and laptops: 64 MiB × 3, well above the OWASP minimum.
    pub const DESKTOP: Self = Self {
        memory_kib: 64 * 1024,
        iterations: 3,
        lanes: 1,
    };

    /// Rejects parameters below the safety floor (and nonsense values).
    pub fn validate(&self) -> CryptoResult<()> {
        if self.memory_kib < MIN_MEMORY_KIB {
            return Err(CryptoError::WeakKdfParams("memory below 7 MiB"));
        }
        if self.iterations == 0 {
            return Err(CryptoError::WeakKdfParams("zero passes"));
        }
        if u64::from(self.memory_kib) * u64::from(self.iterations) < MIN_MEMORY_PASSES_KIB {
            return Err(CryptoError::WeakKdfParams(
                "memory × passes below the OWASP minimum",
            ));
        }
        if !(1..=16).contains(&self.lanes) {
            return Err(CryptoError::WeakKdfParams("lanes must be 1 to 16"));
        }
        if self.memory_kib > 4 * 1024 * 1024 {
            return Err(CryptoError::WeakKdfParams("memory above 4 GiB"));
        }
        Ok(())
    }
}

/// A random, non-secret salt. Store it with the parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Salt([u8; SALT_LEN]);

impl Salt {
    pub fn generate() -> CryptoResult<Self> {
        Ok(Self(rng::random_array()?))
    }

    #[must_use]
    pub const fn from_bytes(bytes: [u8; SALT_LEN]) -> Self {
        Self(bytes)
    }

    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; SALT_LEN] {
        &self.0
    }

    #[must_use]
    pub fn to_hex(&self) -> String {
        hex::encode(&self.0)
    }

    pub fn from_hex(text: &str) -> CryptoResult<Self> {
        hex::decode_array(text).map(Self)
    }
}

/// Derives a 256-bit key from a password with Argon2id.
pub fn derive_key(
    password: &SecretBytes,
    salt: &Salt,
    params: &KdfParams,
) -> CryptoResult<AeadKey> {
    selftest::ready()?;
    params.validate()?;
    let mut out = Zeroizing::new([0u8; KEY_LEN]);
    raw_argon2id(
        password.expose_secret(),
        salt.as_bytes(),
        &[],
        &[],
        (params.memory_kib, params.iterations, params.lanes),
        out.as_mut_slice(),
    )?;
    Ok(AeadKey::from_bytes(*out))
}

/// Ungated Argon2id v1.3 with optional secret and associated data, used by
/// the known-answer self-test (RFC 9106 §5.3 needs both).
pub(crate) fn raw_argon2id(
    password: &[u8],
    salt: &[u8],
    secret: &[u8],
    associated_data: &[u8],
    (memory_kib, iterations, lanes): (u32, u32, u32),
    out: &mut [u8],
) -> CryptoResult<()> {
    let kdf_err = |e: argon2::Error| CryptoError::Kdf(e.to_string());
    let mut builder = ParamsBuilder::new();
    builder
        .m_cost(memory_kib)
        .t_cost(iterations)
        .p_cost(lanes)
        .output_len(out.len());
    if !associated_data.is_empty() {
        builder.data(AssociatedData::new(associated_data).map_err(kdf_err)?);
    }
    let params = builder.build().map_err(kdf_err)?;
    let argon = if secret.is_empty() {
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
    } else {
        Argon2::new_with_secret(secret, Algorithm::Argon2id, Version::V0x13, params)
            .map_err(kdf_err)?
    };
    argon
        .hash_password_into(password, salt, out)
        .map_err(kdf_err)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Cheapest parameters the floor accepts, to keep unit tests fast.
    const FLOOR: KdfParams = KdfParams {
        memory_kib: 7 * 1024,
        iterations: 5,
        lanes: 1,
    };

    #[test]
    fn profiles_pass_the_floor_and_weak_params_fail() {
        assert_eq!(KdfParams::MOBILE.validate(), Ok(()));
        assert_eq!(KdfParams::DESKTOP.validate(), Ok(()));
        assert_eq!(FLOOR.validate(), Ok(()));
        let weak = [
            KdfParams {
                memory_kib: 4096,
                ..FLOOR
            },
            KdfParams {
                iterations: 0,
                ..FLOOR
            },
            KdfParams {
                iterations: 4,
                ..FLOOR
            },
            KdfParams { lanes: 0, ..FLOOR },
            KdfParams { lanes: 17, ..FLOOR },
        ];
        for p in weak {
            assert!(
                matches!(p.validate(), Err(CryptoError::WeakKdfParams(_))),
                "{p:?}"
            );
        }
    }

    #[test]
    fn deterministic_and_sensitive_to_every_input() -> CryptoResult<()> {
        let pw = SecretBytes::from_slice(b"correct horse battery staple");
        let salt = Salt::from_bytes([7; SALT_LEN]);
        let k1 = derive_key(&pw, &salt, &FLOOR)?;
        let k2 = derive_key(&pw, &salt, &FLOOR)?;
        assert_eq!(k1.expose_secret(), k2.expose_secret());
        let other_pw = derive_key(
            &SecretBytes::from_slice(b"Correct horse battery staple"),
            &salt,
            &FLOOR,
        )?;
        let other_salt = derive_key(&pw, &Salt::from_bytes([8; SALT_LEN]), &FLOOR)?;
        let other_cost = derive_key(
            &pw,
            &salt,
            &KdfParams {
                iterations: 6,
                ..FLOOR
            },
        )?;
        for k in [&other_pw, &other_salt, &other_cost] {
            assert_ne!(k.expose_secret(), k1.expose_secret());
        }
        assert!(
            derive_key(
                &pw,
                &salt,
                &KdfParams {
                    memory_kib: 1024,
                    ..FLOOR
                }
            )
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn salts_are_random_and_round_trip_as_hex() -> CryptoResult<()> {
        let a = Salt::generate()?;
        assert_ne!(a, Salt::generate()?);
        assert_eq!(Salt::from_hex(&a.to_hex())?, a);
        Ok(())
    }
}
