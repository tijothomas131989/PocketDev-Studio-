//! What a guest needs from this device before a session starts, found on
//! real phones: Android gives the app's processes extra groups the guest's
//! `/etc/group` does not name (so `groups` and bash's login complain), and
//! Android 13+ hides `/proc/version` from apps.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use super::{Bind, ProotGuest};

/// Android's names for the groups apps commonly carry.
fn group_name(gid: u32) -> String {
    match gid {
        3003 => "aid_inet".to_owned(),
        9997 => "aid_everybody".to_owned(),
        _ => format!("aid_{gid}"),
    }
}

/// The supplementary groups in a `/proc/<pid>/status` text.
pub(super) fn status_groups(status: &str) -> Vec<u32> {
    status
        .lines()
        .find_map(|l| l.strip_prefix("Groups:"))
        .map(|g| {
            g.split_whitespace()
                .filter_map(|n| n.parse().ok())
                .collect()
        })
        .unwrap_or_default()
}

/// The lines to add to a guest's `/etc/group` so every one of `gids` has a
/// name; empty when none is missing.
pub(super) fn missing_groups(group_file: &str, gids: &[u32]) -> String {
    let known: Vec<u32> = group_file
        .lines()
        .filter_map(|l| l.split(':').nth(2)?.parse().ok())
        .collect();
    let mut out = String::new();
    let mut seen = Vec::new();
    for &gid in gids {
        if gid == 0 || known.contains(&gid) || seen.contains(&gid) {
            continue;
        }
        seen.push(gid);
        let _ = writeln!(out, "{}:x:{gid}:root", group_name(gid));
    }
    out
}

/// A `/proc/version` line for a kernel release.
pub(super) fn version_line(release: &str) -> String {
    let release = release.trim();
    let release = if release.is_empty() {
        "unknown"
    } else {
        release
    };
    format!("Linux version {release} (PocketDev) #1 SMP PREEMPT\n")
}

/// Gets `guest` ready on this device; problems are logged, not fatal.
pub(super) fn prepare(guest: &mut ProotGuest) {
    if let Err(e) = add_groups(&guest.rootfs) {
        tracing::warn!(target: "pd::proot", "{}: groups: {e}", guest.id);
    }
    if std::fs::read("/proc/version").is_err() {
        match stand_in_version(&guest.rootfs) {
            Ok(file) => guest.binds.push(Bind {
                host: file,
                guest: Some("/proc/version".to_owned()),
            }),
            Err(e) => tracing::warn!(target: "pd::proot", "{}: /proc/version: {e}", guest.id),
        }
    }
}

fn add_groups(rootfs: &Path) -> std::io::Result<()> {
    let status = std::fs::read_to_string("/proc/self/status")?;
    let gids = status_groups(&status);
    let path = rootfs.join("etc/group");
    let current = std::fs::read_to_string(&path).unwrap_or_default();
    let add = missing_groups(&current, &gids);
    if add.is_empty() {
        return Ok(());
    }
    let mut next = current;
    if !next.is_empty() && !next.ends_with('\n') {
        next.push('\n');
    }
    next.push_str(&add);
    std::fs::write(&path, next)?;
    tracing::info!(target: "pd::proot", "named {} Android group(s) in the guest", add.lines().count());
    Ok(())
}

fn stand_in_version(rootfs: &Path) -> std::io::Result<PathBuf> {
    let release = std::fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default();
    let dir = rootfs.join("proc");
    std::fs::create_dir_all(&dir)?;
    let file = dir.join(".version");
    std::fs::write(&file, version_line(&release))?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_groups_of_a_phone_app_are_named() {
        let status = "Name:\tsh\nUid:\t10244\t10244\t10244\t10244\nGroups:\t3003 9997 20244 50244 \nVmRSS:\t1 kB\n";
        let gids = status_groups(status);
        assert_eq!(gids, [3003, 9997, 20244, 50244]);
        let group = "root:x:0:\ndaemon:x:1:\naid_inet:x:3003:root\n";
        assert_eq!(
            missing_groups(group, &gids),
            "aid_everybody:x:9997:root\naid_20244:x:20244:root\naid_50244:x:50244:root\n"
        );
        // Once added, nothing more.
        let all = format!("{group}{}", missing_groups(group, &gids));
        assert_eq!(missing_groups(&all, &gids), "");
        assert_eq!(status_groups("Name:\tx\n"), Vec::<u32>::new());
    }

    #[test]
    fn a_version_line_for_tools_that_read_it() {
        assert_eq!(
            version_line("5.15.197-android13\n"),
            "Linux version 5.15.197-android13 (PocketDev) #1 SMP PREEMPT\n"
        );
        assert!(version_line("").starts_with("Linux version unknown "));
    }
}
