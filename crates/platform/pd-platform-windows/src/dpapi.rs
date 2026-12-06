//! DPAPI calls. The only `unsafe` code is the FFI in [`protect`] and
//! [`unprotect`]; each block is audited in place.

use pd_ports::{VaultError, VaultInfo, VaultPort, VaultProtection};
use windows_sys::Win32::Foundation::{GetLastError, LocalFree};
use windows_sys::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};
use zeroize::{Zeroize, Zeroizing};

/// Windows DPAPI, current-user scope, never showing UI.
#[derive(Debug, Default, Clone, Copy)]
pub struct DpapiVault;

/// DPAPI "optional entropy": binds a blob to its purpose, so a blob wrapped
/// for one purpose does not unwrap for another.
fn entropy(purpose: &str) -> Vec<u8> {
    let mut e = b"pocketdev-vault-v1:".to_vec();
    e.extend_from_slice(purpose.as_bytes());
    e
}

fn blob(data: &[u8]) -> Result<CRYPT_INTEGER_BLOB, VaultError> {
    Ok(CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(data.len())
            .map_err(|_| VaultError::Backend("input too large".into()))?,
        // DPAPI does not write through input blobs; the API is just not const.
        pbData: data.as_ptr().cast_mut(),
    })
}

#[allow(unsafe_code)]
fn last_error() -> String {
    // SAFETY: GetLastError has no preconditions.
    let code = unsafe { GetLastError() };
    format!("Windows error {code}")
}

/// Copies DPAPI's output into Rust memory, wipes it and frees it.
#[allow(unsafe_code)]
fn take_output(out: CRYPT_INTEGER_BLOB) -> Zeroizing<Vec<u8>> {
    if out.pbData.is_null() {
        return Zeroizing::new(Vec::new());
    }
    // SAFETY: on success DPAPI sets `pbData` to a LocalAlloc'ed buffer of
    // exactly `cbData` bytes that we own until LocalFree. The slice does not
    // outlive this block.
    unsafe {
        let slice = std::slice::from_raw_parts_mut(out.pbData, out.cbData as usize);
        let copy = Zeroizing::new(slice.to_vec());
        slice.zeroize();
        LocalFree(out.pbData.cast());
        copy
    }
}

#[allow(unsafe_code)]
fn protect(data: &[u8], purpose: &str) -> Result<Vec<u8>, VaultError> {
    let input = blob(data)?;
    let ent_bytes = entropy(purpose);
    let ent = blob(&ent_bytes)?;
    let mut out = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    // SAFETY: `input` and `ent` point into live slices for the whole call;
    // the description, reserved and prompt pointers are allowed to be null;
    // `out` is a valid, writable blob that DPAPI fills on success.
    let ok = unsafe {
        CryptProtectData(
            &raw const input,
            std::ptr::null(),
            &raw const ent,
            std::ptr::null(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &raw mut out,
        )
    };
    if ok == 0 {
        return Err(VaultError::Backend(format!(
            "CryptProtectData failed: {}",
            last_error()
        )));
    }
    // The output is ciphertext, not secret, but take_output wipes anyway.
    Ok(take_output(out).to_vec())
}

#[allow(unsafe_code)]
fn unprotect(data: &[u8], purpose: &str) -> Result<Zeroizing<Vec<u8>>, VaultError> {
    let input = blob(data)?;
    let ent_bytes = entropy(purpose);
    let ent = blob(&ent_bytes)?;
    let mut out = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    // SAFETY: as in `protect`; a null description out-pointer means DPAPI
    // does not allocate a description for us to free.
    let ok = unsafe {
        CryptUnprotectData(
            &raw const input,
            std::ptr::null_mut(),
            &raw const ent,
            std::ptr::null(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &raw mut out,
        )
    };
    if ok == 0 {
        return Err(VaultError::CannotUnwrap(format!(
            "CryptUnprotectData failed: {}",
            last_error()
        )));
    }
    Ok(take_output(out))
}

impl VaultPort for DpapiVault {
    fn info(&self) -> VaultInfo {
        VaultInfo {
            backend: "Windows DPAPI",
            protection: VaultProtection::UserAccount,
        }
    }

    fn wrap(&self, purpose: &str, secret: &[u8]) -> Result<Vec<u8>, VaultError> {
        protect(secret, purpose)
    }

    fn unwrap(&self, purpose: &str, wrapped: &[u8]) -> Result<Zeroizing<Vec<u8>>, VaultError> {
        unprotect(wrapped, purpose)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_purpose_binding() -> Result<(), VaultError> {
        let v = DpapiVault;
        let secret = [0x42u8; 32];
        let wrapped = v.wrap("database", &secret)?;
        assert!(
            !wrapped.windows(32).any(|w| w == secret),
            "secret visible in blob"
        );
        assert_eq!(&**v.unwrap("database", &wrapped)?, &secret);
        assert!(v.unwrap("other", &wrapped).is_err(), "purpose not bound");
        let mut bad = wrapped.clone();
        let mid = bad.len() / 2;
        bad[mid] ^= 1;
        assert!(
            v.unwrap("database", &bad).is_err(),
            "tampering not detected"
        );
        assert!(v.unwrap("database", &[]).is_err());
        Ok(())
    }
}
