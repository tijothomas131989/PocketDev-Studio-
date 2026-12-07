//! Every phase change goes through the domain's state machine before it is
//! reported, so the engine cannot skip a step unnoticed.

use pd_install::{Phase, Progress};
use pd_ports::ProgressSink;

impl std::fmt::Debug for Tracker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tracker")
            .field("phase", self.progress.phase())
            .finish_non_exhaustive()
    }
}

pub struct Tracker {
    progress: Progress,
    sink: ProgressSink,
}

impl Tracker {
    pub fn new(sink: ProgressSink) -> Self {
        Self {
            progress: Progress::new(),
            sink,
        }
    }

    pub fn phase(&self) -> &Phase {
        self.progress.phase()
    }

    /// Moves to `next` and reports it.
    ///
    /// # Errors
    /// The state machine refused: a bug in the engine, reported as a reason.
    pub fn set(&mut self, next: Phase) -> Result<(), String> {
        if self.progress.phase() == &next {
            return Ok(());
        }
        self.progress.apply(next).map_err(|e| {
            tracing::error!(target: "pd::install", "{e}");
            e.to_string()
        })?;
        (self.sink)(self.progress.phase());
        Ok(())
    }
}
