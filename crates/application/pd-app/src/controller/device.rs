//! The first-run permissions (U2) and the foreground service that keeps
//! long work alive in the background.
//!
//! On Android the app asks, once, for what it needs to run unattended:
//! notifications, unrestricted battery use, unrestricted background use.
//! Each request opens the system's own dialog or page; the answer is read
//! back whenever the app is on screen ([`AppCommand::RefreshPermissions`]).
//! Where nothing needs asking (desktop, iOS, the web) the step is skipped.
//!
//! [`work_notice`] turns each published snapshot into what the foreground
//! service's notification says, or `None` to stop it.

use std::sync::{Arc, Mutex, PoisonError};

use pd_core::Timestamp;
use pd_install::Phase;
use pd_ports::{
    BackgroundWork, DevicePermissions, NothingToAsk, PermissionKind, PermissionState, WorkNotice,
};
use pd_session::SessionState;

use super::{AppController, Shared, settings_of};
use crate::FirstRun;
use crate::snapshot::{AppSnapshot, SettingsStatus};

#[cfg(doc)]
use super::AppCommand;

/// How often the notification may change for progress alone.
const PROGRESS_EVERY_MS: u64 = 1000;

/// The device ports and what the notification said last.
pub(super) struct Device {
    permissions: Arc<dyn DevicePermissions>,
    background: Arc<dyn BackgroundWork>,
    /// The last notice sent, and when.
    last: Option<(WorkNotice, Timestamp)>,
    /// A platform attached its own ports (only Android does today).
    attached: bool,
}

impl Default for Device {
    fn default() -> Self {
        Self {
            permissions: Arc::new(NothingToAsk),
            background: Arc::new(NothingToAsk),
            last: None,
            attached: false,
        }
    }
}

pub(super) type DeviceSlot = Mutex<Device>;

/// What the foreground service's notification should say for `s`, or
/// `None` when nothing long is running.
#[must_use]
pub fn work_notice(s: &AppSnapshot) -> Option<WorkNotice> {
    if let Some(notice) = guided_notice(s) {
        return Some(notice);
    }
    let envs = &s.environments;
    if let Some(job) = envs.jobs.iter().rev().find(|j| j.phase.step().is_some()) {
        return Some(work_notice_for_job(job));
    }
    if let Some(setup) = envs.setups.iter().rev().find(|j| j.state.is_running()) {
        let name = envs
            .installed
            .iter()
            .find(|r| r.id == setup.id)
            .map_or_else(|| setup.id.to_string(), |r| r.name.clone());
        let (text, progress) = match &setup.state {
            crate::SetupState::Running { step, of, label } => (
                format!("Step {step} of {of}: {label}"),
                u16::try_from(step.saturating_sub(1).saturating_mul(1000) / (*of).max(1)).ok(),
            ),
            _ => (String::new(), None),
        };
        return Some(WorkNotice {
            title: format!("Setting up developer tools in {name}"),
            text,
            progress,
            transfer: true,
        });
    }
    let running = s
        .sessions
        .iter()
        .filter(|t| matches!(t.state, SessionState::Starting | SessionState::Running))
        .count();
    (running > 0).then(|| WorkNotice {
        title: match running {
            1 => "1 terminal running".to_owned(),
            n => format!("{n} terminals running"),
        },
        text: "Programs keep running while the app is in the background.".to_owned(),
        progress: None,
        transfer: false,
    })
}

/// The guided set-up, while it runs: the item and step, with the MB.
fn guided_notice(s: &AppSnapshot) -> Option<WorkNotice> {
    if s.guided.state != crate::GuidedState::Running {
        return None;
    }
    let items = &s.guided.items;
    let done = items
        .iter()
        .filter(|i| {
            matches!(
                i.status,
                crate::ItemStatus::Done | crate::ItemStatus::AlreadyDone
            )
        })
        .count();
    let current = items
        .iter()
        .find(|i| i.status == crate::ItemStatus::Running);
    // Ubuntu's download is the installer's job: its phase has the bytes.
    if let Some(job) = s
        .environments
        .jobs
        .iter()
        .rev()
        .find(|j| j.phase.step().is_some())
    {
        let mut n = work_notice_for_job(job);
        n.title = format!("Setting up: {} ({} of {})", job.name, done + 1, items.len());
        return Some(n);
    }
    let text = current.map_or_else(String::new, |i| {
        let step = i.step.map_or("", pd_install::StepKind::label);
        match i.total {
            Some(total) if i.step == Some(pd_install::StepKind::Download) && total > 0 => {
                format!("{step} {:.1} of {:.1} MB", mb(i.received), mb(total))
            }
            _ if !i.detail.is_empty() => format!("{step}: {}", i.detail),
            _ => step.to_owned(),
        }
    });
    let progress = current.and_then(|i| match (i.step, i.total) {
        (Some(pd_install::StepKind::Download), Some(total)) if total > 0 => {
            u16::try_from(i.received.min(total).saturating_mul(1000) / total).ok()
        }
        _ => None,
    });
    Some(WorkNotice {
        title: format!(
            "Setting up: {} ({} of {})",
            current.map_or("developer tools", |i| i.name),
            (done + 1).min(items.len()),
            items.len()
        ),
        text,
        progress,
        transfer: true,
    })
}

fn work_notice_for_job(job: &crate::InstallJob) -> WorkNotice {
    let progress = match job.phase {
        Phase::Downloading {
            received,
            total: Some(total),
            ..
        } if total > 0 => u16::try_from(received.saturating_mul(1000) / total)
            .ok()
            .map(|p| p.min(1000)),
        _ => None,
    };
    WorkNotice {
        title: format!("Installing {} {}", job.name, job.version),
        text: phase_text(&job.phase),
        progress,
        transfer: true,
    }
}

fn phase_text(phase: &Phase) -> String {
    match phase {
        Phase::Queued => "Waiting to start".to_owned(),
        Phase::Downloading {
            received,
            total: Some(total),
            ..
        } => format!("Downloading {:.1} of {:.1} MB", mb(*received), mb(*total)),
        Phase::Downloading { received, .. } => format!("Downloading {:.1} MB", mb(*received)),
        Phase::Verifying => "Checking the download".to_owned(),
        Phase::Extracting { bytes, .. } => format!("Unpacking {:.1} MB", mb(*bytes)),
        Phase::Committing => "Putting it in place".to_owned(),
        Phase::Installed => "Installed".to_owned(),
        Phase::Failed { .. } => "Failed".to_owned(),
        Phase::Cancelled { .. } => "Cancelled".to_owned(),
    }
}

/// Bytes as decimal megabytes, the unit notifications use.
#[allow(clippy::cast_precision_loss)] // a rounded size for people
fn mb(bytes: u64) -> f64 {
    bytes as f64 / 1_000_000.0
}

impl Shared {
    fn device(&self) -> std::sync::MutexGuard<'_, Device> {
        self.device.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Tells the foreground service about `snapshot`: starts, updates or
    /// stops it. Progress alone updates it at most once a second.
    pub(super) fn notify_work(&self, snapshot: &AppSnapshot) {
        let notice = work_notice(snapshot);
        let background = {
            let mut device = self.device();
            if !device.attached || (device.last.is_none() && notice.is_none()) {
                return; // no service, or nothing to tell it: no clock read
            }
            let now = self.ports.clock.now();
            let send = match (&device.last, &notice) {
                (None, None) => false,
                (Some((last, at)), Some(new)) => {
                    let same_work = last.title == new.title && last.transfer == new.transfer;
                    last != new && (!same_work || now.millis_since(*at) >= PROGRESS_EVERY_MS)
                }
                _ => true,
            };
            if !send {
                return;
            }
            device.last = notice.clone().map(|n| (n, now));
            Arc::clone(&device.background)
        };
        background.set(notice);
    }
}

impl AppController {
    /// Gives the app the device's permissions and its foreground service
    /// (Android). Without this, nothing is asked and nothing is kept alive.
    /// Call it before [`AppCommand::RestoreSettings`]: once saved settings
    /// are read with nothing attached, the first run ends as having nothing
    /// to ask.
    pub fn attach_device(
        &self,
        permissions: Arc<dyn DevicePermissions>,
        background: Arc<dyn BackgroundWork>,
    ) {
        {
            let mut device = self.shared.device();
            device.permissions = permissions;
            device.background = background;
            device.last = None;
            device.attached = true;
        }
        let snapshot = self.snapshot();
        self.shared.notify_work(&snapshot);
        self.refresh_permissions();
    }

    /// Reads the permissions again. Once saved settings are read, a first
    /// run with nothing to ask moves on by itself.
    pub(super) fn refresh_permissions(&self) {
        let permissions = Arc::clone(&self.shared.device().permissions);
        let statuses = permissions.statuses();
        let nothing_to_ask = statuses
            .iter()
            .all(|p| p.state == PermissionState::NotNeeded);
        let mut finished = None;
        self.shared.update_if(|s| {
            let mut changed = false;
            if s.permissions != statuses {
                s.permissions.clone_from(&statuses);
                changed = true;
            }
            let loaded = !matches!(s.settings, SettingsStatus::Loading);
            if loaded && nothing_to_ask && s.first_run == FirstRun::Permissions {
                s.first_run = FirstRun::SetUp;
                finished = Some(settings_of(s));
                changed = true;
            }
            changed
        });
        if let Some(settings) = finished {
            tracing::info!(target: "pd::app", "first run: nothing to ask on this device");
            self.shared.save(Some(settings), None);
            self.after_permissions();
        }
    }

    pub(super) fn request_permission(&self, kind: PermissionKind) {
        let permissions = Arc::clone(&self.shared.device().permissions);
        match permissions.request(kind) {
            Ok(()) => tracing::info!(target: "pd::app", "asked for {kind:?}"),
            Err(e) => tracing::warn!(target: "pd::app", "could not ask for {kind:?}: {e}"),
        }
    }

    /// The user is done with the permissions, whatever they allowed.
    pub(super) fn finish_permissions(&self) {
        let mut save = None;
        self.shared.update_if(|s| {
            if s.first_run == FirstRun::Permissions {
                s.first_run = FirstRun::SetUp;
                save = Some(settings_of(s));
                true
            } else {
                false
            }
        });
        if let Some(settings) = save {
            let denied: Vec<String> = self
                .snapshot()
                .permissions
                .iter()
                .filter(|p| p.state == PermissionState::Denied)
                .map(|p| format!("{:?}", p.kind))
                .collect();
            tracing::info!(
                target: "pd::app",
                "first run: permissions done (not allowed: {})",
                if denied.is_empty() { "none".to_owned() } else { denied.join(", ") }
            );
            self.shared.save(Some(settings), None);
            self.after_permissions();
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use pd_install::EnvId;

    use super::*;
    use crate::snapshot::InstallJob;

    fn job(phase: Phase) -> InstallJob {
        InstallJob {
            id: EnvId::new("ubuntu").unwrap(),
            name: "Ubuntu".into(),
            version: "24.04".into(),
            phase,
        }
    }

    #[test]
    fn the_notice_says_what_is_running() {
        let mut s = AppSnapshot::default();
        assert_eq!(work_notice(&s), None);

        s.environments.jobs = vec![job(Phase::Downloading {
            received: 7_500_000,
            total: Some(30_000_000),
            resumed_from: 0,
        })];
        let n = work_notice(&s).unwrap();
        assert_eq!(n.title, "Installing Ubuntu 24.04");
        assert_eq!(n.text, "Downloading 7.5 of 30.0 MB");
        assert_eq!(n.progress, Some(250));
        assert!(n.transfer);

        // A finished install is not work.
        s.environments.jobs = vec![job(Phase::Installed)];
        assert_eq!(work_notice(&s), None);
    }
}
