//! The KEK in the Apple Keychain.

use pd_crypto::{AeadKey, KEY_LEN};
use pd_ports::{VaultError, VaultInfo, VaultProtection};
use zeroize::Zeroizing;

use crate::kek::KekStore;

const SERVICE: &str = "dev.pocketdev.studio.vault";
const ACCOUNT: &str = "kek-v1";

/// Keeps the KEK as a device-only Keychain item (see `pd-platform-apple`).
#[derive(Debug, Default, Clone, Copy)]
pub struct KeychainKekStore;

impl KekStore for KeychainKekStore {
    fn info(&self) -> VaultInfo {
        VaultInfo {
            backend: "Apple Keychain",
            protection: VaultProtection::OsKeyStore,
        }
    }

    fn load_or_create(&self) -> Result<AeadKey, VaultError> {
        // Generate the candidate first: a failure here must not leave an
        // empty item in the Keychain. It is discarded if an item exists.
        let candidate = AeadKey::generate().map_err(|e| VaultError::Backend(e.to_string()))?;
        let bytes = pd_platform_apple::load_or_create_secret(SERVICE, ACCOUNT, || {
            Zeroizing::new(candidate.expose_secret().to_vec())
        })
        .map_err(VaultError::Unavailable)?;
        AeadKey::from_slice(&bytes).map_err(|_| {
            VaultError::CannotUnwrap(format!("the Keychain item is not a {KEY_LEN}-byte key"))
        })
    }
}
