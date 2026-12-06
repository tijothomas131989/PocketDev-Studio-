//! Running programs packaged with the app (spike S1.1, `FOUNDATION_PLAN` §1.2
//! #5).
//!
//! Android 10+ refuses `exec` of files in the app's writable storage (W^X).
//! The one app location that may be executed is `nativeLibraryDir`, where
//! the installer extracts `jniLibs/<abi>/lib*.so`. Programs are therefore
//! packaged as `lib<name>.so` and run from there.
//!
//! The directory is found from the process's own memory map: it is where
//! the app's native library was loaded from. No JNI is needed.

use std::path::{Path, PathBuf};

/// The directory a mapped shared library named `lib_name` was loaded from,
/// read from the text of `/proc/self/maps`.
#[must_use]
pub fn dir_of_mapped_library(maps: &str, lib_name: &str) -> Option<PathBuf> {
    maps.lines()
        // address perms offset dev inode path: the path is the sixth field
        // and may contain spaces, so take everything after the fifth.
        .filter_map(|line| line.splitn(6, ' ').nth(5).map(str::trim))
        .filter(|path| path.starts_with('/'))
        .map(Path::new)
        .find(|path| path.file_name().is_some_and(|n| n == lib_name))
        .and_then(Path::parent)
        .map(Path::to_path_buf)
}

/// This app's `nativeLibraryDir`: where `lib_name` (the app's own native
/// library, e.g. `libpocketdev_mobile.so`) was loaded from.
pub fn native_library_dir(lib_name: &str) -> Result<PathBuf, String> {
    let maps = std::fs::read_to_string("/proc/self/maps")
        .map_err(|e| format!("cannot read /proc/self/maps: {e}"))?;
    dir_of_mapped_library(&maps, lib_name)
        .ok_or_else(|| format!("{lib_name} is not mapped into this process"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAPS: &str = "\
7f00000000-7f00001000 r--p 00000000 fd:00 123  /system/lib64/libc.so
7f10000000-7f10100000 r-xp 00010000 fd:05 456                      /data/app/~~a==/studio.pocketdev-b==/lib/x86_64/libpocketdev_mobile.so
7f20000000-7f20001000 rw-p 00000000 00:00 0 
7f30000000-7f30001000 r--p 00000000 fd:05 789  /data/app/dir with space/lib/arm64/libother.so
";

    #[test]
    fn finds_the_directory_the_library_was_loaded_from() {
        assert_eq!(
            dir_of_mapped_library(MAPS, "libpocketdev_mobile.so"),
            Some(PathBuf::from(
                "/data/app/~~a==/studio.pocketdev-b==/lib/x86_64"
            ))
        );
        assert_eq!(
            dir_of_mapped_library(MAPS, "libother.so"),
            Some(PathBuf::from("/data/app/dir with space/lib/arm64"))
        );
    }

    #[test]
    fn anonymous_maps_and_missing_libraries_are_none() {
        assert_eq!(dir_of_mapped_library(MAPS, "libmissing.so"), None);
        assert_eq!(dir_of_mapped_library("", "libc.so"), None);
        // A name only matches a whole file name, not a suffix.
        assert_eq!(dir_of_mapped_library(MAPS, "c.so"), None);
    }

    #[test]
    fn reads_this_process_on_linux() {
        if cfg!(target_os = "linux") {
            // The test binary itself is mapped; libc may be static, so look
            // for the executable's own name.
            let exe = std::env::current_exe().unwrap();
            let name = exe.file_name().unwrap().to_str().unwrap();
            assert_eq!(native_library_dir(name).unwrap(), exe.parent().unwrap());
        }
    }
}
