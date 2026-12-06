//! Bounded in-memory log storage.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use pd_ports::{LogReader, LogRecord};

/// Fixed-capacity ring of redacted log records. Memory use is bounded no
/// matter how much is logged (no unbounded growth on long sessions).
#[derive(Debug)]
pub struct LogRing {
    capacity: usize,
    records: Mutex<VecDeque<LogRecord>>,
    total: AtomicU64,
}

impl LogRing {
    /// A ring holding at most `capacity` records (minimum 1).
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        let capacity = capacity.max(1);
        Self {
            capacity,
            records: Mutex::new(VecDeque::with_capacity(capacity)),
            total: AtomicU64::new(0),
        }
    }

    fn lock(&self) -> MutexGuard<'_, VecDeque<LogRecord>> {
        // Push/pop only; a poisoned lock still holds a valid queue.
        self.records.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Appends a record, evicting the oldest when full.
    pub fn push(&self, record: LogRecord) {
        let mut records = self.lock();
        if records.len() == self.capacity {
            records.pop_front();
        }
        records.push_back(record);
        self.total.fetch_add(1, Ordering::Relaxed);
    }
}

impl LogReader for LogRing {
    fn recent(&self, max: usize) -> Vec<LogRecord> {
        let records = self.lock();
        let skip = records.len().saturating_sub(max);
        records.iter().skip(skip).cloned().collect()
    }

    fn total_written(&self) -> u64 {
        self.total.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use pd_core::Timestamp;
    use pd_ports::LogLevel;

    use super::*;

    fn rec(i: i64) -> LogRecord {
        LogRecord {
            at: Timestamp::from_unix_millis(i),
            level: LogLevel::Info,
            target: "t".into(),
            text: i.to_string(),
        }
    }

    #[test]
    fn evicts_oldest_and_counts_everything() {
        let ring = LogRing::new(3);
        for i in 0..10 {
            ring.push(rec(i));
        }
        let texts: Vec<_> = ring.recent(10).into_iter().map(|r| r.text).collect();
        assert_eq!(texts, ["7", "8", "9"]);
        assert_eq!(ring.total_written(), 10);
        let last: Vec<_> = ring.recent(1).into_iter().map(|r| r.text).collect();
        assert_eq!(last, ["9"]);
    }

    #[test]
    fn concurrent_writers_lose_nothing_within_capacity() {
        let ring = Arc::new(LogRing::new(10_000));
        let handles: Vec<_> = (0..8)
            .map(|t| {
                let ring = Arc::clone(&ring);
                std::thread::spawn(move || (0..500).for_each(|i| ring.push(rec(t * 1_000 + i))))
            })
            .collect();
        for h in handles {
            assert!(h.join().is_ok());
        }
        assert_eq!(ring.total_written(), 4_000);
        assert_eq!(ring.recent(usize::MAX).len(), 4_000);
    }
}
