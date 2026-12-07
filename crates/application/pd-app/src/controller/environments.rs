//! Installing and removing environments, and the registry of what is
//! installed (Stage 3.5).
//!
//! The registry lives in the encrypted store, written by the controller's
//! single writer task. It is read with the settings at startup. An install
//! that finishes before that is merged in (it is newer). A registry that
//! cannot be read (written by a newer version, say) is never written over:
//! installs still work, but are not recorded, and Diagnostics says why.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, PoisonError};

use pd_core::Timestamp;
use pd_install::{EnvId, EnvRecord, EnvRegistry, InstallRequest, Phase, Step};
use pd_ports::{
    CancellationToken, ExecutionEnvironment, GuestLauncher, InstallError, Installer, StorageError,
    boxed,
};

use super::{AppController, Shared};

/// An install's task: `Send` on native targets, where tasks move between
/// worker threads (WebAssembly is single-threaded, as in `BoxTask`).
#[cfg(not(target_arch = "wasm32"))]
pub(super) type InstallTask = Pin<Box<dyn Future<Output = Result<(), String>> + Send>>;
/// An install's task (WebAssembly: single-threaded, no `Send`).
#[cfg(target_arch = "wasm32")]
pub(super) type InstallTask = Pin<Box<dyn Future<Output = Result<(), String>>>>;
use crate::snapshot::{Environments, InstallJob, Offer};

/// The catalogue for this device's architecture (empty where there is
/// none).
pub(super) fn catalogue() -> Vec<InstallRequest> {
    pd_install::Arch::this_device().map_or_else(Vec::new, pd_install::catalogue)
}

/// Which environment programs run in now (Stage 8).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InUse {
    /// None yet.
    Nothing,
    /// The device's own.
    Device,
    /// An installed one: the default.
    Installed(EnvId),
}

impl InUse {
    fn of(default: Option<EnvId>) -> Self {
        default.map_or(Self::Device, Self::Installed)
    }
}

/// Told the environment new terminals should open in (Stage 8).
pub type DefaultListener = Arc<dyn Fn(Arc<dyn ExecutionEnvironment>) + Send + Sync>;

/// The registry's record of a finished install. Its developer tools are
/// not set up: a reinstall replaces them too.
fn installed_record(
    request: InstallRequest,
    done: pd_ports::Installed,
    at: Timestamp,
) -> EnvRecord {
    EnvRecord {
        id: request.id,
        name: request.name,
        version: request.version,
        path: done.path,
        url: request.artifact.url,
        sha256: request.artifact.sha256,
        download_bytes: done.download_bytes,
        unpacked_bytes: done.unpacked_bytes,
        installed_at: at,
        tools_at: None,
    }
}

pub const REGISTRY_NAMESPACE: &str = "environments";
pub const REGISTRY_KEY: &str = "registry";

/// The saved registry, as read at startup.
pub enum Stored {
    Missing,
    Found(EnvRegistry),
    Unreadable(String),
}

pub fn decode_registry(read: Result<Option<Vec<u8>>, StorageError>) -> Stored {
    match read {
        Ok(None) => Stored::Missing,
        Ok(Some(bytes)) => match EnvRegistry::decode(&bytes) {
            Ok((registry, skipped)) => {
                if skipped > 0 {
                    tracing::warn!(
                        target: "pd::install",
                        "{skipped} damaged environment records skipped"
                    );
                }
                Stored::Found(registry)
            }
            Err(e) => Stored::Unreadable(e.to_string()),
        },
        Err(e) => Stored::Unreadable(e.to_string()),
    }
}

fn registry_of(envs: &Environments) -> EnvRegistry {
    let mut r = EnvRegistry::new();
    for e in &envs.installed {
        r.upsert(e.clone());
    }
    r.set_default(envs.default_env.clone());
    r
}

/// Folds the saved registry into the state. Returns the registry to save
/// when installs finished before it was read.
pub fn merge_registry(envs: &mut Environments, stored: Stored) -> Option<Vec<u8>> {
    let since_start = std::mem::take(&mut envs.installed);
    let mut registry = match stored {
        Stored::Found(r) => r,
        Stored::Missing => EnvRegistry::new(),
        Stored::Unreadable(reason) => {
            tracing::warn!(target: "pd::install", "the environment registry cannot be read: {reason}");
            envs.installed = since_start;
            envs.error = Some(format!(
                "The list of installed environments cannot be read: {reason}"
            ));
            return None;
        }
    };
    let changed = !since_start.is_empty();
    for record in since_start {
        registry.upsert(record);
    }
    envs.installed = registry.iter().cloned().collect();
    envs.default_env = registry.default_id().cloned();
    envs.loaded = true;
    tracing::info!(
        target: "pd::install",
        "{} environments installed",
        envs.installed.len()
    );
    changed.then(|| registry.encode())
}

impl AppController {
    /// Lets the app install environments on this device.
    pub fn attach_installer(&self, installer: Arc<dyn Installer>) {
        *self
            .shared
            .installer
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(installer);
        self.change(
            |s| !s.environments.available,
            |s| s.environments.available = true,
        );
        self.refresh_guided();
    }

    /// Lets the app run installed environments on this device (proot), and
    /// so offer the catalogue's (Stage 5).
    pub fn attach_guests(&self, launcher: Arc<dyn GuestLauncher>) {
        *self
            .shared
            .guests
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(launcher);
        let offers: Vec<Offer> = catalogue()
            .into_iter()
            .map(|r| Offer {
                id: r.id,
                name: r.name,
                version: r.version,
                download_bytes: r.artifact.size,
            })
            .collect();
        self.change(
            |s| !s.environments.can_open,
            |s| {
                s.environments.can_open = true;
                s.environments.offers = offers;
            },
        );
        self.apply_default(false);
        self.refresh_guided();
    }

    /// Installs the catalogue's `id`, where it is offered.
    pub(super) fn install_offer(&self, id: &EnvId) {
        let offered = self
            .shared
            .lock()
            .environments
            .offers
            .iter()
            .any(|o| &o.id == id);
        match catalogue().into_iter().find(|r| &r.id == id) {
            Some(request) if offered => self.start_install(request),
            _ => tracing::warn!(target: "pd::install", "{id} is not offered on this device"),
        }
    }

    /// The installed environment `id`, as a place to run programs.
    ///
    /// # Errors
    /// Not installed, nothing here can run it, or why it cannot run.
    pub fn open_guest(&self, id: &EnvId) -> Result<Arc<dyn ExecutionEnvironment>, String> {
        let launcher = self
            .shared
            .guests
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .ok_or_else(|| "this device cannot run installed environments".to_owned())?;
        let record = self
            .shared
            .lock()
            .environments
            .installed
            .iter()
            .find(|e| &e.id == id)
            .cloned()
            .ok_or_else(|| format!("{id} is not installed"))?;
        let opened = launcher.open(&record);
        match &opened {
            Ok(_) => tracing::info!(target: "pd::install", "{id} opened"),
            Err(e) => tracing::warn!(target: "pd::install", "{id} cannot be opened: {e}"),
        }
        opened
    }

    fn installer(&self) -> Option<Arc<dyn Installer>> {
        self.shared
            .installer
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub(super) fn start_install(&self, request: InstallRequest) {
        let cancel = self.shared.ports.executor.shutdown_token().child_token();
        if let Some(task) = self.install_task(request, cancel) {
            self.shared.ports.executor.spawn(
                "install",
                boxed(async move {
                    let _ = task.await;
                }),
            );
        }
    }

    /// Starts installing `request`: the job appears at once; the returned
    /// task does the work and records the result. `None` when there is no
    /// installer or `request` is already being installed. `cancel` stops it
    /// (as does [`AppCommand::CancelInstall`](super::AppCommand)).
    pub(super) fn install_task(
        &self,
        request: InstallRequest,
        cancel: CancellationToken,
    ) -> Option<InstallTask> {
        let Some(installer) = self.installer() else {
            tracing::warn!(target: "pd::install", "{}: no installer on this device", request.id);
            return None;
        };
        let id = request.id.clone();
        {
            let mut installs = self
                .shared
                .installs
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if installs.contains_key(&id) {
                tracing::info!(target: "pd::install", "{id} is already being installed");
                return None;
            }
            installs.insert(id.clone(), cancel.clone());
        }
        let job = InstallJob {
            id: id.clone(),
            name: request.name.clone(),
            version: request.version.clone(),
            phase: Phase::Queued,
        };
        self.shared.update(|s| {
            s.environments.jobs.retain(|j| j.id != id);
            s.environments.jobs.push(job);
        });
        tracing::info!(
            target: "pd::install",
            "installing {id} {} ({})",
            request.version,
            request.artifact.sha256.short()
        );
        let shared = Arc::clone(&self.shared);
        let sink_shared = Arc::clone(&self.shared);
        let sink_id = id.clone();
        let sink = Arc::new(move |phase: &Phase| {
            sink_shared.update(|s| {
                if let Some(j) = s.environments.jobs.iter_mut().find(|j| j.id == sink_id) {
                    j.phase = phase.clone();
                }
            });
        });
        Some(Box::pin(async move {
            let result = installer.install(request.clone(), sink, cancel).await;
            shared
                .installs
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&request.id);
            match result {
                Ok(done) => {
                    let record = installed_record(request, done, shared.ports.clock.now());
                    let mut save = None;
                    shared.update(|s| {
                        let envs = &mut s.environments;
                        let mut registry = registry_of(envs);
                        registry.upsert(record);
                        envs.installed = registry.iter().cloned().collect();
                        // Only over a registry that was read (or absent).
                        if envs.loaded {
                            save = Some(registry.encode());
                        }
                    });
                    if let Some(bytes) = save {
                        shared.save_registry(bytes);
                    }
                    Ok(())
                }
                // The installer reported its own final phase.
                Err(e @ (InstallError::Failed { .. } | InstallError::Cancelled { .. })) => {
                    Err(e.to_string())
                }
                Err(e) => {
                    tracing::warn!(target: "pd::install", "{}: {e}", request.id);
                    let reason = e.to_string();
                    let shown = reason.clone();
                    shared.update(|s| {
                        if let Some(j) = s.environments.jobs.iter_mut().find(|j| j.id == request.id)
                        {
                            j.phase = Phase::Failed {
                                step: Step::Download,
                                reason: shown,
                                rolled_back: true,
                            };
                        }
                    });
                    Err(reason)
                }
            }
        }))
    }

    pub(super) fn cancel_install(&self, id: &EnvId) {
        if let Some(token) = self
            .shared
            .installs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(id)
        {
            tracing::info!(target: "pd::install", "cancelling the installation of {id}");
            token.cancel();
        }
    }

    pub(super) fn start_remove(&self, id: EnvId) {
        let Some(installer) = self.installer() else {
            return;
        };
        if !self.shared.lock().environments.loaded {
            // Removing before the registry is read would bring the entry
            // back when it is.
            tracing::warn!(target: "pd::install", "{id}: not removed, the registry is not read yet");
            return;
        }
        let shared: Arc<Shared> = Arc::clone(&self.shared);
        self.shared.ports.executor.spawn(
            "remove-environment",
            boxed(async move {
                let result = installer.remove(id.clone()).await;
                let mut save = None;
                shared.update(|s| {
                    let envs = &mut s.environments;
                    match &result {
                        Ok(()) => {
                            envs.installed.retain(|e| e.id != id);
                            if envs.default_env.as_ref() == Some(&id) {
                                envs.default_env = None;
                            }
                            envs.jobs.retain(|j| j.id != id);
                            envs.error = None;
                            save = Some(registry_of(envs).encode());
                        }
                        Err(e) => envs.error = Some(format!("{id} was not removed: {e}")),
                    }
                });
                // The installer logs a removal; only a failure is new here.
                if let Err(e) = result {
                    tracing::warn!(target: "pd::install", "{id} was not removed: {e}");
                }
                if let Some(bytes) = save {
                    shared.save_registry(bytes);
                }
                // The device's own, if the default was removed.
                AppController { shared }.apply_default(false);
            }),
        );
    }

    /// Tells `listener` the environment new terminals should open in, now
    /// and whenever it changes (Stage 8). Called on any thread.
    pub fn on_default_environment(
        &self,
        listener: impl Fn(Arc<dyn ExecutionEnvironment>) + Send + Sync + 'static,
    ) {
        let listener: DefaultListener = Arc::new(listener);
        *self
            .shared
            .default_listener
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(Arc::clone(&listener));
        let current = self
            .shared
            .environment
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some(env) = current {
            listener(env);
        }
    }

    /// Makes `id` the default (`None`: the device's own), saves it, and
    /// moves the terminal and the Runtime Manager there.
    pub(super) fn set_default(&self, id: Option<&EnvId>) {
        let mut save = None;
        self.shared.update(|s| {
            let envs = &mut s.environments;
            if !envs.loaded || envs.default_env.as_ref() == id {
                return;
            }
            let mut registry = registry_of(envs);
            if registry.set_default(id.cloned()) {
                envs.default_env = id.cloned();
                envs.error = None;
                save = Some(registry.encode());
            }
        });
        let Some(bytes) = save else {
            tracing::info!(target: "pd::install", "default environment not changed");
            return;
        };
        match id {
            Some(id) => {
                tracing::info!(target: "pd::install", "{id} is now the default environment");
            }
            None => {
                tracing::info!(target: "pd::install", "this device is now the default environment");
            }
        }
        self.shared.save_registry(bytes);
        self.apply_default(true);
    }

    /// Puts the saved default in use, if it is not already and this device
    /// can open it; the device's own otherwise. `scan`: look for its
    /// toolchains at once.
    pub(super) fn apply_default(&self, scan: bool) {
        let (wanted, can_open) = {
            let s = self.shared.lock();
            let envs = &s.environments;
            if !envs.loaded {
                return;
            }
            (envs.default_env.clone(), envs.can_open)
        };
        // Without a launcher (yet) an installed default cannot be opened:
        // the device's own stays until one is attached.
        let wanted = wanted.filter(|_| can_open);
        let mut applied = self
            .shared
            .applied_default
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if *applied == InUse::of(wanted.clone()) {
            return;
        }
        let env = match &wanted {
            None => self
                .shared
                .device_environment
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone(),
            Some(id) => match self.open_guest(id) {
                Ok(env) => Some(env),
                Err(reason) => {
                    let message = format!(
                        "{id} cannot be opened ({reason}): new terminals open on this device."
                    );
                    self.shared.update(|s| s.environments.error = Some(message));
                    None
                }
            },
        };
        let Some(env) = env else {
            return;
        };
        *applied = InUse::of(wanted);
        drop(applied);
        self.use_environment(Arc::clone(&env));
        let listener = self
            .shared
            .default_listener
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some(listener) = listener {
            listener(env);
        }
        if scan {
            self.start_toolchain_scan();
        }
    }

    /// Records that `id`'s developer tools were set up at `at`. The first
    /// environment set up becomes the default. Returns whether `id` is the
    /// default now.
    pub(super) fn record_tools(&self, id: &EnvId, at: Timestamp) -> bool {
        let mut save = None;
        let mut is_default = false;
        self.shared.update(|s| {
            let envs = &mut s.environments;
            let Some(record) = envs.installed.iter_mut().find(|r| &r.id == id) else {
                return;
            };
            record.tools_at = Some(at);
            if envs.default_env.is_none() {
                envs.default_env = Some(id.clone());
            }
            is_default = envs.default_env.as_ref() == Some(id);
            if envs.loaded {
                save = Some(registry_of(envs).encode());
            }
        });
        if let Some(bytes) = save {
            self.shared.save_registry(bytes);
        }
        is_default
    }
}
