//! Compiles the Slint UI at build time (no runtime interpreter, no GC).
//! Any `.slint` error fails the build through the returned `Err`.
fn main() -> Result<(), slint_build::CompileError> {
    slint_build::compile("ui/app-window.slint")
}
