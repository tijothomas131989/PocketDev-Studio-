//! Embeds the app icon and version info into the Windows executable.
//! On every other platform this script does nothing: macOS gets its icon from
//! the `.app` bundle, and Linux from the window icon Slint sets at runtime.

// The error path exists only when building on Windows.
#[cfg_attr(not(windows), allow(clippy::unnecessary_wraps))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-changed=../../assets/icon/windows/pocketdev.ico");
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../assets/icon/windows/pocketdev.ico");
        res.set("ProductName", "PocketDev Studio");
        res.set("FileDescription", "PocketDev Studio");
        res.compile()?;
    }
    Ok(())
}
