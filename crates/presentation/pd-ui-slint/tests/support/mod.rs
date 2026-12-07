//! Headless Slint harness for integration tests and the theme gallery:
//! Slint's software renderer with a hand-driven event loop, plus inert
//! application ports. Everything runs on the calling thread.
#![allow(dead_code)] // each user takes the parts it needs

use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use pd_app::{AppController, AppInfo, AppPorts};
use pd_core::Timestamp;
use pd_ports::{
    BoxFuture, BoxTask, CancellationToken, Clock, Executor, ExportFile, KeyValueStore, LogReader,
    LogRecord, ReportExporter, StorageError,
};
use pd_theme_model::Rgba;
use pd_ui_slint::UiPorts;
use slint::Rgb8Pixel;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{EventLoopProxy, Platform, WindowAdapter};
use slint::platform::{PointerEventButton, WindowEvent};
use slint::{ComponentHandle, EventLoopError, LogicalPosition, PhysicalSize, PlatformError};

type Job = Box<dyn FnOnce() + Send>;

#[derive(Clone, Default)]
struct JobQueue(Arc<Mutex<Vec<Job>>>);

impl JobQueue {
    fn take(&self) -> Vec<Job> {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

struct Proxy(JobQueue);

impl EventLoopProxy for Proxy {
    fn quit_event_loop(&self) -> Result<(), EventLoopError> {
        Ok(())
    }
    fn invoke_from_event_loop(&self, event: Job) -> Result<(), EventLoopError> {
        self.0
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(event);
        Ok(())
    }
}

struct Headless {
    window: Rc<MinimalSoftwareWindow>,
    jobs: JobQueue,
    start: Instant,
}

impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.window.clone())
    }
    fn duration_since_start(&self) -> Duration {
        self.start.elapsed()
    }
    fn new_event_loop_proxy(&self) -> Option<Box<dyn EventLoopProxy>> {
        Some(Box::new(Proxy(self.jobs.clone())))
    }
}

/// The single headless screen of this process.
pub struct Screen {
    window: Rc<MinimalSoftwareWindow>,
    jobs: JobQueue,
}

/// A rendered frame, RGB, row-major.
pub struct Frame {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<Rgb8Pixel>,
}

impl Frame {
    pub fn at(&self, x: usize, y: usize) -> Rgba {
        let p = self.pixels[y * self.width + x];
        Rgba::new(p.r, p.g, p.b, 0xFF)
    }

    /// Packed RGB bytes (for PNG output).
    pub fn rgb_bytes(&self) -> Vec<u8> {
        self.pixels.iter().flat_map(|p| [p.r, p.g, p.b]).collect()
    }
}

impl Screen {
    /// Installs the headless platform. Call once per process, before any
    /// Slint component is created.
    pub fn install() -> Result<Self, slint::PlatformError> {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        let jobs = JobQueue::default();
        slint::platform::set_platform(Box::new(Headless {
            window: window.clone(),
            jobs: jobs.clone(),
            start: Instant::now(),
        }))
        .map_err(|e| slint::PlatformError::Other(e.to_string()))?;
        Ok(Self { window, jobs })
    }

    /// One event-loop turn: runs posted closures, then due timers.
    pub fn pump(&self) {
        for job in self.jobs.take() {
            job();
        }
        slint::platform::update_timers_and_animations();
    }

    /// Renders the window at `width` × `height` physical pixels.
    pub fn render(&self, width: u32, height: u32) -> Frame {
        self.window.set_size(PhysicalSize::new(width, height));
        self.pump();
        let (w, h) = (width as usize, height as usize);
        let mut pixels = vec![Rgb8Pixel::default(); w * h];
        self.window.request_redraw();
        self.window.draw_if_needed(|renderer| {
            renderer.render(&mut pixels, w);
        });
        Frame {
            width: w,
            height: h,
            pixels,
        }
    }
}

/// Executor that keeps tasks queued forever (the self-check stays "running").
#[derive(Default)]
pub struct IdleExecutor {
    tasks: Mutex<Vec<BoxTask>>,
    shutdown: CancellationToken,
}

impl Executor for IdleExecutor {
    fn spawn(&self, _name: &'static str, task: BoxTask) {
        self.tasks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(task);
    }
    fn shutdown_token(&self) -> CancellationToken {
        self.shutdown.clone()
    }
}

struct FixedClock;
impl Clock for FixedClock {
    fn now(&self) -> Timestamp {
        Timestamp::from_unix_millis(1_800_000_000_000)
    }
}

struct NoLogs;
impl LogReader for NoLogs {
    fn recent(&self, _max: usize) -> Vec<LogRecord> {
        Vec::new()
    }
    fn total_written(&self) -> u64 {
        0
    }
}

/// A store with nothing in it that accepts no writes (never reached: the
/// idle executor runs no tasks).
struct NoStore;
impl KeyValueStore for NoStore {
    fn get<'a>(
        &'a self,
        _: &'a str,
        _: &'a str,
    ) -> BoxFuture<'a, Result<Option<Vec<u8>>, StorageError>> {
        Box::pin(async { Ok(None) })
    }
    fn put<'a>(
        &'a self,
        _: &'a str,
        _: &'a str,
        _: Vec<u8>,
    ) -> BoxFuture<'a, Result<(), StorageError>> {
        Box::pin(async { Err(StorageError::Unavailable("test store".into())) })
    }
    fn delete<'a>(&'a self, _: &'a str, _: &'a str) -> BoxFuture<'a, Result<(), StorageError>> {
        Box::pin(async { Ok(()) })
    }
}

struct NoExport;
impl ReportExporter for NoExport {
    fn export(&self, _: Vec<ExportFile>) -> BoxFuture<'_, Result<String, String>> {
        Box::pin(async { Err("not in tests".to_owned()) })
    }
}

/// Runs each task as far as it goes without waiting (the test store's
/// answers are ready at once), so saved settings are read on the spot.
#[derive(Default)]
pub struct InlineExecutor {
    shutdown: CancellationToken,
}

impl Executor for InlineExecutor {
    fn spawn(&self, _name: &'static str, mut task: BoxTask) {
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        let _ = task.as_mut().poll(&mut cx);
    }
    fn shutdown_token(&self) -> CancellationToken {
        self.shutdown.clone()
    }
}

/// Controller wired to inert ports and the UI's own ports.
pub fn controller(ui: UiPorts) -> AppController {
    controller_on(ui, Arc::new(IdleExecutor::default()))
}

/// [`controller`], with saved settings read at once.
pub fn ready_controller(ui: UiPorts) -> AppController {
    controller_on(ui, Arc::new(InlineExecutor::default()))
}

fn controller_on(ui: UiPorts, executor: Arc<dyn Executor>) -> AppController {
    AppController::new(AppPorts {
        executor,
        clock: Arc::new(FixedClock),
        logs: Arc::new(NoLogs),
        sink: ui.sink,
        probes: Vec::new(),
        store: Arc::new(NoStore),
        clipboard: ui.clipboard,
        exporter: Arc::new(NoExport),
        app: AppInfo {
            version: env!("CARGO_PKG_VERSION"),
            platform: pd_core::Platform::current(),
        },
    })
}

/// True when every channel differs by at most `tolerance`.
pub fn near(a: Rgba, b: Rgba, tolerance: u8) -> bool {
    a.r.abs_diff(b.r) <= tolerance
        && a.g.abs_diff(b.g) <= tolerance
        && a.b.abs_diff(b.b) <= tolerance
}

/// Taps the element with this accessible label: a real pointer press and
/// release at its centre, so hit-testing and event routing are exercised.
pub fn tap(component: &impl ComponentHandle, label: &str) -> Result<(), String> {
    use i_slint_backend_testing::{ElementHandle, ElementRoot as _};
    let element = ElementHandle::find_by_accessible_label(component, label)
        .next()
        .ok_or_else(|| {
            let all: Vec<String> = component
                .root_element()
                .query_descendants()
                .find_all()
                .iter()
                .filter_map(|e| e.accessible_label().map(|l| l.to_string()))
                .collect();
            let n = component
                .root_element()
                .query_descendants()
                .find_all()
                .len();
            format!("no element labelled {label:?}; {n} elements; labels: {all:?}")
        })?;
    let (pos, size) = (element.absolute_position(), element.size());
    let position = LogicalPosition::new(pos.x + size.width / 2.0, pos.y + size.height / 2.0);
    let window = component.window();
    let button = PointerEventButton::Left;
    window.dispatch_event(WindowEvent::PointerPressed { position, button });
    window.dispatch_event(WindowEvent::PointerReleased { position, button });
    Ok(())
}

/// Horizontal position and width of the element with this accessible label.
pub fn bounds_x(component: &impl ComponentHandle, label: &str) -> Result<(f32, f32), String> {
    use i_slint_backend_testing::ElementHandle;
    let element = ElementHandle::find_by_accessible_label(component, label)
        .next()
        .ok_or_else(|| format!("no element labelled {label:?}"))?;
    Ok((element.absolute_position().x, element.size().width))
}
