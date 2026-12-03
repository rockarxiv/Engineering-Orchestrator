//! `itemLock.ts`: one run at a time per item (EO-132), as a synchronous test-and-set no await can
//! interleave with. In memory, owned by the supervisor, seeded by `reconcile()` at boot; never a
//! queue — an acquirer that loses is refused at once.
//!
//! `blockedByActiveRunRefusal` is the gated port's (`desktop-supervisor-rs`, CORE.md rule 6).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::future::Future;
use std::rc::Rc;

use serde_json::{Value, json};

use crate::core::store::{Outcome, Thrown};

/// The condition itself, said once (`ITEM_BUSY_REASON`).
pub const ITEM_BUSY_REASON: &str = "an agent is working on it right now";

#[derive(Default)]
struct Held {
    /// Item id to the token of whoever holds it.
    by_item: RefCell<HashMap<String, u64>>,
    next: Cell<u64>,
}

/// `createItemLock()`.
#[derive(Clone, Default)]
pub struct ItemLock {
    held: Rc<Held>,
}

/// The hold an acquire hands back (`ItemHold`): releasing it is idempotent, and it can only ever
/// release the claim it was handed. Not released on drop, as the TypeScript's closure is not.
#[derive(Clone)]
pub struct ItemHold {
    held: Rc<Held>,
    item_id: String,
    token: u64,
}

impl ItemHold {
    /// Gives the item back, unless someone else has claimed it since.
    pub fn release(&self) {
        let mut by_item = self.held.by_item.borrow_mut();
        if by_item.get(&self.item_id) == Some(&self.token) {
            by_item.remove(&self.item_id);
        }
    }
}

/// What [`ItemLock::run`] answers with (`ItemLockOutcome`).
#[derive(Debug, PartialEq)]
pub enum ItemLockOutcome<T> {
    Claimed(T),
    NotClaimed,
}

/// Releases on the way out of `run`, whatever the body did (the TypeScript's `finally`).
struct Releasing(ItemHold);

impl Drop for Releasing {
    fn drop(&mut self) {
        self.0.release();
    }
}

impl ItemLock {
    pub fn new() -> Self {
        Self::default()
    }

    /// Claims the item, or refuses: `None` when somebody else has it.
    pub fn acquire(&self, item_id: &str) -> Option<ItemHold> {
        let mut by_item = self.held.by_item.borrow_mut();
        if by_item.contains_key(item_id) {
            return None;
        }
        let token = self.held.next.get().wrapping_add(1);
        self.held.next.set(token);
        by_item.insert(item_id.to_owned(), token);
        Some(ItemHold {
            held: Rc::clone(&self.held),
            item_id: item_id.to_owned(),
            token,
        })
    }

    /// Is anything working on this item right now?
    pub fn is_held(&self, item_id: &str) -> bool {
        self.held.by_item.borrow().contains_key(item_id)
    }

    /// Claim, run, release — releasing whatever the body does, including failing. The body is not
    /// called when the item could not be claimed.
    pub async fn run<T, E, F, B>(&self, item_id: &str, body: B) -> Result<ItemLockOutcome<T>, E>
    where
        B: FnOnce() -> F,
        F: Future<Output = Result<T, E>>,
    {
        let Some(hold) = self.acquire(item_id) else {
            return Ok(ItemLockOutcome::NotClaimed);
        };
        let _releasing = Releasing(hold);
        body().await.map(ItemLockOutcome::Claimed)
    }
}

/// `blockedByActiveRunRefusal(action, interrupt?)`: the one refusal EO gives when something is
/// already working on an item. `interrupt` is `{ tool }`, or `None` for a caller with no way to
/// interrupt.
pub fn blocked_by_active_run_refusal(action: &str, interrupt: Option<&str>) -> Outcome<String> {
    let interrupt = interrupt.map_or_else(eo_js::undefined_value, |tool| json!({ "tool": tool }));
    desktop_supervisor_rs::port::blocked_by_active_run_refusal(action.to_owned(), interrupt)
        .map_err(Thrown)
}

/// The same, over the TypeScript's arguments as JSON (`interrupt` `undefined` or `{ tool }`).
pub fn blocked_by_active_run_refusal_of(action: &str, interrupt: &Value) -> Outcome<String> {
    desktop_supervisor_rs::port::blocked_by_active_run_refusal(action.to_owned(), interrupt.clone())
        .map_err(Thrown)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stale_hold_cannot_release_the_next_claim() {
        let lock = ItemLock::new();
        let first = lock.acquire("a").expect("free");
        assert!(lock.acquire("a").is_none());
        first.release();
        let second = lock.acquire("a").expect("free again");
        first.release();
        assert!(lock.is_held("a"));
        second.release();
        assert!(!lock.is_held("a"));
    }

    #[tokio::test]
    async fn a_body_that_fails_still_gives_the_item_back() {
        let lock = ItemLock::new();
        let failed: Result<ItemLockOutcome<()>, &str> = lock.run("a", || async { Err("no") }).await;
        assert_eq!(failed, Err("no"));
        assert!(!lock.is_held("a"));
        let _held = lock.acquire("a");
        let refused: Result<ItemLockOutcome<u8>, ()> =
            lock.run("a", || async { panic!("never called") }).await;
        assert_eq!(refused, Ok(ItemLockOutcome::NotClaimed));
    }

    #[test]
    fn the_refusal_reads_as_it_always_has() {
        assert_eq!(
            blocked_by_active_run_refusal("move the item", None).expect("words"),
            "EO did not move the item: an agent is working on it right now. Wait for the run to end and try again. Nothing has changed."
        );
    }
}
