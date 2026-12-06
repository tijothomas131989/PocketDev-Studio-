fn main() {
    // A build script may fail loudly: the spike cannot run without its UI.
    #[allow(clippy::unwrap_used, clippy::expect_used)]
    slint_build::compile("ui/terminal.slint").expect("ui/terminal.slint compiles");
}
