//! Generic-password items through `security-framework` (safe API).

use security_framework::passwords::{
    PasswordOptions, delete_generic_password_options, generic_password,
    set_generic_password_options,
};
use zeroize::Zeroizing;

/// `errSecItemNotFound`.
const ITEM_NOT_FOUND: i32 = -25300;

// Fallible only where access control is built (not on macOS).
#[cfg_attr(target_os = "macos", allow(clippy::unnecessary_wraps))]
fn options(service: &str, account: &str) -> Result<PasswordOptions, String> {
    let mut o = PasswordOptions::new_generic_password(service, account);
    // Never synchronised through iCloud Keychain: the key stays on this device.
    o.set_access_synchronized(Some(false));
    #[cfg(not(target_os = "macos"))]
    {
        use security_framework::access_control::{ProtectionMode, SecAccessControl};
        let ac = SecAccessControl::create_with_protection(
            Some(ProtectionMode::AccessibleAfterFirstUnlockThisDeviceOnly),
            0,
        )
        .map_err(|e| format!("cannot create Keychain access control: {e}"))?;
        o.set_access_control(ac);
    }
    Ok(o)
}

/// Returns the secret stored for (`service`, `account`). If there is none,
/// stores `create()` and returns what the Keychain then holds.
pub fn load_or_create_secret(
    service: &str,
    account: &str,
    create: impl FnOnce() -> Zeroizing<Vec<u8>>,
) -> Result<Zeroizing<Vec<u8>>, String> {
    match generic_password(options(service, account)?) {
        Ok(bytes) => Ok(Zeroizing::new(bytes)),
        Err(e) if e.code() == ITEM_NOT_FOUND => {
            let secret = create();
            set_generic_password_options(&secret, options(service, account)?)
                .map_err(|e| format!("cannot store the key in the Keychain: {e} ({})", e.code()))?;
            // Read back: proves the item is retrievable before anything is
            // encrypted under it.
            let stored =
                Zeroizing::new(generic_password(options(service, account)?).map_err(|e| {
                    format!("cannot read back the Keychain key: {e} ({})", e.code())
                })?);
            Ok(stored)
        }
        Err(e) => Err(format!("cannot read the Keychain: {e} ({})", e.code())),
    }
}

/// Removes the item. Missing items are not an error.
pub fn delete_secret(service: &str, account: &str) -> Result<(), String> {
    match delete_generic_password_options(options(service, account)?) {
        Ok(()) => Ok(()),
        Err(e) if e.code() == ITEM_NOT_FOUND => Ok(()),
        Err(e) => Err(format!(
            "cannot delete the Keychain item: {e} ({})",
            e.code()
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs on the macOS CI gate against the runner's real login keychain.
    #[test]
    fn create_reload_and_delete() -> Result<(), String> {
        let service = format!("dev.pocketdev.studio.test.{}", std::process::id());
        let account = "kek";
        let _ = delete_secret(&service, account);
        let first = load_or_create_secret(&service, account, || Zeroizing::new(vec![7u8; 32]))?;
        assert_eq!(&**first, &[7u8; 32]);
        // Existing item wins; `create` is not called.
        let again = load_or_create_secret(&service, account, || Zeroizing::new(vec![9u8; 32]))?;
        assert_eq!(&**again, &[7u8; 32]);
        delete_secret(&service, account)?;
        delete_secret(&service, account)?; // idempotent
        let fresh = load_or_create_secret(&service, account, || Zeroizing::new(vec![1u8; 32]))?;
        assert_eq!(&**fresh, &[1u8; 32]);
        delete_secret(&service, account)
    }
}
