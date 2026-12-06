# Windows shell

Status: **written but not yet run.** It needs Windows, so it has not been verified.
The app passes `cargo check -p pocketdev-desktop --target x86_64-pc-windows-gnu`,
and CI builds and tests it on `windows-latest`.

```powershell
cargo run -p pocketdev-desktop --release
```
The icon (`assets/icon/windows/pocketdev.ico`) is embedded into the `.exe` by
`apps/desktop/build.rs` through `winresource` when building on Windows. In release
builds the console window is hidden (`windows_subsystem = "windows"`).
MSIX packaging comes with release packaging.
