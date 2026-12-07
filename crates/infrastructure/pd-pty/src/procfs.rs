//! A session's processes from `/proc` (Linux and Android; U4's Inspector).
//!
//! The session's program leads its own session (`setsid`, done by
//! `portable-pty`), so its processes are those whose session ID is the
//! program's process ID: the shell, what it runs, and under proot every
//! guest process too. Elsewhere (macOS, Windows) nothing is read.

use std::fs;

use pd_ports::{ProcessEntry, ProcessStats};

/// Clock ticks per second in `/proc/<pid>/stat` (`USER_HZ`): 100 on every
/// Linux and Android build in use.
const TICKS_PER_SEC: u64 = 100;

/// The fields of `/proc/<pid>/stat` that the Inspector uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Stat {
    pub(crate) pid: u32,
    pub(crate) name: String,
    pub(crate) state: char,
    pub(crate) session: u32,
    /// User plus system CPU time, in ticks.
    pub(crate) ticks: u64,
}

/// Parses one `/proc/<pid>/stat` line. The name is in parentheses and may
/// itself hold spaces and parentheses, so the fields after it are found
/// from the last `)`.
pub(crate) fn parse_stat(line: &str) -> Option<Stat> {
    let open = line.find('(')?;
    let close = line.rfind(')')?;
    let pid = line[..open].trim().parse().ok()?;
    let name = line.get(open + 1..close)?.to_owned();
    let rest: Vec<&str> = line.get(close + 1..)?.split_whitespace().collect();
    // After the name: state ppid pgrp session tty tpgid flags minflt
    // cminflt majflt cmajflt utime stime …
    let state = rest.first()?.chars().next()?;
    let session = rest.get(3)?.parse().ok()?;
    let utime: u64 = rest.get(11)?.parse().ok()?;
    let stime: u64 = rest.get(12)?.parse().ok()?;
    Some(Stat {
        pid,
        name,
        state,
        session,
        ticks: utime + stime,
    })
}

/// `VmRSS` from `/proc/<pid>/status`, in bytes.
pub(crate) fn parse_rss(status: &str) -> Option<u64> {
    let line = status.lines().find(|l| l.starts_with("VmRSS:"))?;
    let kb: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kb * 1024)
}

/// `MemTotal` from `/proc/meminfo`, in bytes.
pub(crate) fn parse_mem_total(meminfo: &str) -> Option<u64> {
    let line = meminfo.lines().find(|l| l.starts_with("MemTotal:"))?;
    let kb: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kb * 1024)
}

/// `/proc/<pid>/environ`: `NAME=value` entries, NUL-separated.
pub(crate) fn parse_environ(raw: &[u8]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = raw
        .split(|b| *b == 0)
        .filter_map(|entry| {
            let text = String::from_utf8_lossy(entry);
            let (name, value) = text.split_once('=')?;
            (!name.is_empty()).then(|| (name.to_owned(), value.to_owned()))
        })
        .collect();
    out.sort();
    out
}

fn read_stat(pid: u32) -> Option<Stat> {
    parse_stat(&fs::read_to_string(format!("/proc/{pid}/stat")).ok()?)
}

/// The processes of the session `leader` leads.
fn members(leader: u32) -> Vec<Stat> {
    if !cfg!(any(target_os = "linux", target_os = "android")) {
        return Vec::new();
    }
    let Ok(dir) = fs::read_dir("/proc") else {
        return Vec::new();
    };
    let mut out: Vec<Stat> = dir
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok())
        .filter_map(read_stat)
        .filter(|s| s.session == leader)
        .collect();
    out.sort_by_key(|s| s.pid);
    out
}

/// The IDs of the session's processes (empty where `/proc` cannot be
/// read). A shell with job control puts each job in its own process group,
/// so a signal for "the terminal's programs" goes to every one of these.
pub(crate) fn member_pids(leader: u32) -> Vec<u32> {
    members(leader).into_iter().map(|s| s.pid).collect()
}

/// Whether `pid` belongs to the session `leader` leads.
pub(crate) fn in_session(leader: u32, pid: u32) -> bool {
    read_stat(pid).is_some_and(|s| s.session == leader)
}

/// The session's processes, CPU time and memory now; `None` where `/proc`
/// cannot be read.
pub(crate) fn stats(leader: u32) -> Option<ProcessStats> {
    let list = members(leader);
    if list.is_empty() {
        return None;
    }
    // Under proot the leader is proot itself: the shell it runs has the
    // folder and variables worth showing.
    let shell = list
        .iter()
        .find(|s| !s.name.contains("proot"))
        .map_or(leader, |s| s.pid);
    let mut stats = ProcessStats {
        pid: leader,
        memory_total: fs::read_to_string("/proc/meminfo")
            .ok()
            .and_then(|m| parse_mem_total(&m)),
        // Under proot the leader is proot itself: the shell it runs has
        // the folder worth showing.
        cwd: fs::read_link(format!("/proc/{shell}/cwd"))
            .ok()
            .map(|p| p.display().to_string()),
        env: fs::read(format!("/proc/{shell}/environ"))
            .map(|raw| parse_environ(&raw))
            .unwrap_or_default(),
        ..ProcessStats::default()
    };
    for s in list {
        let memory = fs::read_to_string(format!("/proc/{}/status", s.pid))
            .ok()
            .and_then(|st| parse_rss(&st))
            .unwrap_or(0);
        stats.cpu_ms += s.ticks * 1000 / TICKS_PER_SEC;
        stats.memory += memory;
        stats.processes.push(ProcessEntry {
            pid: s.pid,
            name: s.name,
            memory,
            state: s.state,
        });
    }
    Some(stats)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stat_line_with_spaces_and_parentheses_in_the_name() {
        let line = "4242 (my (odd) prog) S 1 4242 4242 34816 4242 4194560 \
                    100 0 0 0 250 30 0 0 20 0 1 0 12345 1000 200 0";
        let s = parse_stat(line).expect("parses");
        assert_eq!(s.pid, 4242);
        assert_eq!(s.name, "my (odd) prog");
        assert_eq!(s.state, 'S');
        assert_eq!(s.session, 4242);
        assert_eq!(s.ticks, 280);
    }

    #[test]
    fn environ_entries_are_split_and_sorted() {
        let env = parse_environ(b"TERM=xterm\0HOME=/root\0A=b=c\0\0junk\0");
        assert_eq!(
            env,
            [
                ("A".to_owned(), "b=c".to_owned()),
                ("HOME".to_owned(), "/root".to_owned()),
                ("TERM".to_owned(), "xterm".to_owned()),
            ]
        );
    }

    #[test]
    fn rss_and_total_memory_in_bytes() {
        assert_eq!(
            parse_rss("Name:\tsh\nVmRSS:\t   2048 kB\n"),
            Some(2048 * 1024)
        );
        assert_eq!(parse_rss("Name:\tkthread\n"), None);
        assert_eq!(
            parse_mem_total("MemTotal:       8000000 kB\nMemFree: 1 kB\n"),
            Some(8_000_000 * 1024)
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn our_own_process_reads_back() {
        let me = std::process::id();
        let s = read_stat(me).expect("our own stat");
        assert_eq!(s.pid, me);
        assert!(stats(s.session).is_some_and(|st| st.processes.iter().any(|p| p.pid == me)));
    }
}
