//! `Date.now()`, injected (rust/CORE.md, rule 5).
//!
//! Every silence, backoff, lease age, watch hold and wake calculation reads a [`Clock`], as the
//! TypeScript reads `Date.now()`. It is **wall time**, and that is the point: tokio's `Instant`
//! is monotonic and stops while the machine sleeps (Linux `CLOCK_MONOTONIC`, macOS mach time),
//! as Node's timers do. A silence measured on it would not count an hour asleep, and a late
//! watchdog pass after a wake would not look late (CORE.md §4, "Sleep/wake"). So timers only
//! *schedule* a look; what the look compares is always read here, afresh.
//!
//! The ported writes (`ported::write::Writer::now`) and the core read the same trait, so one
//! frozen or virtual clock drives both in a test.

use std::sync::atomic::{AtomicI64, Ordering};

/// `Date.now()`: milliseconds since the Unix epoch, wall time.
pub trait Clock: Send + Sync {
    fn now_ms(&self) -> i64;
}

/// The machine's wall clock, as `Date.now()` reads it.
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX))
            .unwrap_or(0)
    }
}

/// A clock a test sets by hand: it reads what it was last set to, and moves only when told.
pub struct ManualClock(AtomicI64);

impl ManualClock {
    pub fn new(now_ms: i64) -> Self {
        Self(AtomicI64::new(now_ms))
    }

    pub fn set(&self, now_ms: i64) {
        self.0.store(now_ms, Ordering::SeqCst);
    }

    pub fn advance(&self, ms: i64) {
        self.0.fetch_add(ms, Ordering::SeqCst);
    }
}

impl Clock for ManualClock {
    fn now_ms(&self) -> i64 {
        self.0.load(Ordering::SeqCst)
    }
}

/// The scenario harness's clock (CORE.md §3.2): a fixed start plus the virtual time tokio has
/// elapsed since, so `tokio::time::pause()` and `advance()` move it with every timer; plus any
/// wall-time jump the monotonic time did not see, which is what a sleep is ([`VirtualClock::jump`]).
pub struct VirtualClock {
    start_ms: i64,
    started: tokio::time::Instant,
    jumped_ms: AtomicI64,
}

impl VirtualClock {
    /// Reads `start_ms` now. Made inside the runtime whose time it follows.
    pub fn new(start_ms: i64) -> Self {
        Self {
            start_ms,
            started: tokio::time::Instant::now(),
            jumped_ms: AtomicI64::new(0),
        }
    }

    /// Moves wall time and not the monotonic one: the machine slept for `ms`.
    pub fn jump(&self, ms: i64) {
        self.jumped_ms.fetch_add(ms, Ordering::SeqCst);
    }
}

impl Clock for VirtualClock {
    fn now_ms(&self) -> i64 {
        let elapsed = i64::try_from(self.started.elapsed().as_millis()).unwrap_or(i64::MAX);
        self.start_ms
            .saturating_add(elapsed)
            .saturating_add(self.jumped_ms.load(Ordering::SeqCst))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_system_clock_is_wall_time_in_milliseconds() {
        let before = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_millis())
            .unwrap_or_default();
        let read = SystemClock.now_ms();
        // Some time after 2020 and within a second of what std reads.
        assert!(read > 1_577_836_800_000);
        assert!((i128::from(read) - i128::try_from(before).unwrap_or_default()).abs() < 1_000);
    }

    #[test]
    fn a_manual_clock_moves_only_when_told() {
        let clock = ManualClock::new(1_000);
        assert_eq!(clock.now_ms(), 1_000);
        assert_eq!(clock.now_ms(), 1_000);
        clock.advance(250);
        assert_eq!(clock.now_ms(), 1_250);
        clock.set(5);
        assert_eq!(clock.now_ms(), 5);
    }

    #[tokio::test]
    async fn a_virtual_clock_starts_where_it_is_told_and_counts_a_sleep_the_timers_do_not() {
        let clock = VirtualClock::new(1_700_000_000_000);
        let first = clock.now_ms();
        assert!((1_700_000_000_000..1_700_000_001_000).contains(&first));
        clock.jump(3_600_000);
        let after = clock.now_ms();
        assert!(after >= first + 3_600_000);
        assert!(after < first + 3_601_000);
    }
}
