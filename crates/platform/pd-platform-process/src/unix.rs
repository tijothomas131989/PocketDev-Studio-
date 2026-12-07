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
        // Everyone in the group has already ended.
        if e.raw_os_error() == Some(libc::ESRCH) {
            Ok(())
        } else {
            Err(e)
        }
    }
}
