//! The guided set-up (U3): one row per item, with its step, MB and checks,
//! and the overall progress.

use std::fmt::Write as _;

use pd_app::{AppSnapshot, GuidedItem, GuidedState, ItemStatus};
use pd_install::{Phase, StepKind, UBUNTU_ID};
use slint::{ModelRc, SharedString, VecModel};

use crate::ui::{AppWindow, SetupRow};

/// One item as the card shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct SetupItemView {
    pub name: String,
    /// 0 waiting, 1 running, 2 done, 3 failed.
    pub status: i32,
    pub step: String,
    pub detail: String,
    pub size: String,
    /// 0–1, or -1.
    pub progress: f32,
    pub results: String,
}

#[derive(Debug, Clone, PartialEq)]
#[allow(clippy::struct_excessive_bools)] // one per button and state shown
pub struct GuidedViewModel {
    pub available: bool,
    pub rows: Vec<SetupItemView>,
    /// "Item 3 of 6 · 84.2 of 212.0 MB".
    pub summary: String,
    /// 0–1 over the whole set-up; -1 before it starts.
    pub progress: f32,
    pub status: String,
    pub failed: bool,
    pub can_start: bool,
    pub start_label: &'static str,
    pub can_cancel: bool,
}

#[allow(clippy::cast_precision_loss)] // a rounded size for people
fn mb(bytes: u64) -> f64 {
    bytes as f64 / 1_000_000.0
}

#[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)] // a progress bar
fn fraction(done: u64, total: u64) -> f32 {
    if total == 0 {
        0.0
    } else {
        (done.min(total) as f64 / total as f64) as f32
    }
}

/// Ubuntu's download is the installer's job: its phase gives the step and
/// the bytes.
fn system_from_job(s: &AppSnapshot, item: &GuidedItem) -> Option<(StepKind, String, f32)> {
    if item.id != "system" || item.status != ItemStatus::Running {
        return None;
    }
    let job = s
        .environments
        .jobs
        .iter()
        .rev()
        .find(|j| j.id.as_str() == UBUNTU_ID && j.phase.step().is_some())?;
    Some(match &job.phase {
        Phase::Queued => (StepKind::Download, String::new(), 0.0),
        Phase::Downloading {
            received,
            total: Some(total),
            ..
        } => (
            StepKind::Download,
            format!("{:.1} of {:.1} MB", mb(*received), mb(*total)),
            fraction(*received, *total),
        ),
        Phase::Downloading { received, .. } => {
            (StepKind::Download, format!("{:.1} MB", mb(*received)), -1.0)
        }
        Phase::Verifying => (StepKind::VerifyDownload, String::new(), -1.0),
        Phase::Extracting { bytes, .. } => (
            StepKind::Install,
            format!("{:.1} MB unpacked", mb(*bytes)),
            -1.0,
        ),
        _ => (StepKind::Install, String::new(), -1.0),
    })
}

fn row(s: &AppSnapshot, item: &GuidedItem) -> SetupItemView {
    let status = match item.status {
        ItemStatus::Waiting => 0,
        ItemStatus::Running => 1,
        ItemStatus::Done | ItemStatus::AlreadyDone => 2,
        ItemStatus::Failed => 3,
    };
    let of = StepKind::ALL.len();
    let (step_kind, mut size, mut progress) = match system_from_job(s, item) {
        Some((kind, size, progress)) => (Some(kind), size, progress),
        None => (item.step, String::new(), -1.0),
    };
    if size.is_empty()
        && let Some(total) = item.total.filter(|t| *t > 0)
    {
        if item.status == ItemStatus::Running && step_kind == Some(StepKind::Download) {
            size = format!("{:.1} of {:.1} MB", mb(item.received), mb(total));
            progress = fraction(item.received, total);
        } else {
            size = format!("{:.1} MB", mb(total));
        }
    }
    let step = match (item.status, step_kind) {
        (ItemStatus::Waiting, _) => "Waiting".to_owned(),
        (ItemStatus::Done, _) => "Installed and checked".to_owned(),
        (ItemStatus::AlreadyDone, _) => "Already set up".to_owned(),
        (ItemStatus::Running, Some(k)) => format!("Step {} of {of} · {}", k.number(), k.label()),
        (ItemStatus::Failed, Some(k)) => format!("Failed at: {}", k.label()),
        (ItemStatus::Running, None) => "Starting".to_owned(),
        (ItemStatus::Failed, None) => "Failed".to_owned(),
    };
    SetupItemView {
        name: item.name.to_owned(),
        status,
        step,
        detail: item.detail.clone(),
        size,
        progress,
        results: item.results.join("\n"),
    }
}

impl GuidedViewModel {
    /// Presenter: pure function of the snapshot.
    #[must_use]
    pub fn present(s: &AppSnapshot) -> Self {
        let g = &s.guided;
        let rows: Vec<SetupItemView> = g.items.iter().map(|i| row(s, i)).collect();
        let count = g.items.len();
        let finished = g
            .items
            .iter()
            .filter(|i| matches!(i.status, ItemStatus::Done | ItemStatus::AlreadyDone))
            .count();
        // Items done, plus the running one's share by its step.
        #[allow(clippy::cast_precision_loss)] // six steps
        let running_share: f32 = g
            .items
            .iter()
            .zip(&rows)
            .find(|(i, _)| i.status == ItemStatus::Running)
            .map_or(0.0, |(i, r)| {
                let steps = StepKind::ALL.len() as f32;
                let step = i.step.map_or(0, StepKind::number).saturating_sub(1) as f32;
                let within = if r.progress >= 0.0 { r.progress } else { 0.0 };
                (step + within) / steps
            });
        let (received, total) = g.bytes();
        let progress = if count == 0 {
            -1.0
        } else {
            #[allow(clippy::cast_precision_loss)] // a handful of items
            let p = (finished as f32 + running_share) / count as f32;
            p.clamp(0.0, 1.0)
        };
        let item_no = (finished + 1).min(count);
        let mut summary = format!("Item {item_no} of {count}");
        if total > 0 {
            let _ = write!(summary, " · {:.1} of {:.1} MB", mb(received), mb(total));
        }
        let (status, failed, can_start, start_label, can_cancel) = match &g.state {
            GuidedState::Idle => (
                "Installs Ubuntu 24.04 and the tools for C, C++, Python, Java and Node.js."
                    .to_owned(),
                false,
                true,
                "Start set-up",
                false,
            ),
            GuidedState::Running => ("Setting up…".to_owned(), false, false, "", true),
            GuidedState::Done => (
                "Everything is installed and checked.".to_owned(),
                false,
                true,
                "Check again",
                false,
            ),
            GuidedState::Failed { item, step, reason } => (
                format!("{item} stopped at \"{}\": {reason}", step.label()),
                true,
                true,
                "Retry",
                false,
            ),
            GuidedState::Cancelled => (
                "Cancelled. What finished stays installed.".to_owned(),
                false,
                true,
                "Resume",
                false,
            ),
        };
        Self {
            available: g.available,
            rows,
            summary: if g.state == GuidedState::Done {
                format!("{count} of {count} done")
            } else {
                summary
            },
            progress,
            status,
            failed,
            can_start: can_start && g.available,
            start_label,
            can_cancel,
        }
    }

    /// Shows it in `window` (UI thread).
    pub fn apply(&self, window: &AppWindow) {
        let rows: Vec<SetupRow> = self
            .rows
            .iter()
            .map(|r| SetupRow {
                name: r.name.as_str().into(),
                status: r.status,
                step: r.step.as_str().into(),
                detail: r.detail.as_str().into(),
                size: r.size.as_str().into(),
                progress: r.progress,
                results: r.results.as_str().into(),
            })
            .collect();
        window.set_setup_available(self.available);
        window.set_setup_rows(ModelRc::new(VecModel::from(rows)));
        window.set_setup_summary(SharedString::from(self.summary.as_str()));
        window.set_setup_progress(self.progress);
        window.set_setup_status(SharedString::from(self.status.as_str()));
        window.set_setup_failed(self.failed);
        window.set_setup_can_start(self.can_start);
        window.set_setup_start_label(self.start_label.into());
        window.set_setup_can_cancel(self.can_cancel);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &'static str, status: ItemStatus) -> GuidedItem {
        GuidedItem {
            id,
            name: id,
            status,
            step: None,
            received: 0,
            total: None,
            files: 0,
            detail: String::new(),
            results: Vec::new(),
        }
    }

    #[test]
    fn a_download_shows_mb_and_the_overall_progress() {
        let mut s = AppSnapshot::default();
        s.guided.available = true;
        s.guided.state = GuidedState::Running;
        let mut java = item("java", ItemStatus::Running);
        java.step = Some(StepKind::Download);
        java.received = 12_300_000;
        java.total = Some(54_000_000);
        s.guided.items = vec![
            item("system", ItemStatus::Done),
            java,
            item("node", ItemStatus::Waiting),
        ];
        let vm = GuidedViewModel::present(&s);
        assert_eq!(vm.rows[1].step, "Step 1 of 6 · Downloading");
        assert_eq!(vm.rows[1].size, "12.3 of 54.0 MB");
        assert!((vm.rows[1].progress - 0.2278).abs() < 0.001);
        assert_eq!(vm.rows[2].step, "Waiting");
        assert_eq!(vm.summary, "Item 2 of 3 · 12.3 of 54.0 MB");
        assert!(vm.progress > 0.33 && vm.progress < 0.4, "{}", vm.progress);
        assert!(vm.can_cancel && !vm.can_start);
    }

    #[test]
    fn a_failure_says_where_and_offers_retry() {
        let mut s = AppSnapshot::default();
        s.guided.available = true;
        let mut c = item("c-cpp", ItemStatus::Failed);
        c.step = Some(StepKind::Install);
        c.detail = "exit code 100: E: broken".into();
        s.guided.items = vec![c];
        s.guided.state = GuidedState::Failed {
            item: "C and C++".into(),
            step: StepKind::Install,
            reason: "exit code 100: E: broken".into(),
        };
        let vm = GuidedViewModel::present(&s);
        assert!(vm.failed);
        assert_eq!(vm.start_label, "Retry");
        assert_eq!(vm.rows[0].step, "Failed at: Installing");
        assert_eq!(vm.rows[0].status, 3);
        assert!(vm.status.starts_with("C and C++ stopped at \"Installing\""));
    }
}
