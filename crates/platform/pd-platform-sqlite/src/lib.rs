//! # pd-platform-sqlite
//!
//! Registers SQLite extensions that are compiled into the binary, so every
//! connection opened afterwards has them. Mobile platforms forbid loading
//! extensions from files (`FOUNDATION_PLAN` §1.2 #13), so `sqlite-vec` is
//! linked statically and registered with `sqlite3_auto_extension`.
//!
//! This crate holds the only `unsafe` block of the storage stack; it is
//! audited below. Everything else uses the safe `rusqlite` API.

use std::ffi::{c_char, c_int};
use std::sync::OnceLock;

use rusqlite::ffi;

// Links the C library that `sqlite-vec` builds (`sqlite_vec0`). The crate
// declares the entry point as `fn()`, which is not its real signature, so it
// is declared again here with the signature SQLite expects of an extension
// entry point (sqlite-vec.c: `int sqlite3_vec_init(sqlite3*, char**, const
// sqlite3_api_routines*)`).
use sqlite_vec as _;

// Audited FFI declaration (see the SAFETY note in `register_once`).
#[allow(unsafe_code)]
unsafe extern "C" {
    fn sqlite3_vec_init(
        db: *mut ffi::sqlite3,
        pz_err_msg: *mut *mut c_char,
        p_api: *const ffi::sqlite3_api_routines,
    ) -> c_int;
}

static REGISTERED: OnceLock<Result<(), String>> = OnceLock::new();

/// Registers `sqlite-vec` for every connection opened from now on. Safe to
/// call any number of times from any thread; registration happens once.
pub fn register_static_extensions() -> Result<(), String> {
    REGISTERED.get_or_init(register_once).clone()
}

#[allow(unsafe_code)]
fn register_once() -> Result<(), String> {
    // SAFETY: `sqlite3_vec_init` is a C function with exactly the
    // `RawAutoExtension` signature (declared above). It neither opens nor
    // closes databases and does not touch the auto-extension list, which are
    // the conditions `register_auto_extension` documents. SQLite stores the
    // pointer in a process-global list guarded by its own mutex.
    unsafe { rusqlite::auto_extension::register_auto_extension(sqlite3_vec_init) }
        .map_err(|e| format!("could not register sqlite-vec: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;

    #[test]
    fn vec_is_available_on_new_connections() -> rusqlite::Result<()> {
        register_static_extensions().map_err(|_| rusqlite::Error::InvalidQuery)?;
        register_static_extensions().map_err(|_| rusqlite::Error::InvalidQuery)?; // idempotent
        let c = Connection::open_in_memory()?;
        let v: String = c.query_row("select vec_version()", [], |r| r.get(0))?;
        assert!(v.starts_with("v0.1."), "{v}");
        let d: f64 = c.query_row("select vec_distance_l2('[0,0]', '[3,4]')", [], |r| r.get(0))?;
        assert!((d - 5.0).abs() < 1e-6);
        Ok(())
    }
}
