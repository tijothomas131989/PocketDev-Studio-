//! # pd-ports — Application layer ports
//!
//! Traits that the application layer needs and the infrastructure or
//! presentation layers implement (Ports & Adapters). Use cases depend on these
//! traits only, so they run unchanged on native platforms and the web, and in
//! tests with fakes.
#![forbid(unsafe_code)]

pub mod cancel;
pub mod clock;
pub mod device;
pub mod environment;
pub mod executor;
pub mod id_generator;
pub mod install;
pub mod logs;
pub mod probe;
pub mod pty;
pub mod report;
pub mod sink;
pub mod storage;
pub mod vault;

pub use cancel::{CancellationToken, Cancelled, Outcome, with_cancellation};
pub use clock::Clock;
pub use device::{
    BackgroundWork, DevicePermissions, NothingToAsk, PermissionKind, PermissionState,
    PermissionStatus, TerminalDevice, TextFetch, WorkNotice,
};
pub use environment::{Capabilities, CommandOutput, CommandSpec, ExecError, ExecutionEnvironment};
pub use executor::{BoxTask, Executor, boxed};
pub use id_generator::{IdGenerator, IdGeneratorExt};
pub use install::{GuestLauncher, InstallError, Installed, Installer, ProgressSink};
pub use logs::{LogLevel, LogReader, LogRecord};
pub use probe::{HealthProbe, ProbeCost, ProbeReport};
pub use pty::{
    ProcessEntry, ProcessSignal, ProcessStats, PtyError, PtyLauncher, PtyOutput, PtySession,
    SpawnRequest,
};
pub use report::{Clipboard, ExportFile, ReportExporter};
pub use sink::SnapshotSink;
pub use storage::{BoxFuture, KeyValueStore, StorageError};
pub use vault::{VaultError, VaultInfo, VaultPort, VaultProtection};
