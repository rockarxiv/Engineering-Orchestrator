//! `changeAnnouncers.ts`: what the engine says when an item or a run changed (EO-557), one
//! coalescer per item and one per run, each on a 150 ms window ([`super::coalesce`]).
//!
//! The push goes wherever the core sends `emitPush` (`push`), and `onDomainChange` is called with
//! each push that goes out, uncoalesced here, as the TypeScript calls it.

use std::rc::Rc;
use std::sync::Arc;

use serde_json::{Value, json};

use super::coalesce::{CoalesceLatestPerKey, CoalescePerKey};
use crate::core::timers::Timers;

/// How long one item's or one run's pushes are collapsed for (`CHANGE_PUSH_WINDOW_MS`).
pub const CHANGE_PUSH_WINDOW_MS: u64 = 150;

/// `emitPush(channel, payload)`, as the core sends it.
pub type Push = Rc<dyn Fn(&str, Value)>;

/// What `createChangeAnnouncers` returns.
pub struct ChangeAnnouncers {
    item: CoalescePerKey,
    run: CoalesceLatestPerKey<(String, String)>,
}

impl ChangeAnnouncers {
    /// `createChangeAnnouncers(onDomainChange, windowMs)`. Made inside the core's `LocalSet`.
    pub fn new(
        push: Push,
        on_domain_change: Option<Rc<dyn Fn()>>,
        window_ms: u64,
        timers: Arc<dyn Timers>,
    ) -> Self {
        let (item_push, item_change) = (Rc::clone(&push), on_domain_change.clone());
        let item = CoalescePerKey::new(window_ms, Arc::clone(&timers), move |item_id| {
            item_push("items:changed", json!({ "itemId": item_id }));
            if let Some(changed) = &item_change {
                changed();
            }
        });
        let run = CoalesceLatestPerKey::new(
            window_ms,
            timers,
            move |run_id, (item_id, status): (String, String)| {
                push(
                    "runs:changed",
                    json!({ "runId": run_id, "itemId": item_id, "status": status }),
                );
                if let Some(changed) = &on_domain_change {
                    changed();
                }
            },
        );
        Self { item, run }
    }

    /// `announceItem(itemId)`.
    pub fn announce_item(&self, item_id: &str) {
        self.item.call(item_id);
    }

    /// `announceRun(runId, itemId, status)`: the sweep carries the newest status.
    pub fn announce_run(&self, run_id: &str, item_id: &str, status: &str) {
        self.run
            .call(run_id, (item_id.to_owned(), status.to_owned()));
    }
}
