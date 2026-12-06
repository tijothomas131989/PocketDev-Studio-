//! Snapshot sink port: how use cases update the UI.
//!
//! The application publishes immutable snapshots; presentation renders them
//! on the UI thread (`slint::invoke_from_event_loop`). Use cases never touch
//! UI objects, and the UI never waits for a use case.

/// Receives state snapshots from the application layer.
pub trait SnapshotSink<S>: Send + Sync {
    /// Delivers `snapshot`. Must return immediately (never block).
    fn publish(&self, snapshot: S);
}
