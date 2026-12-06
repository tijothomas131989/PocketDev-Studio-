//! Wall-clock port.

use pd_core::Timestamp;

/// Source of the current time. Infrastructure provides the system clock;
/// tests provide a fixed or manually advanced clock.
pub trait Clock: Send + Sync {
    /// The current UTC time.
    fn now(&self) -> Timestamp;
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicI64, Ordering};

    use super::*;

    struct ManualClock(AtomicI64);

    impl Clock for ManualClock {
        fn now(&self) -> Timestamp {
            Timestamp::from_unix_millis(self.0.load(Ordering::Relaxed))
        }
    }

    #[test]
    fn port_is_object_safe_and_usable_with_fakes() {
        let clock = ManualClock(AtomicI64::new(10));
        let port: &dyn Clock = &clock;
        let t0 = port.now();
        clock.0.store(35, Ordering::Relaxed);
        assert_eq!(port.now().millis_since(t0), 25);
    }
}
