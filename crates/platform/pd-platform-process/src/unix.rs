//! Process groups: `kill(-pgid, SIGKILL)`.

use std::io;
use std::process::Child;

/// The process group a prepared command leads (its ID is the command's).
#[derive(Debug)]
pub(crate) struct Group {
    id: libc::pid_t,
}

impl Group {
    pub(crate) fn of(child: &Child) -> Self {
        Self {
            // Process IDs fit in pid_t; `u32` is std's portable choice.
            id: libc::pid_t::try_from(child.id()).unwrap_or(libc::pid_t::MAX),
        }
    }

    pub(crate) fn kill(&self) -> io::Result<()> {
        // Never signal group 0 (our own) or -1 (every process we may).
        if self.id <= 1 {
            return Err(io::Error::other("not a process group of ours"));
        }
        // SAFETY: `kill` takes plain integers and touches no memory of ours.
        #[allow(unsafe_code)]
        let r = unsafe { libc::kill(-self.id, libc::SIGKILL) };
        if r == 0 {
            return Ok(());
        }
        let e = io::Error::last_os_error();
        match e.raw_os_error() {
            // Everyone in the group has already ended.
            Some(libc::ESRCH) => Ok(()),
            // Darwin answers EPERM, not ESRCH, when the group holds only
            // processes that ended and are not yet reaped (zombies). Our
            // own children never deny us otherwise.
            Some(libc::EPERM) if cfg!(target_vendor = "apple") => Ok(()),
            _ => Err(e),
        }
    }
}

/// A process ID as `pid_t`, refusing 0 and 1 (our group, init) and what
/// does not fit: a mistaken 0 or -1 would signal far more than meant.
pub(crate) fn pid(id: u32) -> io::Result<libc::pid_t> {
    match libc::pid_t::try_from(id) {
        Ok(p) if p > 1 => Ok(p),
        _ => Err(io::Error::other("not a process of ours")),
    }
}

/// `kill(target, signal)`: a negative target is a process group.
pub(crate) fn signal(target: libc::pid_t, signal: crate::Signal) -> io::Result<()> {
    let number = match signal {
        crate::Signal::Stop => libc::SIGSTOP,
        crate::Signal::Continue => libc::SIGCONT,
        crate::Signal::Interrupt => libc::SIGINT,
        crate::Signal::Terminate => libc::SIGTERM,
        crate::Signal::Kill => libc::SIGKILL,
    };
    // SAFETY: `kill` takes plain integers and touches no memory of ours.
    #[allow(unsafe_code)]
    let r = unsafe { libc::kill(target, number) };
    if r == 0 {
        return Ok(());
    }
    let e = io::Error::last_os_error();
    match e.raw_os_error() {
        // It has already ended.
        Some(libc::ESRCH) => Ok(()),
        _ => Err(e),
    }
}
