#![allow(clippy::unwrap_used, clippy::panic)]

use std::io::Read as _;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::*;

/// `cmd` waits on `ping`, which inherits the output pipe. The pipe reaches
/// its end only once every process holding it has ended: within moments if
/// the job took `ping` down too, after about 30 s if only `cmd` was stopped.
#[test]
fn killing_the_tree_stops_the_commands_children() {
    let mut cmd = Command::new("cmd");
    cmd.args(["/C", "ping -n 30 127.0.0.1"])
        .stdout(Stdio::piped());
    prepare(&mut cmd);
    let mut child = cmd.spawn().unwrap();
    let (tree, warning) = ProcessTree::adopt(&child);
    assert_eq!(warning, None);
    let mut out = child.stdout.take().unwrap();
    // ping has started once it prints.
    let mut first = [0u8; 1];
    out.read_exact(&mut first).unwrap();

    let t = Instant::now();
    tree.kill().unwrap();
    child.wait().unwrap();
    let mut rest = Vec::new();
    let _ = out.read_to_end(&mut rest);
    assert!(
        t.elapsed() < Duration::from_secs(10),
        "ping outlived its command: {:?}",
        t.elapsed()
    );
}
