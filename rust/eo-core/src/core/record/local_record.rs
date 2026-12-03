//! `record/localRecord.ts`: the record where it is in this process — the store it writes, the
//! local leases it grants, and the scheduler it runs.
//!
//! The pick is `tick` (W7b's `eo-engine`) over the input the supervisor built
//! (`supervisor::build_tick_input`), filtered to the items no live lease holds; the grant comes
//! with the offer, so an item offered is an item claimed. Concurrency is the caller's capacity:
//! the record stops offering once that many are offered, except to a role no cap holds
//! (`uncappedRoles`, EO-616, invariant 10's one exception).
//!
//! The methods a device asks that only a record elsewhere answers differently (the module's item
//! creation, a dependency change, a message, a memory write, the template updates) are the
//! TypeScript's still: nothing on the spine's path asks them of a local record in Rust yet.

use eo_engine::scheduler;
use serde_json::{Value, json};

use crate::core::store::{Outcome, Store, Thrown, comments, leases, run_events, transitions};
use crate::core::supervisor::build_tick_input::{PackScheduling, tick_input};

/// `DEFAULT_LEASE_TTL_MS`: how long a claim stands without being renewed.
pub const DEFAULT_LEASE_TTL_MS: i64 = 5 * 60_000;

/// `POLICY_KEY`: the organisation's published policy (`policy/policy.ts`).
pub const POLICY_KEY: &str = "policy.published";

/// `DEFAULT_JOB_RUNS_ON`.
pub const DEFAULT_JOB_RUNS_ON: &str = "device";

/// `OfferWorkInput`: who asks, for how many, from what input.
pub struct OfferWork<'a> {
    pub device_id: &'a str,
    /// `null` from a process that is not a device: the sweep still runs, nothing is offered.
    pub capacity: Option<i64>,
    /// `buildTickInput`'s answer, as JSON.
    pub tick_input: Value,
    pub scheduling: PackScheduling<'a>,
    pub runs_on: &'a str,
    pub at: Option<i64>,
}

/// What a person's daily allowance says of an item about to be offered
/// (`overPersonBudgetForItem` with `parkForPersonBudget`): S9's, asked only where the
/// organisation's policy sets a per-person budget at all.
pub type PersonBudget<'a> = &'a dyn Fn(&str, i64) -> Outcome<bool>;

/// `createLocalRecord(db, { leaseTtlMs })`.
pub struct LocalRecord {
    ttl_ms: i64,
}

impl Default for LocalRecord {
    fn default() -> Self {
        Self::new(DEFAULT_LEASE_TTL_MS)
    }
}

fn text<'v>(value: &'v Value, key: &str) -> &'v str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

impl LocalRecord {
    pub fn new(ttl_ms: i64) -> Self {
        Self { ttl_ms }
    }

    /// `releaseExpired(at)`: each lease nobody renewed, released, with a comment naming the device
    /// that held it (invariant 8).
    pub fn release_expired(&self, store: &Store, at: i64) -> Outcome<Vec<Value>> {
        let expired = leases::list_expired_leases(store, &json!(at))?;
        let expired = expired.as_array().cloned().unwrap_or_default();
        for lease in &expired {
            leases::release_lease(store, text(lease, "itemId"), text(lease, "deviceId"))?;
            comments::post_comment(
                store,
                &json!({
                    "itemId": text(lease, "itemId"),
                    "author": { "type": "engine" },
                    "body": format!(
                        "Device \"{}\" claimed this work and then stopped saying it was still on it, so the claim has expired. EO has released it, and this work can be picked up again.",
                        text(lease, "deviceId")
                    ),
                }),
            )?;
        }
        Ok(expired)
    }

    /// `tick(at)`: one housekeeping pass.
    pub fn tick(&self, store: &Store, at: i64) -> Outcome<Vec<Value>> {
        self.release_expired(store, at)
    }

    /// `pick(input, at)`: the scheduler's dispatches, less those a live lease holds.
    pub fn pick(
        &self,
        store: &Store,
        raw: &Value,
        scheduling: PackScheduling<'_>,
        at: i64,
    ) -> Outcome<Vec<Value>> {
        let input = tick_input(raw, scheduling)?;
        let dispatches = scheduler::tick(&input).map_err(Thrown)?;
        let dispatches =
            serde_json::to_value(dispatches).map_err(|error| Thrown(error.to_string()))?;
        let mut picked = Vec::new();
        for dispatch in dispatches.as_array().cloned().unwrap_or_default() {
            let item_id = dispatch
                .get("item")
                .map(|item| text(item, "id"))
                .unwrap_or_default();
            let lease = leases::lease_for(store, item_id)?;
            let free = lease.is_null()
                || lease
                    .get("expiresAt")
                    .and_then(Value::as_f64)
                    .is_some_and(|expires| expires <= at as f64);
            if free {
                picked.push(dispatch);
            }
        }
        Ok(picked)
    }

    /// `claim(itemId, deviceId)`.
    pub fn claim(&self, store: &Store, item_id: &str, device_id: &str) -> Outcome<Value> {
        leases::grant_lease(
            store,
            &json!({ "itemId": item_id, "deviceId": device_id, "now": store.now(), "ttlMs": self.ttl_ms }),
        )
    }

    /// `placed(input)`: the items a job put on the other kind of machine, held out of the pick.
    fn placed(&self, store: &Store, input: &OfferWork<'_>) -> Outcome<Value> {
        let on_the_server = server_placed_item_ids(store)?;
        if input.runs_on == "device" && on_the_server.is_empty() {
            return Ok(input.tick_input.clone());
        }
        let elsewhere = |item_id: &str| {
            let placed = on_the_server.iter().any(|placed| placed == item_id);
            if input.runs_on == "server" {
                !placed
            } else {
                placed
            }
        };
        let mut raw = input.tick_input.clone();
        let mut held: Vec<Value> = raw
            .get("heldItemIds")
            .and_then(|held| held.get("$set"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let items = raw
            .get("items")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for item in items {
            let id = text(&item, "id");
            if elsewhere(id) && !held.iter().any(|known| known.as_str() == Some(id)) {
                held.push(json!(id));
            }
        }
        if let Some(fields) = raw.as_object_mut() {
            fields.insert("heldItemIds".into(), json!({ "$set": held }));
        }
        Ok(raw)
    }

    /// `offerWork(input)`: the sweep, then what this device may run, each already leased to it.
    pub fn offer_work(
        &self,
        store: &Store,
        input: &OfferWork<'_>,
        person_budget: PersonBudget<'_>,
    ) -> Outcome<Vec<(Value, Value)>> {
        let at = input.at.unwrap_or_else(|| store.now());
        self.release_expired(store, at)?;
        let Some(capacity) = input.capacity else {
            return Ok(Vec::new());
        };
        let budgeted = has_person_budget(store)?;
        let uncapped: Vec<Value> = input
            .tick_input
            .get("uncappedRoles")
            .and_then(|roles| roles.get("$set"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let raw = self.placed(store, input)?;
        let mut offers = Vec::new();
        for dispatch in self.pick(store, &raw, input.scheduling, at)? {
            let role = dispatch.get("agent").and_then(|agent| agent.get("role"));
            let exempt = role.is_some_and(|role| uncapped.iter().any(|one| one == role));
            if offers.len() as i64 >= capacity && !exempt {
                continue;
            }
            let item_id = dispatch
                .get("item")
                .map(|item| text(item, "id"))
                .unwrap_or_default()
                .to_owned();
            if budgeted && person_budget(&item_id, at)? {
                continue;
            }
            let lease = self.claim(store, &item_id, input.device_id)?;
            if !lease.is_null() {
                offers.push((dispatch, lease));
            }
        }
        Ok(offers)
    }

    /// `renewClaims(deviceId, itemIds)`: the leases still this device's, extended.
    pub fn renew_claims(
        &self,
        store: &Store,
        device_id: &str,
        item_ids: &[String],
    ) -> Outcome<Vec<Value>> {
        let mut held = Vec::new();
        for item_id in item_ids {
            let standing = leases::lease_for(store, item_id)?;
            if standing.is_null() || text(&standing, "deviceId") != device_id {
                continue;
            }
            let renewed = leases::renew_lease(
                store,
                &json!({ "itemId": item_id, "deviceId": device_id, "now": store.now(), "ttlMs": self.ttl_ms }),
            )?;
            if !renewed.is_null() {
                held.push(renewed);
            }
        }
        Ok(held)
    }

    /// `releaseLease(lease)`.
    pub fn release_lease(&self, store: &Store, lease: &Value) -> Outcome<()> {
        leases::release_lease(store, text(lease, "itemId"), text(lease, "deviceId"))?;
        Ok(())
    }

    /// `releaseLeasesOf(deviceId, stillHeld)`.
    pub fn release_leases_of(
        &self,
        store: &Store,
        device_id: &str,
        still_held: &[String],
    ) -> Outcome<Value> {
        let held: Vec<Value> = still_held.iter().map(|id| json!(id)).collect();
        leases::release_device_leases(store, device_id, &held)
    }

    /// `applyTransition(command)`: `transitionItem`, the only writer of `items.step_id`
    /// (invariant 1).
    pub fn apply_transition(&self, store: &Store, command: &Value) -> Outcome<Value> {
        transitions::transition_item(store, command)
    }

    /// `appendRunEvent(runId, type, payload)`.
    pub fn append_run_event(
        &self,
        store: &Store,
        run_id: &str,
        kind: &str,
        payload: &Value,
    ) -> Outcome<()> {
        run_events::append_run_event(store, run_id, &json!(kind), payload)
    }

    /// `postComment(input)`.
    pub fn post_comment(&self, store: &Store, input: &Value) -> Outcome<Value> {
        comments::post_comment(store, input)
    }
}

/// `readPolicy(db).perPersonDailyBudgetCents !== null`: whether the organisation sets a person's
/// daily allowance at all. A policy that does not parse is no policy, as there.
fn has_person_budget(store: &Store) -> Outcome<bool> {
    let stored = store.read(|connection| {
        crate::core::repo::settings::get_setting(connection, POLICY_KEY, &Value::Null)
    })?;
    Ok(stored
        .get("perPersonDailyBudgetCents")
        .is_some_and(|cents| cents.is_number()))
}

/// `serverPlacedItemIds(db)`: the items of fired occurrences whose job runs on the server.
pub fn server_placed_item_ids(store: &Store) -> Outcome<Vec<String>> {
    store.read(|connection| {
        let mut statement = connection.prepare(
            "SELECT job_occurrences.item_id, jobs.runs_on FROM job_occurrences \
             INNER JOIN jobs ON jobs.id = job_occurrences.job_id WHERE job_occurrences.status = 'fired'",
        )?;
        let rows = statement.query_map([], |row| {
            Ok((row.get::<_, Option<String>>(0)?, row.get::<_, Option<String>>(1)?))
        })?;
        let mut placed = Vec::new();
        for row in rows {
            let (item_id, runs_on) = row?;
            let Some(item_id) = item_id else {
                continue;
            };
            let runs_on = match runs_on.as_deref() {
                Some(runs_on @ ("device" | "server")) => runs_on,
                _ => DEFAULT_JOB_RUNS_ON,
            };
            if runs_on == "server" && !placed.contains(&item_id) {
                placed.push(item_id);
            }
        }
        Ok(placed)
    })
}
