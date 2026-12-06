fn main() {
    // A build script may fail loudly: the spike cannot run without its UI.
    #[allow(clippy::unwrap_used, clippy::expect_used)]
    slint_build::compile("ui/web-terminal.slint").expect("ui/web-terminal.slint compiles");
}
