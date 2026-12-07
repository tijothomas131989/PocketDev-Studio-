//! # pd-installer — the installer engine
//!
//! [`LocalInstaller`] implements `pd_ports::Installer` on this device. Every
//! installation runs the same four steps (the state machine of
//! `pd_install::Progress` checks the order):
//!
//! 1. **Download** into `downloads/<id>-<digest>.part`, resuming an earlier,
//!    interrupted attempt with an HTTP range request, and hashing with
//!    SHA-256 as the bytes arrive. A file already complete is not fetched
//!    again.
//! 2. **Verify** the digest against the request's. A mismatch deletes the
//!    file; a resumed one is then fetched once more from the start (the
//!    server's file may have changed between attempts).
//! 3. **Unpack** into `staging/<id>`, under the rules of [`extract`].
//! 4. **Commit**: the previous version moves to `old/<id>`, the new one
//!    takes its place in `envs/<id>` (two renames on one file system), and
//!    only then is the old one deleted.
//!
//! **Rollback:** any failure removes the staging directory and leaves the
//! previous version in place. A download that broke off is kept, to resume.
//! **Crash recovery:** an install or removal first finishes or undoes what a
//! crash interrupted: a leftover `staging/<id>` is deleted; a leftover
//! `old/<id>` is restored if `envs/<id>` is missing, else deleted.
//!
//! Each installation runs on its own thread; one id is installed or removed
//! at a time.

#![forbid(unsafe_code)]

mod completion;
mod download;
pub mod extract;
pub mod fetch;
mod track;

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use pd_crypto::Digest32;
use pd_install::{EnvId, InstallRequest, Phase, Step};
use pd_ports::{BoxFuture, CancellationToken, InstallError, Installed, Installer, ProgressSink};

use crate::download::{Downloaded, download};
use crate::extract::{extract, remove_tree};
pub use crate::fetch::{Body, Fetch, HttpFetch};
use crate::track::Tracker;

/// Installs environments under one root directory.
pub struct LocalInstaller {
    root: PathBuf,
    fetch: Arc<dyn Fetch>,
    busy: Arc<Mutex<HashSet<EnvId>>>,
}

impl std::fmt::Debug for LocalInstaller {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LocalInstaller")
            .field("root", &self.root)
            .finish_non_exhaustive()
    }
}

/// Marks an id busy until dropped.
struct Busy {
    set: Arc<Mutex<HashSet<EnvId>>>,
    id: EnvId,
}

impl Busy {
    fn take(set: &Arc<Mutex<HashSet<EnvId>>>, id: &EnvId) -> Result<Self, InstallError> {
        if !set
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id.clone())
        {
            return Err(InstallError::Busy(id.clone()));
        }
        Ok(Self {
            set: Arc::clone(set),
            id: id.clone(),
        })
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        self.set
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.id);
    }
}

/// The directories under the root.
struct Layout {
    downloads: PathBuf,
    staging: PathBuf,
    envs: PathBuf,
    old: PathBuf,
    trash: PathBuf,
}

impl Layout {
    fn new(root: &Path) -> Self {
        Self {
            downloads: root.join("downloads"),
            staging: root.join("staging"),
            envs: root.join("envs"),
            old: root.join("old"),
            trash: root.join("trash"),
        }
    }

    fn create(&self) -> io::Result<()> {
        for d in [
            &self.downloads,
            &self.staging,
            &self.envs,
            &self.old,
            &self.trash,
        ] {
            fs::create_dir_all(d)?;
        }
        Ok(())
    }

    /// Finishes or undoes what a crash interrupted, for `id`.
    fn recover(&self, id: &EnvId) -> io::Result<()> {
        remove_tree(&self.staging.join(id.as_str()))?;
        remove_tree(&self.trash.join(id.as_str()))?;
        let old = self.old.join(id.as_str());
        if fs::symlink_metadata(&old).is_ok() {
            let env = self.envs.join(id.as_str());
            if fs::symlink_metadata(&env).is_ok() {
                remove_tree(&old)?;
            } else {
                tracing::warn!(
                    target: "pd::install",
                    "{id}: restoring the previous version after an interrupted install"
                );
                fs::rename(&old, &env)?;
            }
        }
        Ok(())
    }

    /// Part files of `id` other than `keep`.
    fn stale_parts(&self, id: &EnvId, keep: &Path) -> Vec<PathBuf> {
        let prefix = format!("{id}-");
        fs::read_dir(&self.downloads)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p != keep
                    && p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.starts_with(&prefix))
                    && p.extension().is_some_and(|e| e == "part")
            })
            .collect()
    }
}

fn failed(step: Step, reason: impl Into<String>) -> InstallError {
    InstallError::Failed {
        step,
        reason: reason.into(),
        rolled_back: true,
    }
}

impl LocalInstaller {
    /// Installs under `root`, downloading over HTTPS.
    #[must_use]
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self::with_fetch(root, Arc::new(HttpFetch::new()))
    }

    /// Installs under `root`, fetching with `fetch`.
    #[must_use]
    pub fn with_fetch(root: impl Into<PathBuf>, fetch: Arc<dyn Fetch>) -> Self {
        Self {
            root: root.into(),
            fetch,
            busy: Arc::default(),
        }
    }

    /// Where `id` is installed.
    #[must_use]
    pub fn env_dir(&self, id: &EnvId) -> PathBuf {
        Layout::new(&self.root).envs.join(id.as_str())
    }

    /// Runs one installation to its end on the calling thread.
    ///
    /// # Errors
    /// See [`InstallError`]. Reported to `sink` as well.
    pub fn install_blocking(
        &self,
        request: &InstallRequest,
        sink: ProgressSink,
        cancel: &CancellationToken,
    ) -> Result<Installed, InstallError> {
        request.validate()?;
        let _busy = Busy::take(&self.busy, &request.id)?;
        let mut track = Tracker::new(sink);
        let result = self.run(request, &mut track, cancel);
        // Whatever happened, the state machine ends in a final phase.
        let last = match &result {
            Err(InstallError::Cancelled { step }) => Some(Phase::Cancelled { step: *step }),
            Err(InstallError::Failed {
                step,
                reason,
                rolled_back,
            }) => Some(Phase::Failed {
                step: *step,
                reason: reason.clone(),
                rolled_back: *rolled_back,
            }),
            _ => None,
        };
        if let Some(last) = last {
            let _ = track.set(last);
        }
        match &result {
            Ok(done) => tracing::info!(
                target: "pd::install",
                "{} {} installed: {} entries, {} bytes unpacked, {} skipped",
                request.id,
                request.version,
                done.entries,
                done.unpacked_bytes,
                done.skipped
            ),
            Err(e) => tracing::warn!(target: "pd::install", "{}: {e}", request.id),
        }
        result
    }

    fn run(
        &self,
        request: &InstallRequest,
        track: &mut Tracker,
        cancel: &CancellationToken,
    ) -> Result<Installed, InstallError> {
        let id = &request.id;
        let layout = Layout::new(&self.root);
        let setup = |e: io::Error| {
            failed(
                Step::Download,
                format!("preparing {}: {e}", self.root.display()),
            )
        };
        layout.create().map_err(setup)?;
        layout.recover(id).map_err(setup)?;
        let part = layout
            .downloads
            .join(format!("{id}-{}.part", request.artifact.sha256.short()));
        // An older version's unfinished download is of no use now.
        for stale in layout.stale_parts(id, &part) {
            let _ = fs::remove_file(stale);
        }

        let downloaded = self.fetch_verified(request, &part, track, cancel)?;

        // Unpack into staging.
        let staging = layout.staging.join(id.as_str());
        fs::create_dir(&staging).map_err(|e| failed(Step::Extract, e.to_string()))?;
        let unpacked = extract(
            &part,
            &request.artifact.format,
            request.artifact.strip_components,
            &request.files,
            &staging,
            request.limits,
            track,
            cancel,
        );
        let unpacked = match unpacked {
            Ok(u) => u,
            Err(stop) => {
                if let Err(e) = remove_tree(&staging) {
                    tracing::warn!(target: "pd::install", "{id}: cleaning up: {e}");
                }
                return Err(match stop {
                    extract::Stop::Cancelled => InstallError::Cancelled {
                        step: Step::Extract,
                    },
                    extract::Stop::Failed(reason) => failed(Step::Extract, reason),
                });
            }
        };
        if cancel.is_cancelled() {
            let _ = remove_tree(&staging);
            return Err(InstallError::Cancelled {
                step: Step::Extract,
            });
        }

        // Commit: swap in the new version; restore the old one on failure.
        track
            .set(Phase::Committing)
            .map_err(|r| failed(Step::Commit, r))?;
        let env = layout.envs.join(id.as_str());
        let old = layout.old.join(id.as_str());
        let had_old = fs::symlink_metadata(&env).is_ok();
        let commit = || -> io::Result<()> {
            if had_old {
                fs::rename(&env, &old)?;
            }
            if let Err(e) = fs::rename(&staging, &env) {
                if had_old {
                    fs::rename(&old, &env)?;
                }
                return Err(e);
            }
            Ok(())
        };
        if let Err(e) = commit() {
            let _ = remove_tree(&staging);
            return Err(failed(Step::Commit, e.to_string()));
        }
        if had_old && let Err(e) = remove_tree(&old) {
            // Installed all the same; the next install or removal retries.
            tracing::warn!(target: "pd::install", "{id}: removing the previous version: {e}");
        }
        let _ = fs::remove_file(&part);
        track
            .set(Phase::Installed)
            .map_err(|r| failed(Step::Commit, r))?;
        let path = fs::canonicalize(&env).unwrap_or(env);
        Ok(Installed {
            path: path.to_string_lossy().into_owned(),
            download_bytes: downloaded.bytes,
            unpacked_bytes: unpacked.bytes,
            entries: unpacked.entries,
            skipped: unpacked.skipped,
        })
    }

    /// Steps 1 and 2: a part file whose digest is the request's.
    fn fetch_verified(
        &self,
        request: &InstallRequest,
        part: &Path,
        track: &mut Tracker,
        cancel: &CancellationToken,
    ) -> Result<Downloaded, InstallError> {
        let expected = Digest32::from_bytes(*request.artifact.sha256.as_bytes());
        let mut resume = part.exists();
        loop {
            let got = download(&*self.fetch, request, part, resume, track, cancel);
            let got = match got {
                Ok(d) => d,
                Err(download::Stop::Cancelled) => {
                    return Err(InstallError::Cancelled {
                        step: Step::Download,
                    });
                }
                Err(download::Stop::Failed { reason, keep }) => {
                    if !keep {
                        let _ = fs::remove_file(part);
                    }
                    return Err(failed(Step::Download, reason));
                }
            };
            track
                .set(Phase::Verifying)
                .map_err(|r| failed(Step::Verify, r))?;
            if got.digest.ct_eq(&expected) {
                return Ok(got);
            }
            let _ = fs::remove_file(part);
            if got.resumed_from > 0 && resume {
                tracing::warn!(
                    target: "pd::install",
                    "{}: the resumed download did not match its SHA-256; downloading it again",
                    request.id
                );
                resume = false;
                continue;
            }
            return Err(failed(
                Step::Verify,
                format!(
                    "the download's SHA-256 is {}, not the expected {}",
                    got.digest, request.artifact.sha256
                ),
            ));
        }
    }

    /// Removes `id` on the calling thread.
    ///
    /// # Errors
    /// [`InstallError::Busy`], or a file system failure.
    pub fn remove_blocking(&self, id: &EnvId) -> Result<(), InstallError> {
        let _busy = Busy::take(&self.busy, id)?;
        let layout = Layout::new(&self.root);
        let io_fail = |e: io::Error| failed(Step::Commit, format!("removing {id}: {e}"));
        layout.create().map_err(io_fail)?;
        layout.recover(id).map_err(io_fail)?;
        let env = layout.envs.join(id.as_str());
        if fs::symlink_metadata(&env).is_ok() {
            // Out of sight first, so a half-deleted tree is never "installed".
            let trash = layout.trash.join(id.as_str());
            fs::rename(&env, &trash).map_err(io_fail)?;
            remove_tree(&trash).map_err(io_fail)?;
        }
        for part in layout.stale_parts(id, Path::new("")) {
            let _ = fs::remove_file(part);
        }
        tracing::info!(target: "pd::install", "{id} removed");
        Ok(())
    }
}

/// Runs `work` on a new thread; a panic becomes `on_panic`.
fn on_thread<T: Send + 'static>(
    name: &str,
    on_panic: T,
    work: impl FnOnce() -> T + Send + 'static,
) -> BoxFuture<'static, T> {
    let (done, completer) = completion::completion();
    let spawned = std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
            completer.complete(result.unwrap_or(on_panic));
        });
    match spawned {
        Ok(_) => Box::pin(done),
        Err(e) => {
            tracing::error!(target: "pd::install", "cannot start a worker thread: {e}");
            Box::pin(std::future::pending())
        }
    }
}

impl Installer for LocalInstaller {
    fn install(
        &self,
        request: InstallRequest,
        progress: ProgressSink,
        cancel: CancellationToken,
    ) -> BoxFuture<'static, Result<Installed, InstallError>> {
        let this = Self {
            root: self.root.clone(),
            fetch: Arc::clone(&self.fetch),
            busy: Arc::clone(&self.busy),
        };
        on_thread(
            "pd-install",
            Err(failed(Step::Download, "the installer stopped unexpectedly")),
            move || this.install_blocking(&request, progress, &cancel),
        )
    }

    fn remove(&self, id: EnvId) -> BoxFuture<'static, Result<(), InstallError>> {
        let this = Self {
            root: self.root.clone(),
            fetch: Arc::clone(&self.fetch),
            busy: Arc::clone(&self.busy),
        };
        on_thread(
            "pd-uninstall",
            Err(failed(Step::Commit, "the installer stopped unexpectedly")),
            move || this.remove_blocking(&id),
        )
    }
}
