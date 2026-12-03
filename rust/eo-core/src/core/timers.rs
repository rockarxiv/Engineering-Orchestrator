//! `setTimeout`, injected: what the core's loops wait on between looks (rust/CORE.md, rule 5).
//!
//! A subsystem never sleeps on `tokio::time` directly: it asks the core's [`Timers`], so the same
//! loop runs on tokio's monotonic timers in the shell ([`TokioTimers`]) and on the scenario
//! harness's virtual time in `eo-core-host` ([`VirtualTime`]). What a timer schedules is a *look*;
//! what the look compares is always read from the [`Clock`] afresh (`clock.rs` says why).
//!
//! [`VirtualTime`] is both at once, because in the harness they are one thing: Vitest's fake
//! timers own `Date.now()` and every `setTimeout`, and the harness moves them, then tells the
//! host to move its own to the same instant (apps/shell/LINK.md, "The core host"). It keeps the two clocks
//! Node's fake timers keep: wall time, which a sleep of the machine jumps, and the monotonic time
//! timers are due on, which it does not (`vi.setSystemTime` shifts every timer with it).

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use tokio::sync::oneshot;

use super::clock::Clock;

/// A wait that ends when its timer is due. Dropping it cancels the timer, as `clearTimeout`.
pub type Sleep = Pin<Box<dyn Future<Output = ()> + Send>>;

/// Where the core's timers come from.
pub trait Timers: Send + Sync {
    /// Ends `ms` milliseconds of monotonic time from now: `setTimeout(…, ms)`.
    fn sleep(&self, ms: u64) -> Sleep;
}

/// tokio's timers: monotonic, like libuv's, so a sleep of the machine does not count.
pub struct TokioTimers;

impl Timers for TokioTimers {
    fn sleep(&self, ms: u64) -> Sleep {
        Box::pin(tokio::time::sleep(Duration::from_millis(ms)))
    }
}

struct State {
    /// `Date.now()`.
    wall: i64,
    /// What timers are due on: moved by [`VirtualTime::advance_to`], not by a jump.
    monotonic: i64,
    next: u64,
    /// By (due, order made): the earliest first, and two due together in the order they were set.
    timers: BTreeMap<(i64, u64), oneshot::Sender<()>>,
    fired: u64,
}

/// The harness's time: a [`Clock`] and [`Timers`] that move only when told.
pub struct VirtualTime(Mutex<State>);

impl VirtualTime {
    /// Wall time starts at `start_ms`.
    pub fn new(start_ms: i64) -> Self {
        Self(Mutex::new(State {
            wall: start_ms,
            monotonic: 0,
            next: 0,
            timers: BTreeMap::new(),
            fired: 0,
        }))
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Time moves on to `wall_ms`, timers with it. Nothing fires until [`VirtualTime::fire_due`]:
    /// the harness sets the time first and fires once both sides read it. Time never goes back.
    pub fn advance_to(&self, wall_ms: i64) {
        let mut state = self.state();
        let by = wall_ms.saturating_sub(state.wall).max(0);
        state.wall = state.wall.saturating_add(by);
        state.monotonic = state.monotonic.saturating_add(by);
    }

    /// The machine slept for `ms`: wall time jumps, and every timer is due as late as it was.
    pub fn jump(&self, ms: i64) {
        let mut state = self.state();
        state.wall = state.wall.saturating_add(ms.max(0));
    }

    /// Ends every wait due by now, earliest first. How many ended.
    pub fn fire_due(&self) -> usize {
        let due = {
            let mut state = self.state();
            let after = (state.monotonic.saturating_add(1), 0);
            let later = state.timers.split_off(&after);
            let due = std::mem::replace(&mut state.timers, later);
            let fired = due.values().filter(|timer| !timer.is_closed()).count();
            state.fired = state.fired.saturating_add(fired as u64);
            due
        };
        // Outside the lock: a waker may run whoever was waiting, which may set another timer.
        let mut ended = 0;
        for (_, timer) in due {
            if timer.send(()).is_ok() {
                ended += 1;
            }
        }
        ended
    }

    /// When the next wait still wanted ends, in wall time; `None` when nothing waits.
    pub fn next_due(&self) -> Option<i64> {
        let mut state = self.state();
        state.timers.retain(|_, timer| !timer.is_closed());
        let (due, _) = state.timers.keys().next().copied()?;
        Some(
            state
                .wall
                .saturating_add(due.saturating_sub(state.monotonic)),
        )
    }

    /// How many waits have ended so far: activity, for the harness's quiescence.
    pub fn fired(&self) -> u64 {
        self.state().fired
    }
}

impl Clock for VirtualTime {
    fn now_ms(&self) -> i64 {
        self.state().wall
    }
}

impl Timers for VirtualTime {
    fn sleep(&self, ms: u64) -> Sleep {
        let (timer, ended) = oneshot::channel();
        {
            let mut state = self.state();
            let due = state
                .monotonic
                .saturating_add(i64::try_from(ms).unwrap_or(i64::MAX));
            let order = state.next;
            state.next = state.next.saturating_add(1);
            state.timers.insert((due, order), timer);
        }
        Box::pin(async move {
            // A time that is gone ends every wait rather than holding it for ever.
            let _ = ended.await;
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[tokio::test]
    async fn a_virtual_wait_ends_only_once_time_has_moved_and_it_is_fired() {
        let time = Arc::new(VirtualTime::new(1_000));
        assert_eq!(time.next_due(), None);
        let ended = Arc::new(AtomicUsize::new(0));
        let waits: Vec<_> = [500_u64, 100, 100]
            .into_iter()
            .map(|ms| {
                let sleep = time.sleep(ms);
                let ended = Arc::clone(&ended);
                tokio::spawn(async move {
                    sleep.await;
                    ended.fetch_add(1, Ordering::SeqCst);
                    ms
                })
            })
            .collect();
        assert_eq!(time.next_due(), Some(1_100));
        time.advance_to(1_099);
        assert_eq!(time.fire_due(), 0);
        time.advance_to(1_100);
        assert_eq!(time.now_ms(), 1_100);
        assert_eq!(
            time.fire_due(),
            2,
            "both due at 100, and not the one at 500"
        );
        assert_eq!(time.next_due(), Some(1_500));
        time.advance_to(10);
        assert_eq!(time.now_ms(), 1_100, "time never goes back");
        time.advance_to(2_000);
        assert_eq!(time.fire_due(), 1);
        for wait in waits {
            assert!(wait.await.is_ok());
        }
        assert_eq!(ended.load(Ordering::SeqCst), 3);
        assert_eq!(time.fired(), 3);
        assert_eq!(time.next_due(), None);
    }

    #[test]
    fn a_sleep_of_the_machine_moves_wall_time_and_not_when_a_timer_is_due() {
        let time = VirtualTime::new(0);
        let _wait = time.sleep(60_000);
        time.jump(3_600_000);
        assert_eq!(time.now_ms(), 3_600_000);
        assert_eq!(time.next_due(), Some(3_660_000), "still a minute away");
        assert_eq!(time.fire_due(), 0);
    }

    #[test]
    fn a_wait_dropped_is_a_timer_cleared() {
        let time = VirtualTime::new(0);
        let wait = time.sleep(10);
        let kept = time.sleep(20);
        drop(wait);
        assert_eq!(time.next_due(), Some(20));
        time.advance_to(30);
        assert_eq!(time.fire_due(), 1);
        assert_eq!(time.fired(), 1);
        drop(kept);
    }

    #[tokio::test]
    async fn tokio_timers_wait_in_real_time() {
        let started = std::time::Instant::now();
        TokioTimers.sleep(5).await;
        assert!(started.elapsed() >= Duration::from_millis(5));
    }
}
