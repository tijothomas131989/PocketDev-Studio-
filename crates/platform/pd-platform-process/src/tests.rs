#![allow(clippy::unwrap_used, clippy::panic)]

use std::io::{BufRead as _, BufReader};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::*;

/// Alive: listed by `ps`, and not a zombie waiting to be reaped.
fn alive(pid: &str) -> bool {
    let out = Command::new("ps")
        .args(["-o", "stat=", "-p", pid])
        .output()
        .unwrap();
    let stat = String::from_utf8_lossy(&out.stdout);
    let stat = stat.trim();
    !stat.is_empty() && !stat.starts_with('Z')
}

#[test]
fn killing_the_tree_stops_the_commands_children() {
    let mut cmd = Command::new("sh");
    cmd.args(["-c", "sleep 30 & echo $!; sleep 30 & echo $!; wait"])
        .stdout(Stdio::piped());
    prepare(&mut cmd);
    let mut child = cmd.spawn().unwrap();
    let (tree, warning) = ProcessTree::adopt(&child);
    assert_eq!(warning, None);
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let pids: Vec<String> = (0..2).map(|_| lines.next().unwrap().unwrap()).collect();
    assert!(pids.iter().all(|p| alive(p)), "children started");

    tree.kill().unwrap();
    child.wait().unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while pids.iter().any(|p| alive(p)) {
        assert!(
            Instant::now() < deadline,
            "children still running: {pids:?}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    // Again, once everyone has ended: not an error.
    tree.kill().unwrap();
}

#[test]
fn a_command_that_already_ended_is_not_an_error() {
    let mut cmd = Command::new("true");
    prepare(&mut cmd);
    let mut child = cmd.spawn().unwrap();
    let (tree, _) = ProcessTree::adopt(&child);
    // Ended but not yet reaped: the group ID is still reserved.
    std::thread::sleep(Duration::from_millis(100));
    tree.kill().unwrap();
    child.wait().unwrap();
}
