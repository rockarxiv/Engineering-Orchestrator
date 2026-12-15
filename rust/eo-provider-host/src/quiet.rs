//! Whether the host has work in flight that nothing outside it can see: what the scenario
//! harness asks before it calls the system quiet (rust/CORE.md §3.1, PROTOCOL.md `quiet`), as it
//! asks the core host. A CLI starting and answering `initialize`, a turn whose CLI has exited and
//! that is ending its processes, and the lines written so far.

use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};

static BUSY: AtomicI64 = AtomicI64::new(0);
static LINES: AtomicU64 = AtomicU64::new(0);

/// Work the host holds for as long as this lives.
pub struct Busy(());

impl Busy {
    pub fn start() -> Self {
        BUSY.fetch_add(1, Ordering::SeqCst);
        Self(())
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        BUSY.fetch_sub(1, Ordering::SeqCst);
    }
}

/// One more line written to Node.
pub fn wrote() {
    LINES.fetch_add(1, Ordering::SeqCst);
}

/// The work held, and how many lines have been written.
pub fn now() -> (i64, u64) {
    (BUSY.load(Ordering::SeqCst), LINES.load(Ordering::SeqCst))
}
