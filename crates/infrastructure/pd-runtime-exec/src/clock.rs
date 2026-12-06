use pd_core::Timestamp;
use pd_ports::Clock;

/// Wall clock of the host system.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    #[cfg(not(target_arch = "wasm32"))]
    fn now(&self) -> Timestamp {
        use std::time::{SystemTime, UNIX_EPOCH};
        let ms = match SystemTime::now().duration_since(UNIX_EPOCH) {
            Ok(d) => i64::try_from(d.as_millis()).unwrap_or(i64::MAX),
            // Clock set before 1970: report a negative time honestly.
            Err(e) => -i64::try_from(e.duration().as_millis()).unwrap_or(i64::MAX),
        };
        Timestamp::from_unix_millis(ms)
    }

    #[cfg(target_arch = "wasm32")]
    fn now(&self) -> Timestamp {
        // Date.now() is an integral number of milliseconds well inside i64.
        #[allow(clippy::cast_possible_truncation)]
        Timestamp::from_unix_millis(js_sys::Date::now() as i64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_clock_is_after_2024_and_does_not_go_backwards() {
        let a = SystemClock.now();
        let b = SystemClock.now();
        assert!(a.as_unix_millis() > 1_704_067_200_000);
        assert!(b >= a);
    }
}
