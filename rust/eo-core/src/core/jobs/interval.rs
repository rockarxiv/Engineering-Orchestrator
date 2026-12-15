//! One interval loop (`schedule/interval.ts`, EO-303), on the core's actor: a tick at launch, a
//! tick every interval after, one tick at a time, and a kick that ticks now — dropped while a tick
//! is in flight, as the TypeScript drops it.
//!
//! The timer is the core's ([`Timers`]): tokio's in the shell, which is monotonic and stops while
//! the machine sleeps as Node's does, and the harness's virtual time in `eo-core-host`. It only
//! *schedules* a look. What a tick decides is read from the wall [`crate::core::Clock`]
//! inside the tick (rust/CORE.md §4, "Sleep/wake").

use std::cell::Cell;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use crate::core::actor::Busy;
use crate::core::timers::Timers;

/// What one tick is: made afresh each time the loop ticks.
pub type Tick = Rc<dyn Fn() -> Pin<Box<dyn Future<Output = ()>>>>;

/// What says the core is doing something while a tick runs (`Core::busy`), so the harness does
/// not observe halfway through one; `None` once the core is gone.
pub type Doing = Rc<dyn Fn() -> Option<Busy>>;

/// A running loop.
pub struct IntervalLoop {
    running: Cell<bool>,
    stopped: Cell<bool>,
    tick: Tick,
    doing: Doing,
    timer: Cell<Option<tokio::task::AbortHandle>>,
}

impl IntervalLoop {
    /// `startInterval({ tick, readIntervalMs, runAtLaunch: true })`. Must be called inside the
    /// `LocalSet` the core runs on.
    pub fn start(
        tick: Tick,
        interval: Duration,
        timers: Arc<dyn Timers>,
        doing: Doing,
    ) -> Rc<Self> {
        Self::begin(tick, interval, timers, doing, true)
    }

    /// `setInterval(tick, interval)` held to one tick at a time (`startOutboxDrain`): the same
    /// loop with no tick at launch.
    pub fn every(
        tick: Tick,
        interval: Duration,
        timers: Arc<dyn Timers>,
        doing: Doing,
    ) -> Rc<Self> {
        Self::begin(tick, interval, timers, doing, false)
    }

    fn begin(
        tick: Tick,
        interval: Duration,
        timers: Arc<dyn Timers>,
        doing: Doing,
        at_launch: bool,
    ) -> Rc<Self> {
        let interval = u64::try_from(interval.as_millis())
            .unwrap_or(u64::MAX)
            .max(1);
        let looped = Rc::new(Self {
            running: Cell::new(false),
            stopped: Cell::new(false),
            tick,
            doing,
            timer: Cell::new(None),
        });
        if at_launch {
            looped.kick();
        }
        let timed = Rc::downgrade(&looped);
        let timer = tokio::task::spawn_local(async move {
            loop {
                timers.sleep(interval).await;
                let Some(looped) = timed.upgrade() else {
                    break;
                };
                if looped.stopped.get() {
                    break;
                }
                // From the start of the tick, not its end: the cadence is the timer's.
                looped.kick();
            }
        });
        looped.timer.set(Some(timer.abort_handle()));
        looped
    }

    /// Ticks now, unless a tick is in flight or the loop has stopped.
    pub fn kick(self: &Rc<Self>) {
        if self.stopped.get() || self.running.get() {
            return;
        }
        self.running.set(true);
        let looped = Rc::clone(self);
        let doing = (self.doing)();
        let tick = (self.tick)();
        tokio::task::spawn_local(async move {
            tick.await;
            looped.running.set(false);
            drop(doing);
        });
    }

    /// Stops the timer. A tick in flight is left to finish.
    pub fn stop(&self) {
        self.stopped.set(true);
        if let Some(timer) = self.timer.take() {
            timer.abort();
        }
    }

    pub fn running(&self) -> bool {
        self.running.get()
    }
}
