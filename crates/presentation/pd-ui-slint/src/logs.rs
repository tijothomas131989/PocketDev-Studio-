//! Diagnostics › Logs (Stage 7): the presenter for the log view, and the
//! binding that keeps it current while it is open.
//!
//! The filter lives here, on the UI side; the controller only answers "what
//! does the ring hold for this filter". While the Logs tab is on screen a
//! one-second timer asks again, and the view is redrawn only when something
//! was written or the filter changed.

use std::cell::RefCell;
use std::fmt::Write as _;
use std::time::Duration;

use pd_app::logs::area_name;
use pd_app::{AppCommand, AppController, LevelFilter, LogFilter, LogView};
use pd_core::Route;
use pd_ports::LogLevel;
use slint::{ComponentHandle as _, ModelRc, SharedString, Timer, TimerMode, VecModel, Weak};

use crate::ui::{AppWindow, LogChip, LogLineRow};

/// How often an open Logs tab looks for new records.
const REFRESH: Duration = Duration::from_secs(1);

/// What a chip or line holds: nothing notable, warnings, errors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Plain,
    Warning,
    Error,
}

impl Tone {
    const fn of(level: LogLevel) -> Self {
        match level {
            LogLevel::Warn => Self::Warning,
            LogLevel::Error => Self::Error,
            _ => Self::Plain,
        }
    }

    const fn index(self) -> i32 {
        match self {
            Self::Plain => 0,
            Self::Warning => 1,
            Self::Error => 2,
        }
    }
}

/// One filter chip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChipItem {
    pub label: String,
    /// What a screen reader says.
    pub a11y: String,
    pub selected: bool,
    pub tone: Tone,
}

/// One listed record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineItem {
    /// "13:08:47" (UTC).
    pub time: String,
    pub level: &'static str,
    pub area: String,
    pub text: String,
    pub tone: Tone,
}

/// Everything the Logs tab shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogsViewModel {
    pub levels: Vec<ChipItem>,
    pub areas: Vec<ChipItem>,
    /// The area each chip in `areas` selects (`None`: every area).
    pub area_ids: Vec<Option<String>>,
    pub lines: Vec<LineItem>,
    pub status: String,
}

fn count(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

const fn level_name(level: LogLevel) -> &'static str {
    match level {
        LogLevel::Trace => "TRACE",
        LogLevel::Debug => "DEBUG",
        LogLevel::Info => "INFO",
        LogLevel::Warn => "WARN",
        LogLevel::Error => "ERROR",
    }
}

impl LogsViewModel {
    /// Presenter: a pure function of the view and the filter that made it.
    #[must_use]
    pub fn present(view: &LogView, filter: &LogFilter) -> Self {
        let levels = LevelFilter::ALL
            .into_iter()
            .map(|level| ChipItem {
                label: level.label().to_owned(),
                a11y: format!("Show {}", level.label().to_lowercase()),
                selected: level == filter.level,
                tone: Tone::Plain,
            })
            .collect();

        let mut areas = vec![ChipItem {
            label: "All areas".into(),
            a11y: "All areas".into(),
            selected: filter.area.is_none(),
            tone: Tone::Plain,
        }];
        let mut area_ids = vec![None];
        for a in &view.areas {
            let mut a11y = format!("{}, {}", a.name, count(a.records, "record", "records"));
            if a.warnings > 0 {
                let _ = write!(a11y, ", {}", count(a.warnings, "warning", "warnings"));
            }
            if a.errors > 0 {
                let _ = write!(a11y, ", {}", count(a.errors, "error", "errors"));
            }
            areas.push(ChipItem {
                label: format!("{} {}", a.name, a.records),
                a11y,
                selected: filter.area.as_deref() == Some(a.area.as_str()),
                tone: if a.errors > 0 {
                    Tone::Error
                } else if a.warnings > 0 {
                    Tone::Warning
                } else {
                    Tone::Plain
                },
            });
            area_ids.push(Some(a.area.clone()));
        }
        // An area whose records the ring has dropped stays selectable, so
        // the selection never disappears from under the user.
        if let Some(chosen) = &filter.area
            && !view.areas.iter().any(|a| &a.area == chosen)
        {
            let name = area_name(chosen);
            areas.push(ChipItem {
                label: format!("{name} 0"),
                a11y: format!("{name}, no records"),
                selected: true,
                tone: Tone::Plain,
            });
            area_ids.push(Some(chosen.clone()));
        }

        let lines = view
            .lines
            .iter()
            .map(|l| {
                let at = l.at.to_utc_string();
                LineItem {
                    time: at.get(11..19).unwrap_or(&at).to_owned(),
                    level: level_name(l.level),
                    area: l.area.clone(),
                    text: l.text.clone(),
                    tone: Tone::of(l.level),
                }
            })
            .collect();

        Self {
            levels,
            areas,
            area_ids,
            lines,
            status: Self::status(view),
        }
    }

    fn status(view: &LogView) -> String {
        let mut status = if view.held == 0 {
            "Nothing has been logged yet.".to_owned()
        } else if view.matched == 0 {
            format!(
                "None of the {} match.",
                count(view.held, "record", "records")
            )
        } else if view.lines.len() < view.matched {
            format!(
                "The newest {} of {} matching records, newest first.",
                view.lines.len(),
                view.matched
            )
        } else {
            format!(
                "{} of {} {}, newest first.",
                view.matched,
                view.held,
                if view.held == 1 { "record" } else { "records" }
            )
        };
        let dropped = view.written.saturating_sub(view.held as u64);
        if dropped > 0 {
            let _ = write!(
                status,
                " {} dropped to save memory.",
                count(
                    usize::try_from(dropped).unwrap_or(usize::MAX),
                    "older record was",
                    "older records were"
                )
            );
        }
        status.push_str(" Times are UTC.");
        status
    }

    fn apply(&self, window: &AppWindow) {
        let chips = |items: &[ChipItem]| -> ModelRc<LogChip> {
            ModelRc::new(VecModel::from(
                items
                    .iter()
                    .map(|c| LogChip {
                        label: SharedString::from(c.label.as_str()),
                        a11y: SharedString::from(c.a11y.as_str()),
                        selected: c.selected,
                        tone: c.tone.index(),
                    })
                    .collect::<Vec<_>>(),
            ))
        };
        window.set_log_levels(chips(&self.levels));
        window.set_log_areas(chips(&self.areas));
        let lines: Vec<LogLineRow> = self
            .lines
            .iter()
            .map(|l| LogLineRow {
                time: SharedString::from(l.time.as_str()),
                level: SharedString::from(l.level),
                area: SharedString::from(l.area.as_str()),
                text: SharedString::from(l.text.as_str()),
                tone: l.tone.index(),
            })
            .collect();
        window.set_log_lines(ModelRc::new(VecModel::from(lines)));
        window.set_log_status(SharedString::from(self.status.as_str()));
    }
}

/// The Logs tab's state on the UI thread.
struct Binding {
    window: Weak<AppWindow>,
    controller: AppController,
    filter: LogFilter,
    /// The area chips as last drawn.
    area_ids: Vec<Option<String>>,
    /// What the drawn view was made from: records written, and the filter.
    drawn: Option<(u64, LogFilter)>,
    _timer: Timer,
}

thread_local! {
    static BINDING: RefCell<Option<Binding>> = const { RefCell::new(None) };
}

impl Binding {
    fn open(window: &AppWindow) -> bool {
        usize::try_from(window.get_route()).ok() == Some(Route::Diagnostics.index())
            && window.get_diagnostics_tab() == 1
    }

    /// Redraws if the tab is open and something changed (or `force`).
    fn refresh(&mut self, force: bool) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        if !force && !Self::open(&window) {
            return;
        }
        let view = self.controller.log_view(&self.filter);
        let key = (view.written, self.filter.clone());
        if !force && self.drawn.as_ref() == Some(&key) {
            return;
        }
        let vm = LogsViewModel::present(&view, &self.filter);
        vm.apply(&window);
        self.area_ids = vm.area_ids;
        self.drawn = Some(key);
    }
}

fn with_binding(f: impl FnOnce(&mut Binding)) {
    BINDING.with(|b| {
        if let Some(binding) = b.borrow_mut().as_mut() {
            f(binding);
        }
    });
}

/// Connects the Logs tab to `controller`. Call once, on the UI thread.
pub fn install(window: &AppWindow, controller: AppController) {
    let timer = Timer::default();
    timer.start(TimerMode::Repeated, REFRESH, || {
        with_binding(|b| b.refresh(false));
    });
    BINDING.with(|b| {
        *b.borrow_mut() = Some(Binding {
            window: window.as_weak(),
            controller: controller.clone(),
            filter: LogFilter::default(),
            area_ids: Vec::new(),
            drawn: None,
            _timer: timer,
        });
    });
    with_binding(|b| b.refresh(true));

    window.on_diagnostics_tab_selected(|_| with_binding(|b| b.refresh(false)));
    window.on_log_level_selected(|index| {
        with_binding(|b| {
            let level = usize::try_from(index)
                .ok()
                .and_then(|i| LevelFilter::ALL.get(i).copied());
            if let Some(level) = level {
                b.filter.level = level;
                b.refresh(true);
            }
        });
    });
    window.on_log_area_selected(|index| {
        with_binding(|b| {
            let area = usize::try_from(index)
                .ok()
                .and_then(|i| b.area_ids.get(i).cloned());
            if let Some(area) = area {
                b.filter.area = area;
                b.refresh(true);
            }
        });
    });
    window.on_log_search_edited(|text| {
        with_binding(|b| {
            b.filter.text = text.to_string();
            b.refresh(true);
        });
    });
    window.on_copy_logs(move || {
        let mut filter = None;
        with_binding(|b| filter = Some(b.filter.clone()));
        if let Some(filter) = filter {
            controller.dispatch(AppCommand::CopyLogs(filter));
        }
    });
}

#[cfg(test)]
mod tests {
    use pd_app::{AreaSummary, LogLine};
    use pd_core::Timestamp;

    use super::*;

    fn area(id: &str, records: usize, warnings: usize, errors: usize) -> AreaSummary {
        AreaSummary {
            area: id.into(),
            name: area_name(id),
            records,
            warnings,
            errors,
        }
    }

    fn line(ms: i64, level: LogLevel, area: &str, text: &str) -> LogLine {
        LogLine {
            at: Timestamp::from_unix_millis(ms),
            level,
            area: area.into(),
            text: text.into(),
        }
    }

    fn view() -> LogView {
        LogView {
            areas: vec![
                area("proot", 1, 0, 1),
                area("install", 3, 1, 0),
                area("app", 2, 0, 0),
            ],
            lines: vec![
                line(45_296_000, LogLevel::Error, "PRoot", "loader missing"),
                line(3_000, LogLevel::Warn, "Installer", "download stalled"),
                line(1_000, LogLevel::Info, "App", "started"),
            ],
            matched: 3,
            held: 6,
            written: 6,
        }
    }

    #[test]
    fn chips_show_the_filter_and_where_trouble_is() {
        let filter = LogFilter {
            level: LevelFilter::Warnings,
            area: Some("install".into()),
            text: String::new(),
        };
        let vm = LogsViewModel::present(&view(), &filter);
        let levels: Vec<(&str, bool)> = vm
            .levels
            .iter()
            .map(|c| (c.label.as_str(), c.selected))
            .collect();
        assert_eq!(
            levels,
            [
                ("All", false),
                ("Info", false),
                ("Warnings", true),
                ("Errors", false)
            ]
        );
        let areas: Vec<(&str, bool, Tone)> = vm
            .areas
            .iter()
            .map(|c| (c.label.as_str(), c.selected, c.tone))
            .collect();
        assert_eq!(
            areas,
            [
                ("All areas", false, Tone::Plain),
                ("PRoot 1", false, Tone::Error),
                ("Installer 3", true, Tone::Warning),
                ("App 2", false, Tone::Plain),
            ]
        );
        assert_eq!(vm.areas[2].a11y, "Installer, 3 records, 1 warning");
        assert_eq!(vm.area_ids[0], None);
        assert_eq!(vm.area_ids[2].as_deref(), Some("install"));
    }

    #[test]
    fn a_chosen_area_with_no_records_left_stays_selected() {
        let filter = LogFilter {
            area: Some("gateway".into()),
            ..LogFilter::default()
        };
        let vm = LogsViewModel::present(&view(), &filter);
        let last = vm.areas.last().map(|c| (c.label.as_str(), c.selected));
        assert_eq!(last, Some(("Gateway 0", true)));
        assert_eq!(
            vm.area_ids.last().cloned().flatten().as_deref(),
            Some("gateway")
        );
    }

    #[test]
    fn lines_show_utc_time_level_and_tone() {
        let vm = LogsViewModel::present(&view(), &LogFilter::default());
        let first = &vm.lines[0];
        assert_eq!(
            (first.time.as_str(), first.level, first.tone),
            ("12:34:56", "ERROR", Tone::Error)
        );
        assert_eq!(vm.lines[1].tone, Tone::Warning);
        assert_eq!(vm.lines[2].level, "INFO");
    }

    #[test]
    fn the_status_says_what_is_shown_and_what_was_dropped() {
        let mut v = view();
        assert_eq!(
            LogsViewModel::status(&v),
            "3 of 6 records, newest first. Times are UTC."
        );
        v.matched = 450;
        v.held = 2048;
        v.written = 2050;
        assert_eq!(
            LogsViewModel::status(&v),
            "The newest 3 of 450 matching records, newest first. \
             2 older records were dropped to save memory. Times are UTC."
        );
        v.matched = 0;
        v.lines.clear();
        v.written = 2048;
        assert_eq!(
            LogsViewModel::status(&v),
            "None of the 2048 records match. Times are UTC."
        );
        assert_eq!(
            LogsViewModel::status(&LogView::default()),
            "Nothing has been logged yet. Times are UTC."
        );
    }
}
