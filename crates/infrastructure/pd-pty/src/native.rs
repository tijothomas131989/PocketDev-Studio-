use std::io::{Read as _, Write};
use std::sync::Arc;

use pd_platform_process::Signal;
use pd_ports::{
    ProcessSignal, ProcessStats, PtyError, PtyLauncher, PtyOutput, PtySession, SpawnRequest,
};
use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};

/// Bytes read from the PTY at a time.
const READ_CHUNK: usize = 64 * 1024;

/// Terminal sessions on the operating system's pseudo-terminals.
#[derive(Debug, Clone, Default)]
pub struct NativePty {
    /// The shell for requests without a program; `None` picks the
    /// platform's (`$SHELL`, `/system/bin/sh` on Android, `%COMSPEC%` on
    /// Windows).
    pub shell: Option<String>,
    /// The folder sessions start in when the request names none, and the
    /// `HOME` they get when the app has none (Android apps do not).
    pub home: Option<String>,
}

impl NativePty {
    /// The shell a default session runs.
    #[must_use]
    pub fn default_shell(&self) -> String {
        if let Some(s) = &self.shell {
            return s.clone();
        }
        if cfg!(target_os = "android") {
            return "/system/bin/sh".into();
        }
        if cfg!(windows) {
            return std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".into());
        }
        std::env::var("SHELL")
            .ok()
            .filter(|s| !s.is_empty() && std::path::Path::new(s).exists())
            .unwrap_or_else(|| "/bin/sh".into())
    }
}

fn size(cols: u16, rows: u16) -> PtySize {
    PtySize {
        rows: rows.max(1),
        cols: cols.max(2),
        pixel_width: 0,
        pixel_height: 0,
    }
}

struct Session {
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    killer: Box<dyn ChildKiller + Send + Sync>,
    /// The program's process ID; it leads its own session and process
    /// group (the PTY's controlling terminal), so the group ID is the same.
    pid: Option<u32>,
}

fn os_signal(signal: ProcessSignal) -> Signal {
    match signal {
        ProcessSignal::Pause => Signal::Stop,
        ProcessSignal::Resume => Signal::Continue,
        ProcessSignal::Interrupt => Signal::Interrupt,
        ProcessSignal::Terminate => Signal::Terminate,
        ProcessSignal::Kill => Signal::Kill,
    }
}

impl PtySession for Session {
    fn write(&mut self, bytes: &[u8]) -> Result<(), PtyError> {
        self.writer
            .write_all(bytes)
            .and_then(|()| self.writer.flush())
            .map_err(|e| PtyError::Closed(e.to_string()))
    }

    fn resize(&mut self, cols: u16, rows: u16) -> Result<(), PtyError> {
        self.master
            .resize(size(cols, rows))
            .map_err(|e| PtyError::Closed(e.to_string()))
    }

    fn kill(&mut self) {
        // Already gone is fine.
        let _ = self.killer.kill();
    }

    fn signal(&mut self, signal: ProcessSignal) -> Result<(), PtyError> {
        let pid = self
            .pid
            .ok_or_else(|| PtyError::Unsupported("no process ID".into()))?;
        let sig = os_signal(signal);
        // Every process of the terminal, not only the shell's group: a
        // shell with job control runs each job in a group of its own. The
        // shell goes last, so a job is stopped before its parent notices.
        let mut pids = crate::procfs::member_pids(pid);
        if pids.is_empty() {
            return pd_platform_process::signal_group(pid, sig)
                .map_err(|e| PtyError::Closed(e.to_string()));
        }
        pids.retain(|p| *p != pid);
        pids.push(pid);
        if signal == ProcessSignal::Resume {
            pids.reverse();
        }
        for p in pids {
            // A process that ended meanwhile is fine.
            let _ = pd_platform_process::signal_process(p, sig);
        }
        Ok(())
    }

    fn signal_process(&mut self, pid: u32, signal: ProcessSignal) -> Result<(), PtyError> {
        let leader = self
            .pid
            .ok_or_else(|| PtyError::Unsupported("no process ID".into()))?;
        if !crate::procfs::in_session(leader, pid) {
            return Err(PtyError::Closed(format!(
                "process {pid} is not in this terminal"
            )));
        }
        pd_platform_process::signal_process(pid, os_signal(signal))
            .map_err(|e| PtyError::Closed(e.to_string()))
    }

    fn pid(&self) -> Option<u32> {
        self.pid
    }

    fn stats(&self) -> Option<ProcessStats> {
        crate::procfs::stats(self.pid?)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.kill();
    }
}

impl PtyLauncher for NativePty {
    fn spawn(
        &self,
        request: SpawnRequest,
        output: Arc<dyn PtyOutput>,
    ) -> Result<Box<dyn PtySession>, PtyError> {
        let spawn_err = |e: &dyn std::fmt::Display| PtyError::Spawn(e.to_string());
        let pair = native_pty_system()
            .openpty(size(request.cols, request.rows))
            .map_err(|e| spawn_err(&e))?;
        let program = request.program.unwrap_or_else(|| self.default_shell());
        let mut cmd = CommandBuilder::new(&program);
        cmd.args(&request.args);
        let env_home = std::env::var("HOME").ok().filter(|h| !h.is_empty());
        let home = env_home.clone().or_else(|| self.home.clone());
        if let Some(dir) = request.cwd.clone().or_else(|| home.clone()) {
            cmd.cwd(dir);
        }
        if env_home.is_none()
            && let Some(dir) = &home
        {
            // Android apps have no HOME; shells need one.
            cmd.env("HOME", dir);
        }
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        cmd.env("TERM_PROGRAM", "PocketDev");
        for (k, v) in &request.env {
            cmd.env(k, v);
        }
        let mut child = pair.slave.spawn_command(cmd).map_err(|e| spawn_err(&e))?;
        // Only the child keeps the slave side open, so reads end when it exits.
        drop(pair.slave);
        let mut reader = pair.master.try_clone_reader().map_err(|e| spawn_err(&e))?;
        let writer = pair.master.take_writer().map_err(|e| spawn_err(&e))?;
        let killer = child.clone_killer();
        let pid = child.process_id();
        tracing::info!(target: "pd::pty", "started {program}");

        std::thread::Builder::new()
            .name("pd-pty-reader".into())
            .spawn(move || {
                let mut buf = vec![0u8; READ_CHUNK];
                loop {
                    match reader.read(&mut buf) {
                        // EOF, or EIO once the program has gone (Linux).
                        Ok(0) | Err(_) => break,
                        Ok(n) => output.output(buf[..n].to_vec()),
                    }
                }
                let code = match child.wait() {
                    Ok(status) if status.signal().is_none() => {
                        i32::try_from(status.exit_code()).ok()
                    }
                    _ => None,
                };
                tracing::info!(target: "pd::pty", "{program} ended: {code:?}");
                output.exited(code);
            })
            .map_err(|e| spawn_err(&e))?;

        Ok(Box::new(Session {
            master: pair.master,
            writer,
            killer,
            pid,
        }))
    }

    fn shell_name(&self) -> String {
        self.default_shell()
    }
}
