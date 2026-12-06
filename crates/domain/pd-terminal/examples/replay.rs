//! Replays a recorded output stream and prints the resulting screen text.
//! Used by `scripts/conformance.sh` to compare against tmux.
//!
//! `cargo run -p pd-terminal --example replay -- FILE COLS LINES`
#![allow(clippy::print_stdout, clippy::print_stderr)]

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [file, cols, lines] = args.as_slice() else {
        eprintln!("usage: replay FILE COLS LINES");
        return ExitCode::from(2);
    };
    let (Ok(cols), Ok(lines)) = (cols.parse(), lines.parse()) else {
        eprintln!("COLS and LINES must be numbers");
        return ExitCode::from(2);
    };
    let bytes = match std::fs::read(file) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("{file}: {e}");
            return ExitCode::FAILURE;
        }
    };
    let mut t = pd_terminal::Terminal::new(cols, lines);
    t.feed(&bytes);
    println!("{}", t.screen().visible_text());
    let (r, c) = t.screen().cursor_position();
    eprintln!("cursor {r},{c}");
    ExitCode::SUCCESS
}
