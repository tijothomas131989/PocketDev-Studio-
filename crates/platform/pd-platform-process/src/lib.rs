//! # pd-platform-process
//!
//! [`ProcessTree`]: a command and every process it starts, so that stopping
//! the command (on a timeout, or when the user cancels) stops all of them.
//! Killing only the command leaves its children running: `sh -c 'make'`
//! would stop `sh` while `make` and the compilers it started carry on.
//!
//! - **Unix** (Linux, Android, macOS): the command leads a new process group
//!   ([`prepare`] sets that up before it starts, with `std`'s safe
//!   `process_group(0)`); [`ProcessTree::kill`] sends `SIGKILL` to the whole
//!   group. A process that deliberately leaves the group (`setsid`, as
//!   daemons do) is not stopped.
//! - **Windows**: the command is put in a Job Object as soon as it starts;
//!   its children join the job, and [`ProcessTree::kill`] terminates the job.
//!   A child started in the instant between the command starting and joining
//!   the job is not in it.
//! - **Elsewhere** (the web): nothing to do; there are no processes.
//!
//! Kill before reaping the command (`Child::wait`): until then its process ID
//! cannot be reused, so the signal cannot reach an unrelated group.

use std::io;
use std::process::{Child, Command};

#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

/// Puts the command in a group of its own once it starts. Call on every
/// command that will be adopted by [`ProcessTree::adopt`].
pub fn prepare(command: &mut Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        command.process_group(0);
    }
    #[cfg(not(unix))]
    let _ = command;
}

/// A started command and the processes it starts.
#[derive(Debug)]
pub struct ProcessTree {
    #[cfg(unix)]
    group: unix::Group,
    #[cfg(windows)]
    job: Option<windows::Job>,
}

impl ProcessTree {
    /// Takes charge of `child`, started from a [`prepare`]d command.
    ///
    /// On Windows, failing to create or join the job is not an error: the
    /// tree then falls back to stopping the command alone, and says so in
    /// the returned reason.
    #[must_use]
    pub fn adopt(child: &Child) -> (Self, Option<String>) {
        #[cfg(unix)]
        {
            (
                Self {
                    group: unix::Group::of(child),
                },
                None,
            )
        }
        #[cfg(windows)]
        {
            match windows::Job::containing(child) {
                Ok(job) => (Self { job: Some(job) }, None),
                Err(e) => (
                    Self { job: None },
                    Some(format!("cannot group the command's processes: {e}")),
                ),
            }
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = child;
            (Self {}, None)
        }
    }

    /// Stops every process in the tree, the command included. Processes
    /// that already ended are not an error.
    ///
    /// # Errors
    /// When the operating system refuses (not expected for our own
    /// processes).
    pub fn kill(&self) -> io::Result<()> {
        #[cfg(unix)]
        {
            self.group.kill()
        }
        #[cfg(windows)]
        {
            self.job.as_ref().map_or(Ok(()), windows::Job::terminate)
        }
        #[cfg(not(any(unix, windows)))]
        {
            Ok(())
        }
    }
}

/// A signal for [`signal_group`] and [`signal_process`] (U4: the
/// Terminal's Pause, Resume and Stop, and the Inspector's kill button).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signal {
    /// `SIGSTOP`.
    Stop,
    /// `SIGCONT`.
    Continue,
    /// `SIGINT`.
    Interrupt,
    /// `SIGTERM`.
    Terminate,
    /// `SIGKILL`.
    Kill,
}

/// Sends `signal` to process group `pgid` (a terminal session's shell
/// leads its own). A group that has already ended is not an error.
///
/// # Errors
/// On platforms without process groups (Windows, the web), and when the
/// operating system refuses.
pub fn signal_group(pgid: u32, signal: Signal) -> io::Result<()> {
    #[cfg(unix)]
    {
        unix::signal(-unix::pid(pgid)?, signal)
    }
    #[cfg(not(unix))]
    {
        let _ = (pgid, signal);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "no signals here",
        ))
    }
}

/// Sends `signal` to one process.
///
/// # Errors
/// As [`signal_group`].
pub fn signal_process(pid: u32, signal: Signal) -> io::Result<()> {
    #[cfg(unix)]
    {
        unix::signal(unix::pid(pid)?, signal)
    }
    #[cfg(not(unix))]
    {
        let _ = (pid, signal);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "no signals here",
        ))
    }
}

#[cfg(all(test, unix))]
mod tests;
#[cfg(all(test, windows))]
mod tests_windows;
