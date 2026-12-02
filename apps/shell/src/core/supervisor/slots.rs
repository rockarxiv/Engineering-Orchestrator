//! The one owner of concurrency (invariant 10, rust/W7D.md "Risks"): every claim this device holds,
//! every run it drives to its end, and every global slot a side call or a quiet chat's review
//! takes, counted in one place so the tick, the side calls and the consolidator ask the same
//! question and get the same answer.
//!
//! `createRunSupervisor`'s `heldLeases`, `drivenRuns`, `slotsOfFinishingRuns`, `slotsOfRuns` and
//! `capacityFor` (`runSupervisor.ts:2156-2230`, `:10895`). The caps themselves are the guards'
//! (`limits`), passed through untouched; the system agent's exception (EO-616) is the
//! scheduler's `uncappedRoles` and the record's, never a count kept here: its runs still count.

use std::cell::RefCell;
use std::rc::Rc;

use serde_json::Value;

use super::side_call_slots::SideCallSlots;
use crate::core::store::{Outcome, Store, runs};

/// What the quiet chats' review (S10b) holds of the global limit.
pub type QuietChatSlots = Rc<dyn Fn() -> i64>;

/// The slots, held in one place.
pub struct Slots {
    /// `heldLeases`: the claims this device works under, by item, in the order taken.
    held_leases: RefCell<Vec<(String, Value)>>,
    /// `drivenRuns`: every run this process is driving to its end, with its item.
    driven_runs: RefCell<Vec<(String, String)>>,
    /// `sideCallSlots`: the global slots side calls hold or wait for (EO-477).
    side_calls: RefCell<Option<Rc<SideCallSlots>>>,
    /// `slotsOfQuietChatReviews`.
    quiet_chats: RefCell<Option<QuietChatSlots>>,
}

impl Default for Slots {
    fn default() -> Self {
        Self::new()
    }
}

impl Slots {
    pub fn new() -> Self {
        Self {
            held_leases: RefCell::new(Vec::new()),
            driven_runs: RefCell::new(Vec::new()),
            side_calls: RefCell::new(None),
            quiet_chats: RefCell::new(None),
        }
    }

    /// The side calls' slots, once made (they ask [`Slots::slots_of_runs`] back).
    pub fn set_side_calls(&self, slots: Rc<SideCallSlots>) {
        *self.side_calls.borrow_mut() = Some(slots);
    }

    /// The quiet chats' review's slots.
    pub fn set_quiet_chats(&self, slots: QuietChatSlots) {
        *self.quiet_chats.borrow_mut() = Some(slots);
    }

    // ── heldLeases ──

    /// `device.adopt(lease)`.
    pub fn adopt(&self, lease: Value) {
        let item_id = item_of(&lease);
        let mut held = self.held_leases.borrow_mut();
        match held.iter_mut().find(|(item, _)| *item == item_id) {
            Some(entry) => entry.1 = lease,
            None => held.push((item_id, lease)),
        }
    }

    /// `heldLeases.delete(itemId)`.
    pub fn forget_lease(&self, item_id: &str) {
        self.held_leases
            .borrow_mut()
            .retain(|(item, _)| item != item_id);
    }

    /// `heldLeases.get(itemId)?.grantedAt`.
    pub fn lease_granted_at(&self, item_id: &str) -> Option<f64> {
        self.held_leases
            .borrow()
            .iter()
            .find(|(item, _)| item == item_id)
            .and_then(|(_, lease)| lease.get("grantedAt").and_then(Value::as_f64))
    }

    /// `heldLeases.has(itemId)`.
    pub fn holds(&self, item_id: &str) -> bool {
        self.held_leases
            .borrow()
            .iter()
            .any(|(item, _)| item == item_id)
    }

    /// `[...heldLeases.keys()]`.
    pub fn held_items(&self) -> Vec<String> {
        self.held_leases
            .borrow()
            .iter()
            .map(|(item, _)| item.clone())
            .collect()
    }

    /// `heldLeases.size`.
    pub fn lease_count(&self) -> i64 {
        self.held_leases.borrow().len() as i64
    }

    /// `renewClaims`' bookkeeping: the leases the record says still stand replace the held ones,
    /// and every other is let go.
    pub fn standing(&self, held: &[Value]) {
        for lease in held {
            self.adopt(lease.clone());
        }
        let standing: Vec<String> = held.iter().map(item_of).collect();
        self.held_leases
            .borrow_mut()
            .retain(|(item, _)| standing.contains(item));
    }

    // ── drivenRuns ──

    /// `drivenRuns.set(runId, itemId)`.
    pub fn drive(&self, run_id: &str, item_id: &str) {
        let mut driven = self.driven_runs.borrow_mut();
        if !driven.iter().any(|(run, _)| run == run_id) {
            driven.push((run_id.to_owned(), item_id.to_owned()));
        }
    }

    /// `drivenRuns.delete(runId)`.
    pub fn driven(&self, run_id: &str) {
        self.driven_runs
            .borrow_mut()
            .retain(|(run, _)| run != run_id);
    }

    /// `drivenRuns.has(runId)`.
    pub fn drives(&self, run_id: &str) -> bool {
        self.driven_runs
            .borrow()
            .iter()
            .any(|(run, _)| run == run_id)
    }

    // ── The counts ──

    /// `slotsOfFinishingRuns()`: runs past their terminal row (extracting, reviewing) that no
    /// lease counts, and the quiet chats' reviews.
    pub fn slots_of_finishing_runs(&self, store: &Store) -> Outcome<i64> {
        let mut count = self
            .quiet_chats
            .borrow()
            .as_ref()
            .map_or(0, |slots| slots());
        let driven = self.driven_runs.borrow().clone();
        for (run_id, item_id) in driven {
            if self.holds(&item_id) {
                continue;
            }
            let status = runs::get_run(store, &run_id)?
                .and_then(|run| run.get("status").and_then(Value::as_str).map(str::to_owned));
            match status.as_deref() {
                None | Some("queued" | "running") => continue,
                Some(_) => count += 1,
            }
        }
        Ok(count)
    }

    /// `slotsOfRuns()`: every queued or running run, the leases with no such row yet, and the
    /// finishing runs — each counted once (EO-508).
    pub fn slots_of_runs(&self, store: &Store) -> Outcome<i64> {
        let active = runs::list_active_runs(store)?;
        let active = active.as_array().cloned().unwrap_or_default();
        let with_run: Vec<&str> = active
            .iter()
            .filter_map(|run| run.get("itemId").and_then(Value::as_str))
            .collect();
        let leased_without_run = self
            .held_leases
            .borrow()
            .iter()
            .filter(|(item, _)| !with_run.contains(&item.as_str()))
            .count() as i64;
        Ok(active.len() as i64 + leased_without_run + self.slots_of_finishing_runs(store)?)
    }

    /// `sideCallSlots.reserved()`.
    pub fn side_calls_reserved(&self) -> i64 {
        self.side_calls
            .borrow()
            .as_ref()
            .map_or(0, |slots| slots.reserved())
    }

    /// `sideCallSlots.poke()`.
    pub fn poke(&self) {
        let slots = self.side_calls.borrow().clone();
        if let Some(slots) = slots {
            slots.poke();
        }
    }

    /// The tick's `reservedSlots`: side calls' slots and the finishing runs no lease counts.
    pub fn reserved_slots(&self, store: &Store) -> Outcome<i64> {
        Ok(self.side_calls_reserved() + self.slots_of_finishing_runs(store)?)
    }

    /// `capacityFor(input)`: the global cap less what this device holds — its leases, the side
    /// calls' slots, the finishing runs. `None` where this process is not a device: it asks for
    /// nothing, and still asks, since the record's sweep lives in the ask.
    pub fn capacity_for(
        &self,
        store: &Store,
        global_concurrency: i64,
        dispatches: bool,
    ) -> Outcome<Option<i64>> {
        if !dispatches {
            return Ok(None);
        }
        let used = self.lease_count()
            + self.side_calls_reserved()
            + self.slots_of_finishing_runs(store)?;
        Ok(Some((global_concurrency - used).max(0)))
    }
}

fn item_of(lease: &Value) -> String {
    lease
        .get("itemId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}
