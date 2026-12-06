//! Spike S1.1 probe: proves it ran by printing a marker, its own path and
//! its arguments, then exits 0. Standard library only, so it is small and
//! has no dependencies to load.
#![forbid(unsafe_code)]

// Printing is the whole job of this program.
#[allow(clippy::print_stdout)]
fn main() {
    let exe =
        std::env::current_exe().map_or_else(|e| format!("? ({e})"), |p| p.display().to_string());
    let args: Vec<String> = std::env::args().skip(1).collect();
    println!("pd-exec-probe ok exe={exe} args={args:?}");
}
