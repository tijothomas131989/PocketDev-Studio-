//! Runs against the real vault of the OS the tests run on: Windows DPAPI on
//! the Windows CI gate, the Keychain on the macOS gate, the key file on
//! Linux. (Android and iOS need a device; their vaults run in the app.)
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stderr)] // the CI log shows which vault ran

use pd_ports::VaultProtection;
use pd_vault::{KEY_FILE, load_or_create_key, platform_vault};

#[test]
fn platform_vault_wraps_binds_purpose_and_detects_tampering() {
    let dir = std::env::temp_dir().join(format!("pd-vault-platform-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let vault = platform_vault(&dir);
    let info = vault.info();
    eprintln!("vault under test: {info}");
    if cfg!(windows) {
        assert_eq!(info.protection, VaultProtection::UserAccount);
    } else if cfg!(target_vendor = "apple") {
        assert_eq!(info.protection, VaultProtection::OsKeyStore);
    } else {
        assert_eq!(info.protection, VaultProtection::SoftwareFile);
    }

    let secret = [0xA5u8; 32];
    let wrapped = vault.wrap("database", &secret).unwrap();
    assert!(
        !wrapped.windows(secret.len()).any(|w| w == secret),
        "secret visible in the wrapped blob"
    );
    assert_eq!(&**vault.unwrap("database", &wrapped).unwrap(), &secret);
    assert!(
        vault.unwrap("backups", &wrapped).is_err(),
        "purpose not bound"
    );
    let mut bad = wrapped.clone();
    let last = bad.len() - 1;
    bad[last] ^= 0x80;
    assert!(
        vault.unwrap("database", &bad).is_err(),
        "tampering not detected"
    );

    // Two wraps of the same secret differ (fresh randomness every time).
    assert_ne!(vault.wrap("database", &secret).unwrap(), wrapped);

    // The key file round trip that the apps perform at startup.
    let path = dir.join(KEY_FILE);
    let k1 = load_or_create_key(&*vault, &path, "database", false).unwrap();
    let again = platform_vault(&dir);
    let k2 = load_or_create_key(&*again, &path, "database", true).unwrap();
    assert_eq!(k1.expose_secret(), k2.expose_secret());
    let _ = std::fs::remove_dir_all(&dir);
}
