//! Writes log lines to Android's logcat (`liblog`).

use std::ffi::{CString, c_char, c_int};

/// logcat priorities (`android/log.h`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Priority {
    Debug = 3,
    Info = 4,
    Warn = 5,
    Error = 6,
}

// Audited FFI declaration: `int __android_log_write(int prio, const char*
// tag, const char* text)` from the NDK's liblog, present on every device.
#[allow(unsafe_code)]
#[link(name = "log")]
unsafe extern "C" {
    fn __android_log_write(prio: c_int, tag: *const c_char, text: *const c_char) -> c_int;
}

/// Writes one line. Interior NUL bytes are replaced, so the line is never
/// truncated or dropped silently.
#[allow(unsafe_code)]
pub fn write(priority: Priority, tag: &str, text: &str) {
    let tag = CString::new(tag.replace('\0', " ")).unwrap_or_default();
    let text = CString::new(text.replace('\0', " ")).unwrap_or_default();
    // SAFETY: both pointers come from live CStrings (NUL-terminated) that
    // outlive the call; liblog copies the text and does not keep pointers.
    unsafe {
        __android_log_write(priority as c_int, tag.as_ptr(), text.as_ptr());
    }
}
