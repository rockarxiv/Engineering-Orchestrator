//! `uuidv7()`, injected (rust/CORE.md, rule 5).
//!
//! The TypeScript mints every id through `@eo/core`'s `uuidv7` (`packages/core/src/uuid.ts`):
//! lowercase, hyphenated, and ordered by creation within one process, since several queries
//! break a tie on `(timestamp, id)`. [`Uuidv7`] is that, from the uuid crate's shared v7
//! context, which keeps the same promise. [`Sequential`] is the harness's (CORE.md §3.2): the
//! [`Clock`]'s time and a counter, so a scenario mints the same ids on every run.
//!
//! The ported writes' `write::new_id()` is [`uuidv7`], so the core and the writes mint alike.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use super::clock::Clock;

/// Where fresh ids come from.
pub trait Ids: Send + Sync {
    /// A fresh UUIDv7, as `uuidv7()` spells one.
    fn new_id(&self) -> String;
}

/// The process's UUIDv7s, ordered by creation.
pub struct Uuidv7;

impl Ids for Uuidv7 {
    fn new_id(&self) -> String {
        uuidv7()
    }
}

/// A fresh UUIDv7 from the wall clock: what `uuidv7()` answers.
pub fn uuidv7() -> String {
    uuid::Uuid::now_v7().to_string()
}

/// Deterministic UUIDv7s: the clock's millisecond and a counter in place of the random bits.
/// Two runs that read the same clock mint the same ids, and each sorts after the one before
/// while the clock does not go back.
pub struct Sequential {
    clock: Arc<dyn Clock>,
    counter: AtomicU64,
}

impl Sequential {
    pub fn new(clock: Arc<dyn Clock>) -> Self {
        Self {
            clock,
            counter: AtomicU64::new(0),
        }
    }
}

impl Ids for Sequential {
    fn new_id(&self) -> String {
        let count = self.counter.fetch_add(1, Ordering::SeqCst) + 1;
        let millis = u64::try_from(self.clock.now_ms()).unwrap_or(0);
        let mut bytes = [0u8; 10];
        bytes[2..].copy_from_slice(&count.to_be_bytes());
        uuid::Builder::from_unix_timestamp_millis(millis, &bytes)
            .into_uuid()
            .to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::clock::ManualClock;

    fn is_v7(id: &str) -> bool {
        uuid::Uuid::parse_str(id).is_ok_and(|parsed| parsed.get_version_num() == 7)
            && id == id.to_lowercase()
            && id.len() == 36
    }

    #[test]
    fn the_process_mints_ordered_lowercase_uuidv7s() {
        let ids: Vec<String> = (0..64).map(|_| Uuidv7.new_id()).collect();
        assert!(ids.iter().all(|id| is_v7(id)));
        let mut sorted = ids.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted, ids, "unique, and in the order they were made");
    }

    #[test]
    fn sequential_ids_follow_the_clock_and_repeat_run_to_run() {
        let run = || {
            let clock = Arc::new(ManualClock::new(1_700_000_000_000));
            let ids = Sequential::new(Arc::clone(&clock) as Arc<dyn Clock>);
            let first = ids.new_id();
            let second = ids.new_id();
            clock.advance(5);
            let third = ids.new_id();
            vec![first, second, third]
        };
        let once = run();
        assert_eq!(once, run());
        assert!(once.iter().all(|id| is_v7(id)));
        assert!(once[0] < once[1] && once[1] < once[2]);
        let millis = |id: &str| {
            uuid::Uuid::parse_str(id)
                .ok()
                .and_then(|parsed| parsed.get_timestamp())
                .map(|stamp| stamp.to_unix().0 * 1_000 + u64::from(stamp.to_unix().1 / 1_000_000))
        };
        assert_eq!(millis(&once[0]), Some(1_700_000_000_000));
        assert_eq!(millis(&once[2]), Some(1_700_000_000_005));
    }
}
