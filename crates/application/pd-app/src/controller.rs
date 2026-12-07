//! The UI-facing controller: accepts commands, runs use cases on the
//! executor, publishes snapshots.

use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use std::collections::HashMap;

use pd_core::Route;
use pd_install::{EnvId, InstallRequest};
use pd_ports::{
    CancellationToken, Clipboard, Clock, ExecutionEnvironment, Executor, ExportFile, HealthProbe,
    Installer, KeyValueStore, LogReader, Outcome, ReportExporter, SnapshotSink, boxed,
    with_cancellation,
};
use pd_theme_model::{ThemeFamily, ThemeMode};

use crate::incidents::{self, INCIDENTS_KEY, INCIDENTS_NAMESPACE, Incident};
use crate::report::{AppInfo, HealthReport};
use crate::self_check::{self, SelfCheckDepth};
use crate::sessions::SessionSummary;
use crate::settings::{SETTINGS_KEY, SETTINGS_NAMESPACE, Settings};
use crate::snapshot::{AppSnapshot, ReportAction, ReportState, SelfCheckState, SettingsStatus};
use crate::toolchains::{self, ToolchainScan, ToolchainState};

mod device;
mod environments;
mod foundation;
mod guided;

pub use device::work_notice;

use environments::{REGISTRY_KEY, REGISTRY_NAMESPACE};

/// Everything the UI can ask the application to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppCommand {
    /// Read saved settings and incident history (once, at launch).
    RestoreSettings,
    /// The launch-time self-check: built-in checks and light probes.
    RunStartupSelfCheck,
    /// A full self-check, asked for by the user: also runs heavy probes.
    RunSelfCheck,
    /// Switch to another theme family, keeping the Light/Dark mode.
    SetThemeFamily(ThemeFamily),
    /// Switch Light/Dark, keeping the family.
    SetThemeMode(ThemeMode),
    /// Turn the Reduced Motion setting on or off.
    SetReducedMotion(bool),
    /// Go to a top-level destination.
    Navigate(Route),
    /// Copy the log records that match a filter (already redacted) to the
    /// clipboard.
    CopyLogs(crate::LogFilter),
    /// Stage 8: where new terminals open and the Runtime Manager looks: an
    /// installed environment, or `None` for the device's own.
    SetDefaultEnvironment(Option<EnvId>),
    /// Copy the sanitised health report (text) to the clipboard.
    CopyReport,
    /// Save the sanitised health report as `.txt` and `.json`.
    ExportReport,
    /// The terminal sessions now open (from the workspace), in tab order.
    SessionsChanged(Vec<SessionSummary>),
    /// Find the toolchains in the attached environment (again).
    ScanToolchains,
    /// Download, verify, unpack and register an environment.
    InstallEnvironment(Box<InstallRequest>),
    /// Install an environment the catalogue offers (`Environments::offers`).
    InstallFromCatalogue(EnvId),
    /// Stop an installation in progress (its download is kept, to resume).
    CancelInstall(EnvId),
    /// Delete an installed environment and its registry entry.
    RemoveEnvironment(EnvId),
    /// Install the developer tools (the Linux foundation) in an installed
    /// environment, then scan its toolchains.
    SetUpFoundation(EnvId),
    /// Stop a set-up in progress.
    CancelSetup(EnvId),
    /// Read the device's permissions again (the app is back on screen).
    RefreshPermissions,
    /// Open the system's dialog or page for one permission.
    RequestPermission(pd_ports::PermissionKind),
    /// The first-run permissions are done, whatever was allowed.
    FinishPermissions,
    /// U3: install Ubuntu and the developer tools, item by item (or resume
    /// after a failure).
    StartGuidedSetup,
    /// Stop the guided set-up; what is done stays done.
    CancelGuidedSetup,
    /// "Set up later": leave the first run without the set-up.
    SkipGuidedSetup,
}

/// The ports the controller depends on, supplied by the composition root.
pub struct AppPorts {
    pub executor: Arc<dyn Executor>,
    pub clock: Arc<dyn Clock>,
    pub logs: Arc<dyn LogReader>,
    pub sink: Arc<dyn SnapshotSink<AppSnapshot>>,
    /// Extra self-check probes chosen by the composition root.
    pub probes: Vec<Arc<dyn HealthProbe>>,
    /// Where settings and incident history are kept (encrypted).
    pub store: Arc<dyn KeyValueStore>,
    pub clipboard: Arc<dyn Clipboard>,
    pub exporter: Arc<dyn ReportExporter>,
    /// Version and platform, for reports.
    pub app: AppInfo,
}

impl fmt::Debug for AppPorts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AppPorts")
            .field("app", &self.app)
            .finish_non_exhaustive()
    }
}

/// Writes waiting for the single writer task. Only the newest value of each
/// record is kept, so saves can never land out of order.
#[derive(Default)]
struct PendingWrites {
    settings: Option<Settings>,
    incidents: Option<Vec<Incident>>,
    /// The environment registry, encoded.
    registry: Option<Vec<u8>>,
    /// The Terminal's records (U5), newest value per key.
    terminal: Vec<(&'static str, Vec<u8>)>,
    /// A writer task is running (or queued).
    writing: bool,
    /// Saved data has been read. Nothing is written before that, so a write
    /// cannot replace history that was never loaded.
    restored: bool,
}

impl PendingWrites {
    const fn has_pending(&self) -> bool {
        self.settings.is_some()
            || self.incidents.is_some()
            || self.registry.is_some()
            || !self.terminal.is_empty()
    }
}

struct Shared {
    ports: AppPorts,
    state: Mutex<AppSnapshot>,
    writes: Mutex<PendingWrites>,
    /// The user changed a setting before saved settings were read: their
    /// choice wins over the saved one. Set and read under the state lock.
    touched: AtomicBool,
    /// Where programs run; the Runtime Manager scans it. The default
    /// installed environment, or else the device's own.
    environment: Mutex<Option<Arc<dyn ExecutionEnvironment>>>,
    /// The device's own environment (Stage 8: the fallback when no
    /// installed environment is the default).
    device_environment: Mutex<Option<Arc<dyn ExecutionEnvironment>>>,
    /// Which environment `environment` holds.
    applied_default: Mutex<environments::InUse>,
    /// Told the environment new terminals should open in, when it changes.
    default_listener: Mutex<Option<environments::DefaultListener>>,
    /// Installs environments on this device (none on iOS and the web).
    installer: Mutex<Option<Arc<dyn Installer>>>,
    /// Opens installed environments (proot), where the device can.
    guests: Mutex<Option<Arc<dyn pd_ports::GuestLauncher>>>,
    /// Downloads scripts (U5), where the device can.
    fetcher: Mutex<Option<Arc<dyn pd_ports::TextFetch>>>,
    /// Cancels each installation in progress.
    installs: Mutex<HashMap<EnvId, CancellationToken>>,
    /// Cancels each developer-tool set-up in progress.
    setups: Mutex<HashMap<EnvId, CancellationToken>>,
    /// Permissions and the foreground service (U2).
    device: device::DeviceSlot,
    /// Cancels the guided set-up while it runs (U3).
    guided: Mutex<Option<CancellationToken>>,
}

/// Single entry point for the UI. Cheap to clone (shared state).
#[derive(Clone)]
pub struct AppController {
    shared: Arc<Shared>,
}

impl fmt::Debug for AppController {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AppController")
            .field("state", &*self.shared.lock())
            .finish()
    }
}

fn settings_of(s: &AppSnapshot) -> Settings {
    Settings {
        appearance: s.appearance,
        reduced_motion: s.reduced_motion,
        first_run: s.first_run,
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, AppSnapshot> {
        // State updates are single assignments; a poisoned lock holds valid data.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn writes(&self) -> MutexGuard<'_, PendingWrites> {
        self.writes.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Applies `change` and publishes the new snapshot (outside the lock).
    fn update(&self, change: impl FnOnce(&mut AppSnapshot)) {
        self.update_if(|s| {
            change(s);
            true
        });
    }

    /// Like [`update`](Self::update), but publishes only when `change`
    /// returns `true` (it changed something).
    fn update_if(&self, change: impl FnOnce(&mut AppSnapshot) -> bool) {
        let snapshot = {
            let mut state = self.lock();
            if !change(&mut state) {
                return;
            }
            state.revision += 1;
            state.clone()
        };
        self.publish(snapshot);
    }

    /// Hands a snapshot to the UI, and to the foreground service.
    fn publish(&self, snapshot: AppSnapshot) {
        self.notify_work(&snapshot);
        self.ports.sink.publish(snapshot);
    }

    /// Queues the newest values and starts the writer if it is idle.
    fn save(self: &Arc<Self>, settings: Option<Settings>, incidents: Option<Vec<Incident>>) {
        let start = {
            let mut w = self.writes();
            if settings.is_some() {
                w.settings = settings;
            }
            if incidents.is_some() {
                w.incidents = incidents;
            }
            let start = w.restored && !w.writing && w.has_pending();
            w.writing |= start;
            start
        };
        if start {
            self.spawn_writer();
        }
    }

    /// Queues the registry for saving (same rules as [`Self::save`]).
    fn save_registry(self: &Arc<Self>, encoded: Vec<u8>) {
        let start = {
            let mut w = self.writes();
            w.registry = Some(encoded);
            let start = w.restored && !w.writing;
            w.writing |= start;
            start
        };
        if start {
            self.spawn_writer();
        }
    }

    /// The only task that writes. It drains the newest pending values until
    /// none are left, then stops.
    fn spawn_writer(self: &Arc<Self>) {
        let shared = Arc::clone(self);
        self.ports.executor.spawn(
            "save",
            boxed(async move {
                loop {
                    let (settings, incidents, registry, terminal) = {
                        let mut w = shared.writes();
                        if !w.has_pending() {
                            w.writing = false;
                            return;
                        }
                        (
                            w.settings.take(),
                            w.incidents.take(),
                            w.registry.take(),
                            std::mem::take(&mut w.terminal),
                        )
                    };
                    let store = &shared.ports.store;
                    let mut failure = None;
                    if let Some(s) = settings
                        && let Err(e) = store
                            .put(SETTINGS_NAMESPACE, SETTINGS_KEY, s.encode())
                            .await
                    {
                        failure = Some(e.to_string());
                    }
                    if let Some(h) = incidents
                        && let Err(e) = store
                            .put(INCIDENTS_NAMESPACE, INCIDENTS_KEY, incidents::encode(&h))
                            .await
                    {
                        failure = Some(e.to_string());
                    }
                    if let Some(r) = registry
                        && let Err(e) = store.put(REGISTRY_NAMESPACE, REGISTRY_KEY, r).await
                    {
                        failure = Some(e.to_string());
                    }
                    for (key, value) in terminal {
                        if let Err(e) = store
                            .put(crate::terminal::TERMINAL_NAMESPACE, key, value)
                            .await
                        {
                            failure = Some(e.to_string());
                        }
                    }
                    if let Some(e) = failure {
                        shared.mark_not_saved(e);
                    } else {
                        tracing::debug!(target: "pd::settings", "saved");
                    }
                }
            }),
        );
    }

    /// Storage failed: say so once (in the UI and the log), keep going.
    fn mark_not_saved(&self, reason: String) {
        if matches!(self.lock().settings, SettingsStatus::NotSaved(_)) {
            return;
        }
        tracing::warn!(target: "pd::settings", "settings cannot be saved: {reason}");
        self.update(|s| s.settings = SettingsStatus::NotSaved(reason));
    }
}

impl AppController {
    #[must_use]
    pub fn new(ports: AppPorts) -> Self {
        Self {
            shared: Arc::new(Shared {
                ports,
                state: Mutex::new(AppSnapshot::initial()),
                writes: Mutex::new(PendingWrites::default()),
                touched: AtomicBool::new(false),
                environment: Mutex::new(None),
                device_environment: Mutex::new(None),
                applied_default: Mutex::new(environments::InUse::Nothing),
                default_listener: Mutex::new(None),
                installer: Mutex::new(None),
                guests: Mutex::new(None),
                fetcher: Mutex::new(None),
                setups: Mutex::new(HashMap::new()),
                installs: Mutex::new(HashMap::new()),
                device: Mutex::new(device::Device::default()),
                guided: Mutex::new(None),
            }),
        }
    }

    /// The current state (for the initial render).
    #[must_use]
    pub fn snapshot(&self) -> AppSnapshot {
        self.shared.lock().clone()
    }

    /// The wall clock the application uses (for records made elsewhere in
    /// the app, such as when a terminal session opened).
    #[must_use]
    pub fn clock(&self) -> Arc<dyn Clock> {
        Arc::clone(&self.shared.ports.clock)
    }

    /// Lets the Terminal import scripts from GitHub (U5).
    pub fn attach_fetcher(&self, fetcher: Arc<dyn pd_ports::TextFetch>) {
        *self
            .shared
            .fetcher
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(fetcher);
    }

    /// Whether scripts can be fetched here.
    #[must_use]
    pub fn can_fetch(&self) -> bool {
        self.shared
            .fetcher
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_some()
    }

    /// Fetches a script from a GitHub address on a worker thread; `done`
    /// gets its address's file name and bytes, or a reason.
    pub fn fetch_script(
        &self,
        address: &str,
        done: impl FnOnce(Result<(String, Vec<u8>), String>) + Send + 'static,
    ) {
        let url = match crate::terminal::github_raw_url(address) {
            Ok(u) => u,
            Err(e) => return done(Err(e)),
        };
        let fetcher = self
            .shared
            .fetcher
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let Some(fetcher) = fetcher else {
            return done(Err("Downloading is not available on this device".into()));
        };
        #[cfg(not(target_arch = "wasm32"))]
        {
            let spawned = std::thread::Builder::new()
                .name("pd-fetch-script".into())
                .spawn(move || {
                    tracing::info!(target: "pd::terminal", "fetching a script from {url}");
                    let result = fetcher
                        .fetch_text(&url, crate::terminal::MAX_SCRIPT_BYTES)
                        .map(|bytes| (crate::terminal::script_name(&url), bytes));
                    done(result);
                });
            if let Err(e) = spawned {
                tracing::warn!(target: "pd::terminal", "cannot start the download: {e}");
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = (fetcher, url);
            done(Err("Downloading is not available on this device".into()));
        }
    }

    /// Reads one of the Terminal's records (U5) on a worker; `done` gets
    /// it, or `None` when it was never saved or cannot be read.
    pub fn load_terminal(
        &self,
        key: &'static str,
        done: impl FnOnce(Option<Vec<u8>>) + Send + 'static,
    ) {
        let shared = Arc::clone(&self.shared);
        self.shared.ports.executor.spawn(
            "load-terminal",
            boxed(async move {
                let value = match shared
                    .ports
                    .store
                    .get(crate::terminal::TERMINAL_NAMESPACE, key)
                    .await
                {
                    Ok(v) => v,
                    Err(e) => {
                        tracing::warn!(target: "pd::settings", "terminal {key} cannot be read: {e}");
                        None
                    }
                };
                done(value);
            }),
        );
    }

    /// Saves one of the Terminal's records (U5). Only the newest value of
    /// each record is written; nothing is written before saved settings
    /// were read.
    pub fn save_terminal(&self, key: &'static str, value: Vec<u8>) {
        let start = {
            let mut w = self.shared.writes();
            w.terminal.retain(|(k, _)| *k != key);
            w.terminal.push((key, value));
            let start = w.restored && !w.writing;
            w.writing |= start;
            start
        };
        if start {
            self.shared.spawn_writer();
        }
    }

    /// Gives the app the device's own environment, where programs run
    /// unless an installed environment is the default (Stage 8). The Runtime
    /// Manager scans it when Diagnostics is first opened, or on
    /// [`AppCommand::ScanToolchains`].
    pub fn attach_environment(&self, environment: Arc<dyn ExecutionEnvironment>) {
        *self
            .shared
            .device_environment
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(Arc::clone(&environment));
        let mut applied = self
            .shared
            .applied_default
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        // An installed default, already in use, stays.
        if !matches!(*applied, environments::InUse::Installed(_)) {
            *applied = environments::InUse::Device;
            drop(applied);
            self.use_environment(environment);
        }
    }

    /// Makes `environment` the one the Runtime Manager scans.
    fn use_environment(&self, environment: Arc<dyn ExecutionEnvironment>) {
        let can_run = environment.capabilities().commands;
        *self
            .shared
            .environment
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = can_run.then_some(environment);
        let next = if can_run {
            ToolchainState::NotScanned
        } else {
            ToolchainState::NoEnvironment
        };
        let check = next.clone();
        self.change(|s| s.toolchains != check, |s| s.toolchains = next);
    }

    fn start_toolchain_scan(&self) {
        let env = self
            .shared
            .environment
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let Some(env) = env else {
            return;
        };
        let d = env.describe();
        let label = format!("{}, {}", d.name, d.kind);
        {
            let mut state = self.shared.lock();
            if matches!(state.toolchains, ToolchainState::Scanning { .. }) {
                return; // one at a time
            }
            state.toolchains = ToolchainState::Scanning {
                environment: label.clone(),
            };
        }
        self.shared.update(|_| {});
        let shared = Arc::clone(&self.shared);
        let shutdown = shared.ports.executor.shutdown_token();
        self.shared.ports.executor.spawn(
            "toolchain-scan",
            boxed(async move {
                let started = shared.ports.clock.now();
                let outcome = with_cancellation(toolchains::scan(&*env, &shutdown), &shutdown).await;
                let finished_at = shared.ports.clock.now();
                let next = match outcome {
                    Outcome::Completed(Ok(list)) => {
                        let scan = ToolchainScan {
                            environment: label,
                            kind: d.kind,
                            finished_at,
                            elapsed: Duration::from_millis(finished_at.millis_since(started)),
                            toolchains: list,
                        };
                        tracing::info!(
                            target: "pd::runtime",
                            "toolchains in {}: {} of {} found in {} ms",
                            scan.environment,
                            scan.found(),
                            scan.toolchains.len(),
                            scan.elapsed.as_millis()
                        );
                        ToolchainState::Done(scan)
                    }
                    Outcome::Completed(Err(reason)) => {
                        tracing::warn!(target: "pd::runtime", "toolchain scan in {label} failed: {reason}");
                        ToolchainState::Failed {
                            environment: label,
                            reason,
                        }
                    }
                    Outcome::Cancelled => return,
                };
                shared.update(|s| s.toolchains = next);
            }),
        );
    }

    /// Handles a command. **Never blocks**: work is spawned on the executor
    /// and results arrive later through the snapshot sink.
    pub fn dispatch(&self, command: AppCommand) {
        match command {
            AppCommand::RestoreSettings => self.restore(),
            AppCommand::RunStartupSelfCheck => self.start_self_check(SelfCheckDepth::Startup),
            AppCommand::RunSelfCheck => self.start_self_check(SelfCheckDepth::Full),
            AppCommand::SetThemeFamily(family) => {
                self.change_setting(
                    |s| s.appearance.family != family,
                    |s| s.appearance.family = family,
                );
            }
            AppCommand::SetThemeMode(mode) => {
                self.change_setting(|s| s.appearance.mode != mode, |s| s.appearance.mode = mode);
            }
            AppCommand::SetReducedMotion(on) => {
                self.change_setting(|s| s.reduced_motion != on, |s| s.reduced_motion = on);
            }
            AppCommand::Navigate(route) => {
                self.change(|s| s.route != route, |s| s.route = route);
                // Runtimes shows the toolchains: find them on the first
                // visit.
                let unscanned = matches!(self.shared.lock().toolchains, ToolchainState::NotScanned);
                if route == Route::Runtimes && unscanned {
                    self.start_toolchain_scan();
                }
            }
            AppCommand::CopyReport => self.start_report(ReportAction::Copy),
            AppCommand::CopyLogs(filter) => self.start_copy_logs(filter),
            AppCommand::ExportReport => self.start_report(ReportAction::Export),
            AppCommand::ScanToolchains => self.start_toolchain_scan(),
            AppCommand::InstallEnvironment(request) => self.start_install(*request),
            AppCommand::InstallFromCatalogue(id) => self.install_offer(&id),
            AppCommand::CancelInstall(id) => self.cancel_install(&id),
            AppCommand::SetUpFoundation(id) => self.start_setup(&id),
            AppCommand::CancelSetup(id) => self.cancel_setup(&id),
            AppCommand::RemoveEnvironment(id) => self.start_remove(id),
            AppCommand::SetDefaultEnvironment(id) => self.set_default(id.as_ref()),
            AppCommand::RefreshPermissions => self.refresh_permissions(),
            AppCommand::RequestPermission(kind) => self.request_permission(kind),
            AppCommand::FinishPermissions => self.finish_permissions(),
            AppCommand::StartGuidedSetup => self.start_guided(),
            AppCommand::CancelGuidedSetup => self.cancel_guided(),
            AppCommand::SkipGuidedSetup => self.skip_guided(),
            AppCommand::SessionsChanged(sessions) => {
                let next = sessions.clone();
                self.change(|s| s.sessions != sessions, |s| s.sessions = next);
            }
        }
    }

    /// A settings change: applied and shown at once, saved in the background.
    fn change_setting(
        &self,
        differs: impl FnOnce(&AppSnapshot) -> bool,
        apply: impl FnOnce(&mut AppSnapshot),
    ) {
        let touched = &self.shared.touched;
        if let Some(snapshot) = self.change(differs, |s| {
            apply(s);
            touched.store(true, Ordering::Release);
        }) {
            self.shared.save(Some(settings_of(&snapshot)), None);
        }
    }

    /// Synchronous state change: publishes a snapshot only when `differs`
    /// says the command changes something (no redundant re-renders).
    fn change(
        &self,
        differs: impl FnOnce(&AppSnapshot) -> bool,
        apply: impl FnOnce(&mut AppSnapshot),
    ) -> Option<AppSnapshot> {
        let snapshot = {
            let mut state = self.shared.lock();
            if !differs(&state) {
                return None;
            }
            apply(&mut state);
            state.revision += 1;
            state.clone()
        };
        tracing::debug!(
            target: "pd::app",
            appearance = %snapshot.appearance,
            reduced_motion = snapshot.reduced_motion,
            route = %snapshot.route,
            "ui state changed"
        );
        self.shared.publish(snapshot.clone());
        Some(snapshot)
    }

    /// Reads saved settings and incident history on a worker. A setting the
    /// user changed meanwhile is kept; history recorded meanwhile is added
    /// after the saved history. Only then may anything be written.
    fn restore(&self) {
        {
            let w = self.shared.writes();
            if w.restored {
                return;
            }
        }
        let shared = Arc::clone(&self.shared);
        self.shared.ports.executor.spawn(
            "restore-settings",
            boxed(async move {
                let store = &shared.ports.store;
                let saved = store.get(SETTINGS_NAMESPACE, SETTINGS_KEY).await;
                let history = store.get(INCIDENTS_NAMESPACE, INCIDENTS_KEY).await;
                let registry_read = store.get(REGISTRY_NAMESPACE, REGISTRY_KEY).await;
                let stored_registry = environments::decode_registry(registry_read);
                let failure = saved.as_ref().err().or(history.as_ref().err()).map(ToString::to_string);

                let decoded = saved.ok().flatten().map(|b| Settings::decode(&b));
                if let Some(d) = &decoded {
                    for why in &d.rejected {
                        tracing::warn!(target: "pd::settings", "saved setting ignored: {why}");
                    }
                }
                let stored = history.ok().flatten().map(|b| {
                    let (list, skipped) = incidents::decode(&b);
                    if skipped > 0 {
                        tracing::warn!(target: "pd::settings", "{skipped} damaged incident records skipped");
                    }
                    list
                });

                let mut save_settings = None;
                let mut save_history = None;
                let mut save_registry = None;
                shared.update(|s| {
                    save_registry = environments::merge_registry(&mut s.environments, stored_registry);
                    if shared.touched.load(Ordering::Acquire) {
                        // The user's choice wins and must be saved.
                        save_settings = Some(settings_of(s));
                    } else if let Some(d) = &decoded {
                        s.appearance = d.settings.appearance;
                        s.reduced_motion = d.settings.reduced_motion;
                        s.first_run = d.settings.first_run;
                    }
                    if let Some(stored) = stored {
                        let recorded_since_start = !s.incidents.is_empty();
                        s.incidents = incidents::merge(stored, &s.incidents);
                        if recorded_since_start {
                            save_history = Some(s.incidents.clone());
                        }
                    } else if !s.incidents.is_empty() {
                        save_history = Some(s.incidents.clone());
                    }
                    s.settings = match &failure {
                        None => SettingsStatus::Saved,
                        Some(e) => SettingsStatus::NotSaved(e.clone()),
                    };
                });
                match &failure {
                    None => tracing::info!(
                        target: "pd::settings",
                        "settings restored ({})",
                        if decoded.is_some() { "saved values" } else { "first run: defaults" }
                    ),
                    Some(e) => tracing::warn!(target: "pd::settings", "settings cannot be read: {e}"),
                }
                // Writes may start now. Anything queued meanwhile is newer.
                let start = {
                    let mut w = shared.writes();
                    w.restored = true;
                    if save_settings.is_some() && w.settings.is_none() {
                        w.settings = save_settings;
                    }
                    if save_history.is_some() && w.incidents.is_none() {
                        w.incidents = save_history;
                    }
                    if save_registry.is_some() && w.registry.is_none() {
                        w.registry = save_registry;
                    }
                    let start = !w.writing && w.has_pending();
                    w.writing |= start;
                    start
                };
                if start {
                    shared.spawn_writer();
                }
                // Stage 8: the saved default, if this device can open it.
                let controller = AppController { shared };
                controller.apply_default(false);
                // U2: a first run with nothing to ask moves on.
                controller.refresh_permissions();
                // U3: a set-up interrupted by a restart carries on.
                controller.refresh_guided();
            }),
        );
    }

    /// What the Logs view shows for `filter`: the log ring, grouped and
    /// filtered. Cheap enough to call once a second while it is shown.
    #[must_use]
    pub fn log_view(&self, filter: &crate::LogFilter) -> crate::LogView {
        let logs = &self.shared.ports.logs;
        crate::logs::aggregate(&logs.recent(usize::MAX), logs.total_written(), filter)
    }

    fn start_copy_logs(&self, filter: crate::LogFilter) {
        {
            let mut state = self.shared.lock();
            if matches!(state.report, ReportState::Working(_)) {
                return;
            }
            state.report = ReportState::Working(ReportAction::CopyLogs);
        }
        self.shared.update(|_| {});
        let shared = Arc::clone(&self.shared);
        self.shared.ports.executor.spawn(
            "copy-logs",
            boxed(async move {
                let ports = &shared.ports;
                let (text, n) = crate::logs::to_text(&ports.logs.recent(usize::MAX), &filter);
                let result = if n == 0 {
                    Err("No log records match".to_owned())
                } else {
                    ports.clipboard.copy_text(text).await.map(|()| match n {
                        1 => "1 log record copied".to_owned(),
                        n => format!("{n} log records copied"),
                    })
                };
                if let Err(e) = &result {
                    tracing::info!(target: "pd::report", "logs not copied: {e}");
                }
                shared.update(|s| {
                    s.report = match result {
                        Ok(m) => ReportState::Done(ReportAction::CopyLogs, m),
                        Err(e) => ReportState::Failed(ReportAction::CopyLogs, e),
                    };
                });
            }),
        );
    }

    fn start_report(&self, action: ReportAction) {
        {
            let mut state = self.shared.lock();
            if matches!(state.report, ReportState::Working(_)) {
                return;
            }
            state.report = ReportState::Working(action);
        }
        self.shared.update(|_| {});
        let shared = Arc::clone(&self.shared);
        self.shared.ports.executor.spawn(
            "health-report",
            boxed(async move {
                let ports = &shared.ports;
                let report = HealthReport::build(
                    &shared.lock().clone(),
                    ports.app,
                    &ports.logs.recent(1000),
                    ports.clock.now(),
                );
                let result = match action {
                    ReportAction::Copy => ports
                        .clipboard
                        .copy_text(report.to_text())
                        .await
                        .map(|()| "Report copied to the clipboard".to_owned()),
                    // Started by `start_copy_logs`, never here.
                    ReportAction::CopyLogs => Err("not a report".to_owned()),
                    ReportAction::Export => {
                        let stem = report.file_stem();
                        let files = vec![
                            ExportFile {
                                name: format!("{stem}.txt"),
                                mime: "text/plain;charset=utf-8",
                                bytes: report.to_text().into_bytes(),
                            },
                            ExportFile {
                                name: format!("{stem}.json"),
                                mime: "application/json",
                                bytes: report.to_json().into_bytes(),
                            },
                        ];
                        ports
                            .exporter
                            .export(files)
                            .await
                            .map(|place| format!("Saved {stem}.txt and .json to {place}"))
                    }
                };
                match &result {
                    Ok(m) => tracing::info!(target: "pd::report", "{m}"),
                    Err(e) => tracing::warn!(target: "pd::report", "report {action:?} failed: {e}"),
                }
                shared.update(|s| {
                    s.report = match result {
                        Ok(m) => ReportState::Done(action, m),
                        Err(e) => ReportState::Failed(action, e),
                    };
                });
            }),
        );
    }

    fn start_self_check(&self, depth: SelfCheckDepth) {
        let requested_at = self.shared.ports.clock.now();
        {
            let mut state = self.shared.lock();
            if matches!(state.self_check, SelfCheckState::Running { .. }) {
                return; // already running: the command is idempotent
            }
            state.self_check = SelfCheckState::Running { requested_at };
        }
        self.shared.update(|_| {}); // publish "Running"
        tracing::debug!(target: "pd::app", "self-check requested");

        let shared = Arc::clone(&self.shared);
        let shutdown = shared.ports.executor.shutdown_token();
        self.shared.ports.executor.spawn(
            "self-check",
            boxed(async move {
                let work = async {
                    self_check::run(
                        &*shared.ports.clock,
                        &*shared.ports.logs,
                        &shared.ports.probes,
                        depth,
                        requested_at,
                    )
                    .await
                };
                match with_cancellation(work, &shutdown).await {
                    Outcome::Completed(report) => {
                        let passed = report.all_passed();
                        // One line per check: what Diagnostics shows, for
                        // `adb logcat` and CI device runs. Details are
                        // user-facing text, never secrets (and redacted).
                        for c in &report.checks {
                            let verdict = if c.passed { "PASS" } else { "FAIL" };
                            tracing::info!(target: "pd::self_check", "{}: {verdict} ({})", c.name, c.detail);
                        }
                        let mut history = None;
                        shared.update(|s| {
                            if !passed {
                                incidents::record(&mut s.incidents, &report.checks, report.finished_at);
                                history = Some(s.incidents.clone());
                            }
                            s.self_check = SelfCheckState::Finished(report);
                        });
                        if history.is_some() {
                            shared.save(None, history);
                        }
                        if passed {
                            tracing::info!(target: "pd::app", "self-check passed");
                        } else {
                            tracing::warn!(target: "pd::app", "self-check found problems");
                        }
                    }
                    Outcome::Cancelled => {
                        tracing::debug!(target: "pd::app", "self-check cancelled by shutdown");
                    }
                }
            }),
        );
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicI64, Ordering};
    use std::task::{Context, Poll, Waker};

    use pd_core::Timestamp;
    use pd_ports::{
        BoxFuture, BoxTask, CancellationToken, LogRecord, ProbeCost, ProbeReport, StorageError,
    };

    use super::*;

    /// Executor that only queues tasks; the test decides when they run.
    #[derive(Default)]
    struct QueueExecutor {
        queue: Mutex<Vec<BoxTask>>,
        shutdown: CancellationToken,
    }
    impl Executor for QueueExecutor {
        fn spawn(&self, _name: &'static str, task: BoxTask) {
            self.queue
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(task);
        }
        fn shutdown_token(&self) -> CancellationToken {
            self.shutdown.clone()
        }
    }
    impl QueueExecutor {
        /// Polls every queued task once (the self-check completes in one poll).
        fn run_all(&self) {
            let tasks: Vec<_> = self
                .queue
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .drain(..)
                .collect();
            let mut cx = Context::from_waker(Waker::noop());
            for mut t in tasks {
                assert!(matches!(t.as_mut().poll(&mut cx), Poll::Ready(())));
            }
        }
    }

    struct FixedClock(AtomicI64);
    impl Clock for FixedClock {
        fn now(&self) -> Timestamp {
            Timestamp::from_unix_millis(self.0.fetch_add(5, Ordering::Relaxed))
        }
    }

    /// The log ring: empty unless a test adds records.
    #[derive(Default)]
    struct FakeLogs(Mutex<Vec<LogRecord>>);
    impl LogReader for FakeLogs {
        fn recent(&self, max: usize) -> Vec<LogRecord> {
            let records = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            records[records.len().saturating_sub(max)..].to_vec()
        }
        fn total_written(&self) -> u64 {
            self.0.lock().unwrap_or_else(PoisonError::into_inner).len() as u64
        }
    }

    struct FakeProbe(ProbeCost);
    impl HealthProbe for FakeProbe {
        fn name(&self) -> &'static str {
            match self.0 {
                ProbeCost::Light => "Light probe",
                ProbeCost::Heavy => "Heavy probe",
            }
        }
        fn cost(&self) -> ProbeCost {
            self.0
        }
        fn run(&self) -> BoxFuture<'_, ProbeReport> {
            Box::pin(async {
                ProbeReport {
                    passed: true,
                    detail: "ok".to_owned(),
                }
            })
        }
    }

    /// Panics either when asked for its future or while that future runs:
    /// both must be contained.
    struct PanickingProbe {
        in_future: bool,
    }
    impl HealthProbe for PanickingProbe {
        fn name(&self) -> &'static str {
            if self.in_future {
                "Panicking future"
            } else {
                "Panicking probe"
            }
        }
        #[allow(clippy::panic)]
        fn run(&self) -> BoxFuture<'_, ProbeReport> {
            assert!(self.in_future, "probe bug while creating the future");
            Box::pin(async { panic!("probe bug while running") })
        }
    }

    #[derive(Default)]
    struct RecordingSink(Mutex<Vec<AppSnapshot>>);
    impl SnapshotSink<AppSnapshot> for RecordingSink {
        fn publish(&self, s: AppSnapshot) {
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(s);
        }
    }

    /// In-memory store; `fail` makes every call fail; `puts` counts writes.
    #[derive(Default)]
    struct MemStore {
        data: Mutex<std::collections::HashMap<(String, String), Vec<u8>>>,
        fail: AtomicBool,
        puts: std::sync::atomic::AtomicUsize,
    }
    impl MemStore {
        fn raw(&self, ns: &str, key: &str) -> Option<Vec<u8>> {
            self.data
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get(&(ns.to_owned(), key.to_owned()))
                .cloned()
        }
        fn check(&self) -> Result<(), StorageError> {
            if self.fail.load(Ordering::SeqCst) {
                Err(StorageError::Unavailable("disk on fire".into()))
            } else {
                Ok(())
            }
        }
    }
    impl KeyValueStore for MemStore {
        fn get<'a>(
            &'a self,
            ns: &'a str,
            key: &'a str,
        ) -> BoxFuture<'a, Result<Option<Vec<u8>>, StorageError>> {
            Box::pin(async move {
                self.check()?;
                Ok(self.raw(ns, key))
            })
        }
        fn put<'a>(
            &'a self,
            ns: &'a str,
            key: &'a str,
            value: Vec<u8>,
        ) -> BoxFuture<'a, Result<(), StorageError>> {
            Box::pin(async move {
                self.check()?;
                self.puts.fetch_add(1, Ordering::SeqCst);
                self.data
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .insert((ns.to_owned(), key.to_owned()), value);
                Ok(())
            })
        }
        fn delete<'a>(
            &'a self,
            ns: &'a str,
            key: &'a str,
        ) -> BoxFuture<'a, Result<(), StorageError>> {
            Box::pin(async move {
                self.check()?;
                self.data
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .remove(&(ns.to_owned(), key.to_owned()));
                Ok(())
            })
        }
    }

    #[derive(Default)]
    struct FakeClipboard(Mutex<Option<String>>);
    impl Clipboard for FakeClipboard {
        fn copy_text(&self, text: String) -> BoxFuture<'_, Result<(), String>> {
            *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(text);
            Box::pin(async { Ok(()) })
        }
    }

    #[derive(Default)]
    struct FakeExporter(Mutex<Vec<ExportFile>>);
    impl ReportExporter for FakeExporter {
        fn export(&self, files: Vec<ExportFile>) -> BoxFuture<'_, Result<String, String>> {
            Box::pin(async move {
                self.0
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .extend(files);
                Ok("/tmp/reports".to_owned())
            })
        }
    }

    struct FailingProbe;
    impl HealthProbe for FailingProbe {
        fn name(&self) -> &'static str {
            "Failing probe"
        }
        fn run(&self) -> BoxFuture<'_, ProbeReport> {
            Box::pin(async {
                ProbeReport {
                    passed: false,
                    detail: "broken on purpose".to_owned(),
                }
            })
        }
    }

    struct Rig {
        controller: AppController,
        executor: Arc<QueueExecutor>,
        sink: Arc<RecordingSink>,
        store: Arc<MemStore>,
        clipboard: Arc<FakeClipboard>,
        exporter: Arc<FakeExporter>,
        logs: Arc<FakeLogs>,
    }

    fn rig_with(store: Arc<MemStore>, probes: Vec<Arc<dyn HealthProbe>>) -> Rig {
        let executor = Arc::new(QueueExecutor::default());
        let sink = Arc::new(RecordingSink::default());
        let clipboard = Arc::new(FakeClipboard::default());
        let exporter = Arc::new(FakeExporter::default());
        let logs = Arc::new(FakeLogs::default());
        let controller = AppController::new(AppPorts {
            executor: executor.clone(),
            clock: Arc::new(FixedClock(AtomicI64::new(1_800_000_000_000))),
            logs: logs.clone(),
            sink: sink.clone(),
            probes,
            store: store.clone(),
            clipboard: clipboard.clone(),
            exporter: exporter.clone(),
            app: AppInfo {
                version: "0.0.0-test",
                platform: pd_core::Platform::Linux,
            },
        });
        Rig {
            controller,
            executor,
            sink,
            store,
            clipboard,
            exporter,
            logs,
        }
    }

    fn setup() -> (AppController, Arc<QueueExecutor>, Arc<RecordingSink>) {
        let r = rig_with(
            Arc::default(),
            vec![
                Arc::new(FakeProbe(ProbeCost::Light)),
                Arc::new(FakeProbe(ProbeCost::Heavy)),
            ],
        );
        (r.controller, r.executor, r.sink)
    }

    fn saved_settings(store: &MemStore) -> Option<Settings> {
        store
            .raw(SETTINGS_NAMESPACE, SETTINGS_KEY)
            .map(|b| Settings::decode(&b).settings)
    }

    /// Runs queued tasks until none are left (tasks may queue more).
    fn settle(executor: &QueueExecutor) {
        for _ in 0..10 {
            if executor.queue.lock().map_or(0, |q| q.len()) == 0 {
                return;
            }
            executor.run_all();
        }
        panic!("tasks keep queueing");
    }

    #[test]
    fn saved_settings_are_restored_and_changes_saved() {
        let store = Arc::new(MemStore::default());
        let saved = Settings {
            appearance: pd_theme_model::Appearance::new(
                ThemeFamily::EmeraldForest,
                ThemeMode::Light,
            ),
            reduced_motion: true,
            first_run: crate::FirstRun::Done,
        };
        store
            .data
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                (SETTINGS_NAMESPACE.into(), SETTINGS_KEY.into()),
                saved.encode(),
            );
        let r = rig_with(store, Vec::new());
        assert_eq!(r.controller.snapshot().settings, SettingsStatus::Loading);
        r.controller.dispatch(AppCommand::RestoreSettings);
        settle(&r.executor);
        let s = r.controller.snapshot();
        assert_eq!(settings_of(&s), saved, "cold start shows the saved choice");
        assert_eq!(s.settings, SettingsStatus::Saved);
        assert_eq!(
            r.store.puts.load(Ordering::SeqCst),
            0,
            "restoring writes nothing"
        );

        r.controller
            .dispatch(AppCommand::SetThemeFamily(ThemeFamily::CrimsonRuby));
        settle(&r.executor);
        assert_eq!(
            saved_settings(&r.store).map(|s| s.appearance.family),
            Some(ThemeFamily::CrimsonRuby)
        );
    }

    #[test]
    fn rapid_changes_are_saved_in_order_by_one_writer() {
        let r = rig_with(Arc::default(), Vec::new());
        r.controller.dispatch(AppCommand::RestoreSettings);
        settle(&r.executor);
        // A first run with nothing to ask moves on to the set-up (which
        // cannot run here: no installer).
        assert_eq!(r.controller.snapshot().first_run, crate::FirstRun::SetUp);
        let before = r.store.puts.load(Ordering::SeqCst);
        for family in ThemeFamily::ALL {
            r.controller.dispatch(AppCommand::SetThemeFamily(family));
        }
        r.controller
            .dispatch(AppCommand::SetThemeMode(ThemeMode::Light));
        // Eleven changes, one writer task queued.
        assert_eq!(r.executor.queue.lock().map_or(0, |q| q.len()), 1);
        settle(&r.executor);
        let last = saved_settings(&r.store);
        assert_eq!(
            last.map(|s| s.appearance.family),
            Some(ThemeFamily::BotanicalCitrus)
        );
        assert_eq!(last.map(|s| s.appearance.mode), Some(ThemeMode::Light));
        assert_eq!(
            r.store.puts.load(Ordering::SeqCst) - before,
            1,
            "coalesced into one write"
        );
    }

    #[test]
    fn a_choice_made_before_restore_wins_and_nothing_is_written_early() {
        let store = Arc::new(MemStore::default());
        store
            .data
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                (SETTINGS_NAMESPACE.into(), SETTINGS_KEY.into()),
                Settings::default().encode(),
            );
        let r = rig_with(store, Vec::new());
        r.controller.dispatch(AppCommand::RestoreSettings);
        r.controller
            .dispatch(AppCommand::SetThemeFamily(ThemeFamily::ArcticCyan));
        // Only the restore is queued: no write before saved data is read.
        assert_eq!(r.executor.queue.lock().map_or(0, |q| q.len()), 1);
        settle(&r.executor);
        assert_eq!(
            r.controller.snapshot().appearance.family,
            ThemeFamily::ArcticCyan
        );
        assert_eq!(
            saved_settings(&r.store).map(|s| s.appearance.family),
            Some(ThemeFamily::ArcticCyan)
        );
    }

    #[test]
    fn storage_failure_keeps_the_session_working_and_says_so() {
        let store = Arc::new(MemStore::default());
        store.fail.store(true, Ordering::SeqCst);
        let r = rig_with(store, Vec::new());
        r.controller.dispatch(AppCommand::RestoreSettings);
        settle(&r.executor);
        assert!(
            matches!(r.controller.snapshot().settings, SettingsStatus::NotSaved(ref e) if e.contains("disk on fire"))
        );
        r.controller
            .dispatch(AppCommand::SetThemeMode(ThemeMode::Light));
        settle(&r.executor);
        assert_eq!(r.controller.snapshot().appearance.mode, ThemeMode::Light);
    }

    #[test]
    fn failed_checks_become_incident_history_that_survives_a_restart() {
        let store = Arc::new(MemStore::default());
        let probes = || -> Vec<Arc<dyn HealthProbe>> { vec![Arc::new(FailingProbe)] };
        let r = rig_with(store.clone(), probes());
        // The self-check finishes before saved data is read.
        r.controller.dispatch(AppCommand::RunStartupSelfCheck);
        r.controller.dispatch(AppCommand::RestoreSettings);
        settle(&r.executor);
        r.controller.dispatch(AppCommand::RunSelfCheck);
        settle(&r.executor);
        let names = |c: &AppController| -> Vec<(String, u32)> {
            c.snapshot()
                .incidents
                .iter()
                .map(|i| (i.check.clone(), i.occurrences))
                .collect()
        };
        let first = names(&r.controller);
        // "Failing probe" twice (merged); no log subscriber here, so the
        // log pipeline check honestly fails too.
        assert!(
            first.contains(&("Failing probe".to_owned(), 2)),
            "{first:?}"
        );

        // "Restart": a new controller on the same store.
        let r2 = rig_with(store, Vec::new());
        r2.controller.dispatch(AppCommand::RestoreSettings);
        settle(&r2.executor);
        assert_eq!(names(&r2.controller), first);
    }

    #[test]
    fn report_is_copied_and_exported_sanitised() {
        let r = rig_with(Arc::default(), vec![Arc::new(FailingProbe)]);
        r.controller.dispatch(AppCommand::RunSelfCheck);
        settle(&r.executor);
        r.controller.dispatch(AppCommand::CopyReport);
        r.controller.dispatch(AppCommand::CopyReport); // ignored while working
        assert_eq!(r.executor.queue.lock().map_or(0, |q| q.len()), 1);
        settle(&r.executor);
        let copied = r
            .clipboard
            .0
            .lock()
            .ok()
            .and_then(|c| c.clone())
            .unwrap_or_default();
        assert!(
            copied.contains("CURRENT HEALTH") && copied.contains("INCIDENT HISTORY"),
            "{copied}"
        );
        assert!(
            copied.contains("FAIL  Failing probe: broken on purpose"),
            "{copied}"
        );
        assert!(matches!(
            r.controller.snapshot().report,
            ReportState::Done(ReportAction::Copy, _)
        ));

        r.controller.dispatch(AppCommand::ExportReport);
        settle(&r.executor);
        let files = r.exporter.0.lock().map(|f| f.clone()).unwrap_or_default();
        let names: Vec<&str> = files.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names.len(), 2, "{names:?}");
        assert!(
            names[0].to_ascii_lowercase().ends_with(".txt")
                && names[1].to_ascii_lowercase().ends_with(".json"),
            "{names:?}"
        );
        match r.controller.snapshot().report {
            ReportState::Done(ReportAction::Export, m) => {
                assert!(m.contains("/tmp/reports"), "{m}");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn dispatch_returns_before_any_work_runs() {
        let (controller, executor, sink) = setup();
        controller.dispatch(AppCommand::RunSelfCheck);
        // Nothing ran yet, but the UI already knows the check is running.
        assert!(matches!(
            controller.snapshot().self_check,
            SelfCheckState::Running { .. }
        ));
        assert_eq!(sink.0.lock().map_or(0, |v| v.len()), 1);
        assert_eq!(executor.queue.lock().map_or(0, |q| q.len()), 1);
    }

    #[test]
    fn worker_publishes_finished_report_with_honest_results() {
        let (controller, executor, sink) = setup();
        controller.dispatch(AppCommand::RunSelfCheck);
        executor.run_all();
        let SelfCheckState::Finished(report) = controller.snapshot().self_check else {
            panic!("self-check did not finish");
        };
        let by_name = |n: &str| report.checks.iter().find(|c| c.name == n).map(|c| c.passed);
        assert_eq!(by_name("Background executor"), Some(true));
        assert_eq!(by_name("Secret redaction"), Some(true));
        assert_eq!(by_name("System clock"), Some(true));
        // No subscriber in this test, so the log check must honestly fail.
        assert_eq!(by_name("Log pipeline"), Some(false));
        assert!(!report.all_passed());
        let revisions: Vec<u64> = sink
            .0
            .lock()
            .map(|v| v.iter().map(|s| s.revision).collect())
            .unwrap_or_default();
        assert_eq!(
            revisions,
            vec![1, 2],
            "revisions must increase by one per publish"
        );
    }

    #[test]
    fn repeated_dispatch_while_running_is_ignored() {
        let (controller, executor, sink) = setup();
        controller.dispatch(AppCommand::RunSelfCheck);
        controller.dispatch(AppCommand::RunSelfCheck);
        assert_eq!(executor.queue.lock().map_or(0, |q| q.len()), 1);
        assert_eq!(sink.0.lock().map_or(0, |v| v.len()), 1);
    }

    #[test]
    fn appearance_commands_publish_only_real_changes() {
        let (controller, executor, sink) = setup();
        let published = || sink.0.lock().map_or(0, |v| v.len());
        let initial = controller.snapshot().appearance;
        assert_eq!(initial.to_string(), "Pure Violet · Dark");

        controller.dispatch(AppCommand::SetThemeFamily(ThemeFamily::ArcticCyan));
        controller.dispatch(AppCommand::SetThemeMode(ThemeMode::Light));
        controller.dispatch(AppCommand::SetReducedMotion(true));
        assert_eq!(published(), 3);
        // Repeating the same values changes nothing and publishes nothing.
        controller.dispatch(AppCommand::SetThemeFamily(ThemeFamily::ArcticCyan));
        controller.dispatch(AppCommand::SetThemeMode(ThemeMode::Light));
        controller.dispatch(AppCommand::SetReducedMotion(true));
        assert_eq!(published(), 3);

        let s = controller.snapshot();
        assert_eq!(s.appearance.to_string(), "Arctic Cyan · Light");
        assert!(s.reduced_motion);
        assert_eq!(s.revision, 3);
        // Settings are synchronous: nothing was queued on the executor.
        assert_eq!(executor.queue.lock().map_or(1, |q| q.len()), 0);
    }

    #[test]
    fn startup_runs_light_probes_full_runs_all_and_panics_are_contained() {
        let names = |controller: &AppController| -> Vec<&'static str> {
            match controller.snapshot().self_check {
                SelfCheckState::Finished(r) => r.checks.iter().map(|c| c.name).collect(),
                _ => Vec::new(),
            }
        };
        let (controller, executor, _sink) = setup();
        controller.dispatch(AppCommand::RunStartupSelfCheck);
        executor.run_all();
        let startup = names(&controller);
        assert!(startup.contains(&"Light probe"));
        assert!(!startup.contains(&"Heavy probe"));
        controller.dispatch(AppCommand::RunSelfCheck);
        executor.run_all();
        let full = names(&controller);
        assert!(full.contains(&"Light probe") && full.contains(&"Heavy probe"));

        let Rig {
            controller,
            executor,
            ..
        } = rig_with(
            Arc::default(),
            vec![
                Arc::new(PanickingProbe { in_future: false }),
                Arc::new(PanickingProbe { in_future: true }),
                Arc::new(FakeProbe(ProbeCost::Light)),
            ],
        );
        controller.dispatch(AppCommand::RunStartupSelfCheck);
        executor.run_all();
        let SelfCheckState::Finished(report) = controller.snapshot().self_check else {
            panic!("a panicking probe stopped the self-check");
        };
        for name in ["Panicking probe", "Panicking future"] {
            let crashed = report.checks.iter().find(|c| c.name == name);
            assert_eq!(
                crashed.map(|c| (c.passed, c.detail.as_str())),
                Some((false, "the probe crashed")),
                "{name}"
            );
        }
        // Probes after the crashed ones still ran.
        assert!(
            report
                .checks
                .iter()
                .any(|c| c.name == "Light probe" && c.passed)
        );
    }

    #[test]
    fn navigation_is_one_value_and_keeps_other_state() {
        let (controller, executor, sink) = setup();
        let published = || sink.0.lock().map_or(0, |v| v.len());
        controller.dispatch(AppCommand::RunSelfCheck);
        controller.dispatch(AppCommand::SetThemeFamily(ThemeFamily::EmeraldForest));
        let before = published();
        for route in Route::ALL.into_iter().rev() {
            controller.dispatch(AppCommand::Navigate(route));
        }
        // From About back to Home: every page is a real change.
        let pages = Route::ALL.len();
        assert_eq!(published(), before + pages);
        // Already on Home: nothing to publish.
        controller.dispatch(AppCommand::Navigate(Route::Home));
        assert_eq!(published(), before + pages);
        controller.dispatch(AppCommand::Navigate(Route::Diagnostics));
        executor.run_all();
        let s = controller.snapshot();
        assert_eq!(s.route, Route::Diagnostics);
        assert_eq!(s.appearance.family, ThemeFamily::EmeraldForest);
        assert!(matches!(s.self_check, SelfCheckState::Finished(_)));
    }

    #[test]
    fn theme_change_while_self_check_runs_keeps_both() {
        let (controller, executor, _sink) = setup();
        controller.dispatch(AppCommand::RunSelfCheck);
        controller.dispatch(AppCommand::SetThemeFamily(ThemeFamily::CrimsonRuby));
        executor.run_all();
        let s = controller.snapshot();
        assert!(matches!(s.self_check, SelfCheckState::Finished(_)));
        assert_eq!(s.appearance.family, ThemeFamily::CrimsonRuby);
    }

    #[test]
    fn shutdown_cancels_pending_work_without_publishing() {
        let (controller, executor, sink) = setup();
        controller.dispatch(AppCommand::RunSelfCheck);
        executor.shutdown.cancel();
        executor.run_all();
        assert!(matches!(
            controller.snapshot().self_check,
            SelfCheckState::Running { .. }
        ));
        assert_eq!(sink.0.lock().map_or(0, |v| v.len()), 1);
    }

    /// Has Git and nothing else.
    struct GitOnly {
        commands: bool,
        runs: std::sync::atomic::AtomicUsize,
    }
    impl ExecutionEnvironment for GitOnly {
        fn describe(&self) -> pd_session::EnvironmentRef {
            pd_session::EnvironmentRef {
                key: "local".into(),
                kind: pd_session::EnvironmentKind::Local,
                name: "sh".into(),
            }
        }
        fn capabilities(&self) -> pd_ports::Capabilities {
            pd_ports::Capabilities {
                terminals: true,
                commands: self.commands,
            }
        }
        fn open_terminal(
            &self,
            _: pd_ports::SpawnRequest,
            _: Arc<dyn pd_ports::PtyOutput>,
        ) -> Result<Box<dyn pd_ports::PtySession>, pd_ports::PtyError> {
            Err(pd_ports::PtyError::Unsupported("test".into()))
        }
        fn run(
            &self,
            spec: pd_ports::CommandSpec,
            _: CancellationToken,
        ) -> BoxFuture<'static, Result<pd_ports::CommandOutput, pd_ports::ExecError>> {
            self.runs.fetch_add(1, Ordering::SeqCst);
            let answer = if spec.program == "git" {
                Ok(pd_ports::CommandOutput {
                    code: Some(0),
                    stdout: b"git version 2.43.0".to_vec(),
                    stderr: Vec::new(),
                    truncated: false,
                    elapsed: Duration::ZERO,
                })
            } else {
                Err(pd_ports::ExecError::Spawn("not found".into()))
            };
            Box::pin(std::future::ready(answer))
        }
    }

    #[test]
    fn toolchains_are_scanned_on_the_first_visit_to_diagnostics() {
        let (controller, executor, _) = setup();
        assert_eq!(
            controller.snapshot().toolchains,
            ToolchainState::NoEnvironment
        );
        let env = Arc::new(GitOnly {
            commands: true,
            runs: std::sync::atomic::AtomicUsize::new(0),
        });
        controller.attach_environment(env.clone());
        assert_eq!(controller.snapshot().toolchains, ToolchainState::NotScanned);

        controller.dispatch(AppCommand::Navigate(Route::Runtimes));
        assert_eq!(
            controller.snapshot().toolchains,
            ToolchainState::Scanning {
                environment: "sh, this device".into()
            }
        );
        // A second request while scanning is ignored.
        controller.dispatch(AppCommand::ScanToolchains);
        executor.run_all();
        let ToolchainState::Done(scan) = controller.snapshot().toolchains else {
            panic!("{:?}", controller.snapshot().toolchains)
        };
        assert_eq!(scan.found(), 1);
        assert_eq!(scan.toolchains.len(), pd_toolchain::CATALOGUE.len());
        let probes: usize = pd_toolchain::CATALOGUE.iter().map(|t| t.probes.len()).sum();
        assert_eq!(env.runs.load(Ordering::SeqCst), probes, "one scan only");

        // Visiting again does not rescan; asking does.
        controller.dispatch(AppCommand::Navigate(Route::Home));
        controller.dispatch(AppCommand::Navigate(Route::Runtimes));
        assert!(matches!(
            controller.snapshot().toolchains,
            ToolchainState::Done(_)
        ));
        controller.dispatch(AppCommand::ScanToolchains);
        executor.run_all();
        assert_eq!(env.runs.load(Ordering::SeqCst), 2 * probes);
    }

    #[test]
    fn an_environment_without_commands_is_not_scanned() {
        let (controller, _, _) = setup();
        controller.attach_environment(Arc::new(GitOnly {
            commands: false,
            runs: std::sync::atomic::AtomicUsize::new(0),
        }));
        controller.dispatch(AppCommand::Navigate(Route::Runtimes));
        assert_eq!(
            controller.snapshot().toolchains,
            ToolchainState::NoEnvironment
        );
    }

    // ── environments ────────────────────────────────────────────────────

    /// Answers each install from a table; records what it was given.
    #[derive(Default)]
    struct FakeInstaller {
        fail: Mutex<Option<pd_ports::InstallError>>,
        tokens: Mutex<Vec<CancellationToken>>,
        removed: Mutex<Vec<EnvId>>,
    }
    impl Installer for FakeInstaller {
        fn install(
            &self,
            request: InstallRequest,
            progress: pd_ports::ProgressSink,
            cancel: CancellationToken,
        ) -> BoxFuture<'static, Result<pd_ports::Installed, pd_ports::InstallError>> {
            self.tokens
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(cancel.clone());
            let fail = self
                .fail
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take();
            Box::pin(async move {
                if cancel.is_cancelled() {
                    progress(&pd_install::Phase::Cancelled {
                        step: pd_install::Step::Download,
                    });
                    return Err(pd_ports::InstallError::Cancelled {
                        step: pd_install::Step::Download,
                    });
                }
                if let Some(e) = fail {
                    return Err(e);
                }
                progress(&pd_install::Phase::Installed);
                Ok(pd_ports::Installed {
                    path: format!("/data/envs/{}", request.id),
                    download_bytes: 10,
                    unpacked_bytes: 30,
                    entries: 3,
                    skipped: 0,
                })
            })
        }
        fn remove(&self, id: EnvId) -> BoxFuture<'static, Result<(), pd_ports::InstallError>> {
            self.removed
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(id);
            Box::pin(async { Ok(()) })
        }
    }

    fn install_request(id: &str) -> InstallRequest {
        InstallRequest {
            id: EnvId::new(id).unwrap_or_else(|e| panic!("{e}")),
            name: format!("Env {id}"),
            version: "1.0".into(),
            artifact: pd_install::Artifact {
                url: format!("https://example.com/{id}.tar.gz"),
                sha256: pd_install::Sha256::from_bytes([1; 32]),
                size: Some(10),
                format: pd_install::ArchiveFormat::TarGz,
                strip_components: 0,
            },
            limits: pd_install::Limits::default(),
            files: Vec::new(),
        }
    }

    fn stored_registry(store: &MemStore) -> Option<pd_install::EnvRegistry> {
        store.raw(REGISTRY_NAMESPACE, REGISTRY_KEY).map(|b| {
            pd_install::EnvRegistry::decode(&b)
                .unwrap_or_else(|e| panic!("{e}"))
                .0
        })
    }

    fn ids(r: &Rig) -> Vec<String> {
        r.controller
            .snapshot()
            .environments
            .installed
            .iter()
            .map(|e| e.id.to_string())
            .collect()
    }

    #[test]
    fn an_install_is_recorded_and_saved() {
        let r = rig_with(Arc::default(), Vec::new());
        assert!(!r.controller.snapshot().environments.available);
        let installer = Arc::new(FakeInstaller::default());
        r.controller.attach_installer(installer.clone());
        r.controller.dispatch(AppCommand::RestoreSettings);
        settle(&r.executor);
        let envs = r.controller.snapshot().environments;
        assert!(envs.available && envs.loaded && envs.installed.is_empty());

        r.controller
            .dispatch(AppCommand::InstallEnvironment(Box::new(install_request(
                "ubuntu",
            ))));
        // A job appears at once.
        assert_eq!(
            r.controller.snapshot().environments.jobs[0].phase,
            pd_install::Phase::Queued
        );
        settle(&r.executor);
        let envs = r.controller.snapshot().environments;
        assert_eq!(envs.jobs[0].phase, pd_install::Phase::Installed);
        let rec = &envs.installed[0];
        assert_eq!(rec.path, "/data/envs/ubuntu");
        assert_eq!(
            rec.installed_at,
            Timestamp::from_unix_millis(1_800_000_000_000)
        );
        let saved = stored_registry(&r.store).unwrap_or_else(|| panic!("not saved"));
        assert_eq!(saved.iter().cloned().collect::<Vec<_>>(), envs.installed);

        // Removing deletes it and saves the empty registry.
        r.controller
            .dispatch(AppCommand::RemoveEnvironment(rec.id.clone()));
        settle(&r.executor);
        assert!(ids(&r).is_empty());
        assert!(r.controller.snapshot().environments.jobs.is_empty());
        assert_eq!(installer.removed.lock().map_or(0, |v| v.len()), 1);
        assert_eq!(stored_registry(&r.store).map(|x| x.len()), Some(0));
    }

    #[test]
    fn an_install_finished_before_the_registry_is_read_is_merged() {
        let store = Arc::new(MemStore::default());
        let mut old = pd_install::EnvRegistry::new();
        old.upsert(pd_install::EnvRecord {
            id: EnvId::new("alpine").unwrap_or_else(|e| panic!("{e}")),
            name: "Alpine".into(),
            version: "3".into(),
            path: "/x".into(),
            url: "https://x/y".into(),
            sha256: pd_install::Sha256::from_bytes([2; 32]),
            download_bytes: 1,
            unpacked_bytes: 2,
            installed_at: Timestamp::EPOCH,
            tools_at: None,
        });
        store
            .data
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                (REGISTRY_NAMESPACE.into(), REGISTRY_KEY.into()),
                old.encode(),
            );
        let r = rig_with(store, Vec::new());
        r.controller
            .attach_installer(Arc::new(FakeInstaller::default()));
        r.controller
            .dispatch(AppCommand::InstallEnvironment(Box::new(install_request(
                "ubuntu",
            ))));
        settle(&r.executor);
        // Not written over the unread registry.
        assert_eq!(r.store.puts.load(Ordering::SeqCst), 0);
        assert_eq!(ids(&r), ["ubuntu"]);
        // Removing now would come back with the registry: refused.
        r.controller.dispatch(AppCommand::RemoveEnvironment(
            EnvId::new("ubuntu").unwrap_or_else(|e| panic!("{e}")),
        ));
        settle(&r.executor);
        assert_eq!(ids(&r), ["ubuntu"]);

        r.controller.dispatch(AppCommand::RestoreSettings);
        settle(&r.executor);
        assert_eq!(ids(&r), ["alpine", "ubuntu"]);
        let saved = stored_registry(&r.store).unwrap_or_else(|| panic!("not saved"));
        assert_eq!(saved.len(), 2);
    }

    #[test]
    fn an_unreadable_registry_is_never_overwritten() {
        let store = Arc::new(MemStore::default());
        let newer = b"pocketdev-env-registry 99\nfuture stuff\n".to_vec();
        store
            .data
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                (REGISTRY_NAMESPACE.into(), REGISTRY_KEY.into()),
                newer.clone(),
            );
        let r = rig_with(store, Vec::new());
        r.controller
            .attach_installer(Arc::new(FakeInstaller::default()));
        r.controller.dispatch(AppCommand::RestoreSettings);
        settle(&r.executor);
        let envs = r.controller.snapshot().environments;
        assert!(!envs.loaded);
        assert!(envs.error.is_some_and(|e| e.contains("newer version")));
        r.controller
            .dispatch(AppCommand::InstallEnvironment(Box::new(install_request(
                "ubuntu",
            ))));
        settle(&r.executor);
        assert_eq!(ids(&r), ["ubuntu"], "installed all the same");
        assert_eq!(r.store.raw(REGISTRY_NAMESPACE, REGISTRY_KEY), Some(newer));
    }

    #[test]
    fn failed_and_cancelled_installs_are_shown_not_recorded() {
        let r = rig_with(Arc::default(), Vec::new());
        let installer = Arc::new(FakeInstaller::default());
        r.controller.attach_installer(installer.clone());
        r.controller.dispatch(AppCommand::RestoreSettings);
        settle(&r.executor);

        *installer
            .fail
            .lock()
            .unwrap_or_else(PoisonError::into_inner) =
            Some(pd_ports::InstallError::Unsupported("no disk".into()));
        r.controller
            .dispatch(AppCommand::InstallEnvironment(Box::new(install_request(
                "a",
            ))));
        settle(&r.executor);
        let job = &r.controller.snapshot().environments.jobs[0];
        assert!(
            matches!(&job.phase, pd_install::Phase::Failed { reason, .. } if reason.contains("no disk")),
            "{job:?}"
        );

        // Cancelled before it ran; a second request meanwhile is ignored.
        r.controller
            .dispatch(AppCommand::InstallEnvironment(Box::new(install_request(
                "b",
            ))));
        r.controller
            .dispatch(AppCommand::InstallEnvironment(Box::new(install_request(
                "b",
            ))));
        r.controller.dispatch(AppCommand::CancelInstall(
            EnvId::new("b").unwrap_or_else(|e| panic!("{e}")),
        ));
        settle(&r.executor);
        assert_eq!(
            installer.tokens.lock().map_or(0, |t| t.len()),
            2,
            "a, then b once"
        );
        let envs = r.controller.snapshot().environments;
        assert_eq!(
            envs.jobs
                .iter()
                .map(|j| j.phase.clone())
                .collect::<Vec<_>>()[1],
            pd_install::Phase::Cancelled {
                step: pd_install::Step::Download
            }
        );
        assert!(envs.installed.is_empty());
        assert_eq!(stored_registry(&r.store), None);
        // Finished: the same id may be installed again.
        r.controller
            .dispatch(AppCommand::InstallEnvironment(Box::new(install_request(
                "b",
            ))));
        settle(&r.executor);
        assert_eq!(ids(&r), ["b"]);
    }

    struct FakeGuests(Mutex<Vec<String>>);
    impl pd_ports::GuestLauncher for FakeGuests {
        fn open(
            &self,
            record: &pd_install::EnvRecord,
        ) -> Result<Arc<dyn ExecutionEnvironment>, String> {
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(record.path.clone());
            if record.id.as_str() == "broken" {
                return Err("not a root file system".into());
            }
            Ok(Arc::new(GitOnly {
                commands: true,
                runs: std::sync::atomic::AtomicUsize::new(0),
            }))
        }
    }

    #[test]
    fn installed_environments_open_only_where_a_launcher_is_attached() {
        let r = rig_with(Arc::default(), Vec::new());
        r.controller
            .attach_installer(Arc::new(FakeInstaller::default()));
        r.controller.dispatch(AppCommand::RestoreSettings);
        settle(&r.executor);
        for id in ["ubuntu", "broken"] {
            r.controller
                .dispatch(AppCommand::InstallEnvironment(Box::new(install_request(
                    id,
                ))));
            settle(&r.executor);
        }
        let ubuntu = EnvId::new("ubuntu").unwrap_or_else(|e| panic!("{e}"));
        assert!(!r.controller.snapshot().environments.can_open);
        assert!(r.controller.open_guest(&ubuntu).is_err(), "no launcher yet");

        let guests = Arc::new(FakeGuests(Mutex::default()));
        r.controller.attach_guests(guests.clone());
        assert!(r.controller.snapshot().environments.can_open);
        assert!(r.controller.open_guest(&ubuntu).is_ok());
        let broken = EnvId::new("broken").unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            r.controller.open_guest(&broken).err().as_deref(),
            Some("not a root file system")
        );
        let missing = EnvId::new("missing").unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            r.controller.open_guest(&missing).err().as_deref(),
            Some("missing is not installed")
        );
        // The launcher got the installed path.
        assert_eq!(
            *guests.0.lock().unwrap_or_else(PoisonError::into_inner),
            ["/data/envs/ubuntu", "/data/envs/broken"]
        );
    }

    #[test]
    fn the_catalogue_is_offered_once_environments_can_run() {
        let r = rig_with(returning_store(), Vec::new());
        r.controller
            .attach_installer(Arc::new(FakeInstaller::default()));
        r.controller.dispatch(AppCommand::RestoreSettings);
        settle(&r.executor);
        let ubuntu = EnvId::new(pd_install::UBUNTU_ID).unwrap_or_else(|e| panic!("{e}"));
        // Without a launcher nothing is offered, and nothing is installed.
        assert!(r.controller.snapshot().environments.offers.is_empty());
        r.controller
            .dispatch(AppCommand::InstallFromCatalogue(ubuntu.clone()));
        settle(&r.executor);
        assert!(r.controller.snapshot().environments.jobs.is_empty());

        r.controller
            .attach_guests(Arc::new(FakeGuests(Mutex::default())));
        let offers = r.controller.snapshot().environments.offers;
        if pd_install::Arch::this_device().is_none() {
            assert!(offers.is_empty());
            return;
        }
        assert_eq!(offers.len(), 1);
        assert_eq!(offers[0].id, ubuntu);
        assert_eq!(offers[0].name, "Ubuntu 24.04 LTS");
        assert!(offers[0].download_bytes.is_some());
        // Something not in the catalogue is refused.
        let other = EnvId::new("other").unwrap_or_else(|e| panic!("{e}"));
        r.controller
            .dispatch(AppCommand::InstallFromCatalogue(other));
        settle(&r.executor);
        assert!(r.controller.snapshot().environments.jobs.is_empty());

        r.controller
            .dispatch(AppCommand::InstallFromCatalogue(ubuntu.clone()));
        settle(&r.executor);
        let envs = r.controller.snapshot().environments;
        assert_eq!(envs.installed.len(), 1);
        assert_eq!(envs.installed[0].id, ubuntu);
        assert_eq!(envs.installed[0].version, "24.04.5");
        assert!(
            envs.installed[0]
                .url
                .starts_with("https://cdimage.ubuntu.com/")
        );
    }

    // ── developer tools (Stage 6) ───────────────────────────────────────

    /// A guest where `sh -c` scripts are recorded and succeed, unless they
    /// contain `fail`; a script containing `wait` runs until cancelled.
    /// `git` answers, so a scan finds it.
    #[derive(Default)]
    struct AptGuest {
        scripts: Mutex<Vec<String>>,
        fail: Mutex<Option<String>>,
        wait: AtomicBool,
    }
    impl ExecutionEnvironment for AptGuest {
        fn describe(&self) -> pd_session::EnvironmentRef {
            pd_session::EnvironmentRef {
                key: "proot:ubuntu".into(),
                kind: pd_session::EnvironmentKind::Proot,
                name: "Ubuntu".into(),
            }
        }
        fn capabilities(&self) -> pd_ports::Capabilities {
            pd_ports::Capabilities {
                terminals: true,
                commands: true,
            }
        }
        fn open_terminal(
            &self,
            _: pd_ports::SpawnRequest,
            _: Arc<dyn pd_ports::PtyOutput>,
        ) -> Result<Box<dyn pd_ports::PtySession>, pd_ports::PtyError> {
            Err(pd_ports::PtyError::Unsupported("test".into()))
        }
        fn run(
            &self,
            spec: pd_ports::CommandSpec,
            cancel: CancellationToken,
        ) -> BoxFuture<'static, Result<pd_ports::CommandOutput, pd_ports::ExecError>> {
            let ok = |stdout: &[u8], code| pd_ports::CommandOutput {
                code: Some(code),
                stdout: stdout.to_vec(),
                stderr: if code == 0 {
                    Vec::new()
                } else {
                    b"E: no network".to_vec()
                },
                truncated: false,
                elapsed: Duration::ZERO,
            };
            if spec.program == "git" {
                return Box::pin(std::future::ready(Ok(ok(b"git version 2.43.0", 0))));
            }
            if spec.program != "sh" {
                return Box::pin(std::future::ready(Err(pd_ports::ExecError::Spawn(
                    "not found".into(),
                ))));
            }
            let script = spec.args.get(1).cloned().unwrap_or_default();
            self.scripts
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(script.clone());
            let fail = self
                .fail
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .as_ref()
                .is_some_and(|f| script.contains(f.as_str()));
            if self.wait.load(Ordering::SeqCst) {
                return Box::pin(async move {
                    cancel.cancelled().await;
                    Err(pd_ports::ExecError::Cancelled)
                });
            }
            Box::pin(std::future::ready(Ok(ok(b"", if fail { 100 } else { 0 }))))
        }
    }

    struct AptGuests(Arc<AptGuest>);
    impl pd_ports::GuestLauncher for AptGuests {
        fn open(&self, _: &pd_install::EnvRecord) -> Result<Arc<dyn ExecutionEnvironment>, String> {
            Ok(Arc::clone(&self.0) as Arc<dyn ExecutionEnvironment>)
        }
    }

    /// A store from an earlier run whose first run is over, so the
    /// guided set-up does not start by itself.
    fn returning_store() -> Arc<MemStore> {
        let store = Arc::new(MemStore::default());
        store
            .data
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                (SETTINGS_NAMESPACE.to_owned(), SETTINGS_KEY.to_owned()),
                b"firstrun=done\n".to_vec(),
            );
        store
    }

    fn rig_with_ubuntu() -> (Rig, Arc<AptGuest>, EnvId) {
        let r = rig_with(returning_store(), Vec::new());
        r.controller
            .attach_installer(Arc::new(FakeInstaller::default()));
        r.controller.dispatch(AppCommand::RestoreSettings);
        settle(&r.executor);
        r.controller
            .dispatch(AppCommand::InstallEnvironment(Box::new(install_request(
                "ubuntu",
            ))));
        settle(&r.executor);
        let guest = Arc::new(AptGuest::default());
        r.controller
            .attach_guests(Arc::new(AptGuests(Arc::clone(&guest))));
        let id = EnvId::new("ubuntu").unwrap_or_else(|e| panic!("{e}"));
        (r, guest, id)
    }

    fn setup_state(r: &Rig, id: &EnvId) -> Option<crate::SetupState> {
        r.controller
            .snapshot()
            .environments
            .setups
            .into_iter()
            .find(|j| &j.id == id)
            .map(|j| j.state)
    }

    /// Names of the environments the default listener was given, in order.
    fn listen(r: &Rig) -> Arc<Mutex<Vec<String>>> {
        let heard = Arc::new(Mutex::new(Vec::new()));
        let h = Arc::clone(&heard);
        r.controller.on_default_environment(move |env| {
            h.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(env.describe().name);
        });
        heard
    }

    fn heard(h: &Arc<Mutex<Vec<String>>>) -> Vec<String> {
        h.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn device() -> Arc<GitOnly> {
        Arc::new(GitOnly {
            commands: true,
            runs: std::sync::atomic::AtomicUsize::new(0),
        })
    }

    #[test]
    fn the_first_set_up_makes_the_default_and_it_survives_a_restart() {
        let (r, _guest, id) = rig_with_ubuntu();
        r.controller.attach_environment(device());
        let h = listen(&r);
        assert_eq!(heard(&h), ["sh"], "told the current one at once");
        r.controller
            .dispatch(AppCommand::SetUpFoundation(id.clone()));
        settle(&r.executor);
        let envs = r.controller.snapshot().environments;
        assert_eq!(envs.default_env.as_ref(), Some(&id));
        // The test clock moves 5 ms on every read.
        assert!(
            envs.installed[0]
                .tools_at
                .is_some_and(|t| t.as_unix_millis() >= 1_800_000_000_000)
        );
        assert_eq!(heard(&h), ["sh", "Ubuntu"], "new terminals open in Ubuntu");

        // A restart: the saved default is put back in use once this device
        // can open it, and the device's own stays until then.
        let again = rig_with(Arc::clone(&r.store), Vec::new());
        again.controller.attach_environment(device());
        let h2 = listen(&again);
        again.controller.dispatch(AppCommand::RestoreSettings);
        settle(&again.executor);
        let envs = again.controller.snapshot().environments;
        assert_eq!(envs.default_env.as_ref(), Some(&id));
        assert!(
            envs.installed[0].tools_at.is_some(),
            "the set-up is remembered"
        );
        assert_eq!(heard(&h2), ["sh"]);
        again
            .controller
            .attach_guests(Arc::new(AptGuests(Arc::new(AptGuest::default()))));
        assert_eq!(heard(&h2), ["sh", "Ubuntu"]);
        assert_eq!(
            again.controller.snapshot().toolchains,
            ToolchainState::NotScanned
        );
    }

    #[test]
    fn the_default_can_be_changed_and_removing_it_falls_back_to_the_device() {
        let (r, _guest, id) = rig_with_ubuntu();
        r.controller.attach_environment(device());
        let h = listen(&r);
        r.controller
            .dispatch(AppCommand::SetDefaultEnvironment(Some(id.clone())));
        settle(&r.executor);
        assert_eq!(heard(&h), ["sh", "Ubuntu"]);
        // Choosing it scans its toolchains at once.
        match r.controller.snapshot().toolchains {
            ToolchainState::Done(scan) => assert_eq!(scan.environment, "Ubuntu, Linux (PRoot)"),
            other => panic!("{other:?}"),
        }
        // Something not installed is refused.
        let missing = EnvId::new("missing").unwrap_or_else(|e| panic!("{e}"));
        r.controller
            .dispatch(AppCommand::SetDefaultEnvironment(Some(missing)));
        assert_eq!(
            r.controller.snapshot().environments.default_env.as_ref(),
            Some(&id)
        );

        r.controller
            .dispatch(AppCommand::SetDefaultEnvironment(None));
        settle(&r.executor);
        assert_eq!(r.controller.snapshot().environments.default_env, None);
        assert_eq!(heard(&h), ["sh", "Ubuntu", "sh"]);

        r.controller
            .dispatch(AppCommand::SetDefaultEnvironment(Some(id.clone())));
        settle(&r.executor);
        r.controller
            .dispatch(AppCommand::RemoveEnvironment(id.clone()));
        settle(&r.executor);
        let envs = r.controller.snapshot().environments;
        assert!(envs.installed.is_empty());
        assert_eq!(envs.default_env, None);
        assert_eq!(heard(&h), ["sh", "Ubuntu", "sh", "Ubuntu", "sh"]);
    }

    #[test]
    fn developer_tools_are_set_up_then_scanned_in_the_guest() {
        let (r, guest, id) = rig_with_ubuntu();
        r.controller
            .dispatch(AppCommand::SetUpFoundation(id.clone()));
        settle(&r.executor);
        assert_eq!(setup_state(&r, &id), Some(crate::SetupState::Done));
        let scripts = guest
            .scripts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let steps: Vec<String> = pd_install::foundation_steps()
            .into_iter()
            .map(|s| s.script)
            .collect();
        assert_eq!(scripts, steps, "every step, in order");
        // The Runtime Manager now scans the guest, and finds its git.
        match r.controller.snapshot().toolchains {
            ToolchainState::Done(scan) => {
                assert_eq!(scan.environment, "Ubuntu, Linux (PRoot)");
                assert_eq!(scan.found(), 1);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_failed_step_stops_the_set_up_and_says_why() {
        let (r, guest, id) = rig_with_ubuntu();
        *guest.fail.lock().unwrap_or_else(PoisonError::into_inner) = Some("install".into());
        r.controller
            .dispatch(AppCommand::SetUpFoundation(id.clone()));
        settle(&r.executor);
        assert_eq!(
            setup_state(&r, &id),
            Some(crate::SetupState::Failed {
                label: "Installing 6 packages".into(),
                reason: "exit code 100: E: no network".into(),
            })
        );
        // Cleaning up never ran, and the device's environment stays.
        assert_eq!(
            guest
                .scripts
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .len(),
            2
        );
        assert!(!matches!(
            r.controller.snapshot().toolchains,
            ToolchainState::Done(_)
        ));

        // Trying again works once the problem is gone.
        guest
            .fail
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        r.controller
            .dispatch(AppCommand::SetUpFoundation(id.clone()));
        settle(&r.executor);
        assert_eq!(setup_state(&r, &id), Some(crate::SetupState::Done));
    }

    #[test]
    fn a_set_up_can_be_cancelled_and_runs_once_at_a_time() {
        let (r, guest, id) = rig_with_ubuntu();
        guest.wait.store(true, Ordering::SeqCst);
        // Queued, not run yet (the test executor runs tasks on `settle`).
        r.controller
            .dispatch(AppCommand::SetUpFoundation(id.clone()));
        assert!(matches!(
            setup_state(&r, &id),
            Some(crate::SetupState::Running { step: 1, of: 3, .. })
        ));
        // A second request while it runs starts nothing more.
        r.controller
            .dispatch(AppCommand::SetUpFoundation(id.clone()));
        r.controller.dispatch(AppCommand::CancelSetup(id.clone()));
        settle(&r.executor);
        assert_eq!(setup_state(&r, &id), Some(crate::SetupState::Cancelled));
        assert_eq!(
            guest
                .scripts
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .len(),
            1,
            "one set-up, stopped at its first step"
        );

        // Not for an environment that is not installed.
        let missing = EnvId::new("missing").unwrap_or_else(|e| panic!("{e}"));
        r.controller
            .dispatch(AppCommand::SetUpFoundation(missing.clone()));
        settle(&r.executor);
        assert!(matches!(
            setup_state(&r, &missing),
            Some(crate::SetupState::Failed { .. })
        ));
    }

    // ── logs (Stage 7) ──────────────────────────────────────────────────

    #[test]
    fn the_log_view_and_copy_read_the_ring() {
        let r = rig_with(Arc::default(), Vec::new());
        let record = |level, target: &str, text: &str| LogRecord {
            at: Timestamp::from_unix_millis(0),
            level,
            target: target.into(),
            text: text.into(),
        };
        *r.logs.0.lock().unwrap_or_else(PoisonError::into_inner) = vec![
            record(pd_ports::LogLevel::Info, "pd::install", "ubuntu installed"),
            record(pd_ports::LogLevel::Warn, "pd::proot", "slow start"),
        ];
        let view = r.controller.log_view(&crate::LogFilter::default());
        assert_eq!(view.lines.len(), 2);
        assert_eq!(view.areas.len(), 2);
        assert_eq!((view.held, view.written), (2, 2));

        let warnings = crate::LogFilter {
            level: crate::LevelFilter::Warnings,
            ..crate::LogFilter::default()
        };
        r.controller.dispatch(AppCommand::CopyLogs(warnings));
        settle(&r.executor);
        let copied = r
            .clipboard
            .0
            .lock()
            .ok()
            .and_then(|c| c.clone())
            .unwrap_or_default();
        assert_eq!(copied, "1970-01-01T00:00:00.000Z WARN  PRoot  slow start\n");
        assert_eq!(
            r.controller.snapshot().report,
            ReportState::Done(ReportAction::CopyLogs, "1 log record copied".into())
        );

        // Nothing to copy is said, not copied.
        let none = crate::LogFilter {
            text: "nothing like this".into(),
            ..crate::LogFilter::default()
        };
        r.controller.dispatch(AppCommand::CopyLogs(none));
        settle(&r.executor);
        assert_eq!(
            r.controller.snapshot().report,
            ReportState::Failed(ReportAction::CopyLogs, "No log records match".into())
        );
    }

    /// A phone that has not allowed notifications yet (U2).
    #[derive(Default)]
    struct FakePhone {
        notifications: Mutex<bool>,
        asked: Mutex<Vec<pd_ports::PermissionKind>>,
        notices: Mutex<Vec<Option<pd_ports::WorkNotice>>>,
    }

    impl pd_ports::DevicePermissions for FakePhone {
        fn statuses(&self) -> Vec<pd_ports::PermissionStatus> {
            use pd_ports::{PermissionKind, PermissionState, PermissionStatus};
            let granted = *self
                .notifications
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            PermissionKind::ALL
                .iter()
                .map(|&kind| PermissionStatus {
                    kind,
                    state: match kind {
                        PermissionKind::Notifications if granted => PermissionState::Granted,
                        PermissionKind::Notifications => PermissionState::Denied,
                        PermissionKind::ChildProcesses => PermissionState::Unknown,
                        _ => PermissionState::Granted,
                    },
                })
                .collect()
        }

        fn request(&self, kind: pd_ports::PermissionKind) -> Result<(), String> {
            self.asked
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(kind);
            Ok(())
        }
    }

    impl pd_ports::BackgroundWork for FakePhone {
        fn set(&self, notice: Option<pd_ports::WorkNotice>) {
            self.notices
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(notice);
        }
    }

    #[test]
    fn the_first_run_asks_once_and_moves_on_when_told() {
        use pd_ports::{PermissionKind, PermissionState};
        let store = Arc::new(MemStore::default());
        let r = rig_with(store.clone(), Vec::new());
        let phone = Arc::new(FakePhone::default());
        r.controller.attach_device(phone.clone(), phone.clone());
        r.controller.dispatch(AppCommand::RestoreSettings);
        settle(&r.executor);
        let s = r.controller.snapshot();
        assert_eq!(
            s.first_run,
            crate::FirstRun::Permissions,
            "something to ask"
        );
        assert_eq!(s.permissions.len(), PermissionKind::ALL.len());
        assert_eq!(s.permissions[0].state, PermissionState::Denied);

        // Allow: the system's dialog opens; the answer is read back.
        r.controller
            .dispatch(AppCommand::RequestPermission(PermissionKind::Notifications));
        assert_eq!(
            *phone.asked.lock().unwrap_or_else(PoisonError::into_inner),
            [PermissionKind::Notifications]
        );
        *phone
            .notifications
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = true;
        let before = r.controller.snapshot().revision;
        r.controller.dispatch(AppCommand::RefreshPermissions);
        assert_eq!(
            r.controller.snapshot().permissions[0].state,
            PermissionState::Granted
        );
        // Reading again without a change publishes nothing.
        let after = r.controller.snapshot().revision;
        assert_eq!(after, before + 1);
        r.controller.dispatch(AppCommand::RefreshPermissions);
        assert_eq!(r.controller.snapshot().revision, after);

        // Continue: on to the set-up, saved, so the next launch does not
        // ask again.
        r.controller.dispatch(AppCommand::FinishPermissions);
        settle(&r.executor);
        assert_eq!(r.controller.snapshot().first_run, crate::FirstRun::SetUp);
        assert_eq!(
            saved_settings(&store).map(|s| s.first_run),
            Some(crate::FirstRun::SetUp)
        );
        let again = rig_with(Arc::clone(&store), Vec::new());
        again.controller.attach_device(phone.clone(), phone);
        again.controller.dispatch(AppCommand::RestoreSettings);
        settle(&again.executor);
        assert_eq!(
            again.controller.snapshot().first_run,
            crate::FirstRun::SetUp
        );
        // "Set up later" ends the first run.
        again.controller.dispatch(AppCommand::SkipGuidedSetup);
        settle(&again.executor);
        assert_eq!(again.controller.snapshot().first_run, crate::FirstRun::Done);
        assert_eq!(
            saved_settings(&store).map(|s| s.first_run),
            Some(crate::FirstRun::Done)
        );
    }

    #[test]
    fn long_work_starts_and_stops_the_foreground_service() {
        let r = rig_with(Arc::default(), Vec::new());
        let phone = Arc::new(FakePhone::default());
        r.controller.attach_device(phone.clone(), phone.clone());
        r.controller
            .attach_installer(Arc::new(FakeInstaller::default()));
        r.controller.dispatch(AppCommand::RestoreSettings);
        settle(&r.executor);
        assert!(
            phone
                .notices
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_empty()
        );

        r.controller
            .dispatch(AppCommand::InstallEnvironment(Box::new(install_request(
                "ubuntu",
            ))));
        settle(&r.executor);
        let notices = phone
            .notices
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let first = notices.first().cloned().flatten();
        assert!(
            first.is_some_and(|n| n.transfer && n.title == "Installing Env ubuntu 1.0"),
            "{notices:?}"
        );
        // Installed: the service stops.
        assert_eq!(notices.last(), Some(&None), "{notices:?}");
    }

    /// A guest for the guided set-up: apt "downloads" and "installs" what
    /// it is asked to, and an item's checks pass once it is installed.
    /// `fail`: (part of a script, what it prints, how many times).
    #[derive(Default)]
    struct SetupGuest {
        scripts: Mutex<Vec<String>>,
        downloaded: Mutex<Vec<String>>,
        installed: Mutex<Vec<String>>,
        fail: Mutex<Vec<(String, String, usize)>>,
    }

    impl SetupGuest {
        fn ran(&self) -> Vec<String> {
            self.scripts
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone()
        }

        fn answer(&self, script: &str) -> (i32, String, String) {
            let mut fail = self.fail.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(f) = fail.iter_mut().find(|f| f.2 > 0 && script.contains(&f.0)) {
                f.2 -= 1;
                return (100, String::new(), f.1.clone());
            }
            drop(fail);
            let plan = pd_install::plan();
            let packages_of = |script: &str| {
                plan.iter()
                    .map(|i| i.packages().join(" "))
                    .find(|p| !p.is_empty() && script.ends_with(p.as_str()))
            };
            if script.contains("--print-uris") {
                let p = packages_of(script).unwrap_or_default();
                let done = self
                    .downloaded
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .contains(&p);
                let out = if done {
                    String::new()
                } else {
                    "'http://ports/a.deb' a.deb 1500000 SHA256:x\n'http://ports/b.deb' b.deb 500000 SHA256:y\n".to_owned()
                };
                return (0, out, String::new());
            }
            if script.contains("--download-only") {
                if let Some(p) = packages_of(script) {
                    self.downloaded
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .push(p);
                }
                return (0, String::new(), String::new());
            }
            if script.contains("apt-get -q -y --no-install-recommends install ") {
                if let Some(p) = packages_of(script) {
                    self.installed
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .push(p);
                }
                return (0, String::new(), String::new());
            }
            if script.contains("du -sb") {
                return (0, "1000\t/var/cache/apt/archives\n".into(), String::new());
            }
            // "Already set up?": the item's checks, joined.
            if script.contains(") >/dev/null 2>&1 &&") {
                let installed = self
                    .installed
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                let ok = plan.iter().any(|i| {
                    script.ends_with(&pd_install::verify_configure_script(i))
                        && installed.contains(&i.packages().join(" "))
                });
                return (i32::from(!ok), String::new(), String::new());
            }
            (0, "ok 1.0\n".into(), String::new())
        }
    }

    impl ExecutionEnvironment for SetupGuest {
        fn describe(&self) -> pd_session::EnvironmentRef {
            pd_session::EnvironmentRef {
                key: "proot:ubuntu".into(),
                kind: pd_session::EnvironmentKind::Proot,
                name: "Ubuntu".into(),
            }
        }
        fn capabilities(&self) -> pd_ports::Capabilities {
            pd_ports::Capabilities {
                terminals: true,
                commands: true,
            }
        }
        fn open_terminal(
            &self,
            _: pd_ports::SpawnRequest,
            _: Arc<dyn pd_ports::PtyOutput>,
        ) -> Result<Box<dyn pd_ports::PtySession>, pd_ports::PtyError> {
            Err(pd_ports::PtyError::Unsupported("test".into()))
        }
        fn run(
            &self,
            spec: pd_ports::CommandSpec,
            _: CancellationToken,
        ) -> BoxFuture<'static, Result<pd_ports::CommandOutput, pd_ports::ExecError>> {
            if spec.program != "sh" {
                return Box::pin(std::future::ready(Err(pd_ports::ExecError::Spawn(
                    "not found".into(),
                ))));
            }
            let script = spec.args.get(1).cloned().unwrap_or_default();
            self.scripts
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(script.clone());
            let (code, stdout, stderr) = self.answer(&script);
            Box::pin(std::future::ready(Ok(pd_ports::CommandOutput {
                code: Some(code),
                stdout: stdout.into_bytes(),
                stderr: stderr.into_bytes(),
                truncated: false,
                elapsed: Duration::ZERO,
            })))
        }
    }

    struct SetupGuests(Arc<SetupGuest>);
    impl pd_ports::GuestLauncher for SetupGuests {
        fn open(&self, _: &pd_install::EnvRecord) -> Result<Arc<dyn ExecutionEnvironment>, String> {
            Ok(Arc::clone(&self.0) as Arc<dyn ExecutionEnvironment>)
        }
    }

    /// A first run on a device that can run Ubuntu: nothing to ask, so the
    /// set-up starts once the saved settings are read.
    fn first_run_with(guest: &Arc<SetupGuest>, store: Arc<MemStore>) -> Rig {
        let r = rig_with(store, Vec::new());
        r.controller
            .attach_installer(Arc::new(FakeInstaller::default()));
        r.controller
            .attach_guests(Arc::new(SetupGuests(Arc::clone(guest))));
        r.controller.dispatch(AppCommand::RestoreSettings);
        settle(&r.executor);
        r
    }

    fn item<'a>(s: &'a AppSnapshot, id: &str) -> &'a crate::GuidedItem {
        s.guided
            .items
            .iter()
            .find(|i| i.id == id)
            .unwrap_or_else(|| panic!("no item {id}"))
    }

    #[test]
    fn the_first_run_sets_up_ubuntu_and_every_item_in_order() {
        let guest = Arc::new(SetupGuest::default());
        let r = first_run_with(&guest, Arc::default());
        let s = r.controller.snapshot();
        assert_eq!(s.guided.state, crate::GuidedState::Done, "{:?}", s.guided);
        assert!(s.guided.available);
        assert!(
            s.guided
                .items
                .iter()
                .all(|i| i.status == crate::ItemStatus::Done),
            "{:?}",
            s.guided.items
        );
        // Ubuntu came from the catalogue, through the installer.
        let ubuntu = EnvId::new(pd_install::UBUNTU_ID).unwrap_or_else(|e| panic!("{e}"));
        assert!(s.environments.installed.iter().any(|e| e.id == ubuntu));
        assert_eq!(s.environments.default_env, Some(ubuntu));
        // The first run is over, and the app opens on Home.
        assert_eq!(s.first_run, crate::FirstRun::Done);
        assert_eq!(s.route, Route::Home);

        // Each package item: size, download, check, install, checks,
        // profile, login check, in that order.
        let java = item(&s, "java");
        assert_eq!((java.files, java.total), (2, Some(2_000_000)));
        assert_eq!(s.guided.bytes().0, s.guided.bytes().1);
        assert_eq!(java.results.len(), 6, "{:?}", java.results);
        assert!(
            java.results[0].contains("2 files, 2.0 MB"),
            "{:?}",
            java.results
        );
        assert!(java.results[4].contains("/etc/profile.d/pocketdev-java.sh"));
        let ran = guest.ran();
        let at = |needle: &str| {
            ran.iter()
                .position(|s| s.contains(needle))
                .unwrap_or_else(|| panic!("{needle} never ran"))
        };
        assert!(at("apt-get -q update") < at("--download-only ca-certificates"));
        assert!(
            at("--download-only openjdk-21-jdk-headless") < at("install openjdk-21-jdk-headless")
        );
        // The check itself (the "already set up?" probe before it holds the
        // same text, joined with the others).
        let javac = ran
            .iter()
            .position(|s| s == "javac -version 2>&1 | head -n 1")
            .unwrap_or_else(|| panic!("javac was never checked"));
        assert!(at("install openjdk-21-jdk-headless") < javac);
        assert!(javac < at("pocketdev-java.sh"));
        let login = ran
            .iter()
            .rposition(|s| s == "bash -lc 'test -x \"$JAVA_HOME/bin/javac\"'")
            .unwrap_or_else(|| panic!("JAVA_HOME was never checked"));
        assert!(at("pocketdev-java.sh") < login);
    }

    #[test]
    fn known_failures_are_fixed_and_the_step_runs_again() {
        let guest = Arc::new(SetupGuest::default());
        guest.fail.lock().unwrap_or_else(PoisonError::into_inner).push((
            "apt-get -q update".into(),
            "W: Failed to fetch http://ports.ubuntu.com/  Temporary failure resolving 'ports.ubuntu.com'".into(),
            1,
        ));
        let r = first_run_with(&guest, Arc::default());
        let s = r.controller.snapshot();
        assert_eq!(s.guided.state, crate::GuidedState::Done, "{:?}", s.guided);
        assert!(
            item(&s, "system")
                .results
                .contains(&"↻ Using public name servers".to_owned())
        );
        assert!(guest.ran().iter().any(|s| s.contains("nameserver 1.1.1.1")));
    }

    #[test]
    fn an_unknown_failure_stops_and_retry_resumes_where_it_stopped() {
        let guest = Arc::new(SetupGuest::default());
        guest
            .fail
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((
                "--download-only build-essential".into(),
                "Segmentation fault".into(),
                1,
            ));
        let store: Arc<MemStore> = Arc::default();
        let r = first_run_with(&guest, Arc::clone(&store));
        let s = r.controller.snapshot();
        match &s.guided.state {
            crate::GuidedState::Failed { item, step, reason } => {
                assert_eq!(item, "C and C++");
                assert_eq!(*step, pd_install::StepKind::Download);
                assert!(reason.contains("Segmentation fault"), "{reason}");
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(item(&s, "core").status, crate::ItemStatus::Done);
        assert_eq!(item(&s, "c-cpp").status, crate::ItemStatus::Failed);
        assert_eq!(item(&s, "python").status, crate::ItemStatus::Waiting);
        // Still the first run: the set-up screen stays.
        assert_eq!(s.first_run, crate::FirstRun::SetUp);

        // Retry: what passed its checks is not installed again.
        let installs_before = guest
            .ran()
            .iter()
            .filter(|s| s.contains("install ca-certificates"))
            .count();
        r.controller.dispatch(AppCommand::StartGuidedSetup);
        settle(&r.executor);
        let s = r.controller.snapshot();
        assert_eq!(s.guided.state, crate::GuidedState::Done, "{:?}", s.guided);
        assert_eq!(item(&s, "core").status, crate::ItemStatus::AlreadyDone);
        assert_eq!(item(&s, "c-cpp").status, crate::ItemStatus::Done);
        let installs_after = guest
            .ran()
            .iter()
            .filter(|s| s.contains("install ca-certificates"))
            .count();
        assert_eq!(installs_before, installs_after);
        assert_eq!(s.first_run, crate::FirstRun::Done);
    }

    #[test]
    fn out_of_space_stops_without_a_fix() {
        let guest = Arc::new(SetupGuest::default());
        guest
            .fail
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((
                "install openjdk".into(),
                "dpkg: error: No space left on device".into(),
                5,
            ));
        let r = first_run_with(&guest, Arc::default());
        match r.controller.snapshot().guided.state {
            crate::GuidedState::Failed { reason, .. } => {
                assert!(reason.contains("out of space"), "{reason}");
            }
            other => panic!("{other:?}"),
        }
    }
}
