//! Job Objects: every process the command starts joins its job.

use std::io;
use std::os::windows::io::AsRawHandle as _;
use std::process::Child;

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, TerminateJobObject,
};

/// An unnamed job holding the command.
#[derive(Debug)]
pub(crate) struct Job(HANDLE);

// SAFETY: a job handle may be used and closed from any thread.
#[allow(unsafe_code)]
unsafe impl Send for Job {}
// SAFETY: as above; TerminateJobObject is thread-safe.
#[allow(unsafe_code)]
unsafe impl Sync for Job {}

impl Job {
    pub(crate) fn containing(child: &Child) -> io::Result<Self> {
        // SAFETY: no security attributes and no name (both may be null).
        #[allow(unsafe_code)]
        let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        let job = Self(handle);
        // SAFETY: both handles are valid: ours just created, the child's
        // owned by `child`, which outlives this call.
        #[allow(unsafe_code)]
        let ok = unsafe { AssignProcessToJobObject(job.0, child.as_raw_handle().cast()) };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(job)
    }

    pub(crate) fn terminate(&self) -> io::Result<()> {
        // SAFETY: `self.0` is a valid job handle until drop.
        #[allow(unsafe_code)]
        let ok = unsafe { TerminateJobObject(self.0, 1) };
        if ok == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY: closed exactly once. Closing does not stop the processes
        // (no KILL_ON_JOB_CLOSE), matching Unix, where a finished command's
        // background processes keep running.
        #[allow(unsafe_code)]
        unsafe {
            CloseHandle(self.0);
        }
    }
}
