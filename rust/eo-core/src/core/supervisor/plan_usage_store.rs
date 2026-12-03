//! `planUsage/store.ts`: the latest plan usage reading per backend and window (EO-896), kept in
//! this process's memory and nowhere else. A run's or side call's reading sets the status and
//! never the share (EO-938); a read sets both, and a read asked before a window's newer reading
//! arrived says less than it (EO-920).
//!
//! `quotaResetAt`, `isUnnamedWindow` and `shownPlanWindow` are the gated ports' (CORE.md rule 6).
//! A window keeps the place a JavaScript `Map` gives it: where it was first set, and at the end
//! once it has been deleted and set again.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use serde_json::{Map, Value, json};

use crate::core::clock::Clock;

/// A change's listener: the backend it was a change to, and the mark its readings were taken at.
pub type Listener = Rc<dyn Fn(&str, u64)>;

/// `emitPush(channel, payload)`.
pub type Push = Rc<dyn Fn(&str, Value)>;

struct BackendState {
    limits_apply: bool,
    /// Each window's reading (`PlanUsageWindow`), in the `Map`'s order.
    windows: Vec<(String, Value)>,
    /// The mark each window's reading was taken at.
    taken_at: Vec<(String, u64)>,
}

impl BackendState {
    fn window(&self, window: &str) -> Option<&Value> {
        self.windows
            .iter()
            .find(|(name, _)| name == window)
            .map(|(_, reading)| reading)
    }

    fn taken(&self, window: &str) -> u64 {
        self.taken_at
            .iter()
            .find(|(name, _)| name == window)
            .map_or(0, |(_, at)| *at)
    }

    fn set_window(&mut self, window: &str, reading: Value) {
        match self.windows.iter_mut().find(|(name, _)| name == window) {
            Some((_, slot)) => *slot = reading,
            None => self.windows.push((window.to_owned(), reading)),
        }
    }

    fn set_taken(&mut self, window: &str, at: u64) {
        match self.taken_at.iter_mut().find(|(name, _)| name == window) {
            Some((_, slot)) => *slot = at,
            None => self.taken_at.push((window.to_owned(), at)),
        }
    }
}

fn refused(reading: &Value) -> bool {
    reading.get("status").and_then(Value::as_str) == Some("rejected")
        || reading
            .get("utilization")
            .and_then(Value::as_f64)
            .unwrap_or(0.0)
            >= 100.0
}

fn unnamed(window: &str) -> bool {
    core_quota_rs::port::is_unnamed_window(window.to_owned()).unwrap_or(false)
}

/// `quotaResetAt(resetsAt, at)`: a number, or `null` for a time EO cannot believe.
fn reset_at(resets_at: Option<&Value>, at: f64) -> Value {
    let resets_at = resets_at.and_then(|value| match value {
        Value::Number(n) => n.as_f64(),
        _ => None,
    });
    core_quota_rs::port::quota_reset_at(resets_at, at).unwrap_or(Value::Null)
}

/// `createPlanUsageStore(now)`.
pub struct PlanUsageStore {
    clock: Arc<dyn Clock>,
    backends: RefCell<Vec<(String, BackendState)>>,
    listeners: RefCell<Vec<(u64, Listener)>>,
    next_listener: Cell<u64>,
    order: Cell<u64>,
}

impl PlanUsageStore {
    pub fn new(clock: Arc<dyn Clock>) -> Self {
        Self {
            clock,
            backends: RefCell::new(Vec::new()),
            listeners: RefCell::new(Vec::new()),
            next_listener: Cell::new(0),
            order: Cell::new(0),
        }
    }

    /// A point in the order readings reach this store, later than every one before it.
    pub fn mark(&self) -> u64 {
        let next = self.order.get() + 1;
        self.order.set(next);
        next
    }

    fn with_backend<T>(&self, provider: &str, work: impl FnOnce(&mut BackendState) -> T) -> T {
        let mut backends = self.backends.borrow_mut();
        let at = match backends.iter().position(|(name, _)| name == provider) {
            Some(at) => at,
            None => {
                backends.push((
                    provider.to_owned(),
                    BackendState {
                        limits_apply: true,
                        windows: Vec::new(),
                        taken_at: Vec::new(),
                    },
                ));
                backends.len() - 1
            }
        };
        work(&mut backends[at].1)
    }

    /// Drops the backend's refusals on windows it did not name, taken before `before`.
    fn clear_unnamed_refusals(state: &mut BackendState, before: u64) -> bool {
        let gone: Vec<String> = state
            .windows
            .iter()
            .filter(|(window, reading)| {
                unnamed(window) && refused(reading) && state.taken(window) < before
            })
            .map(|(window, _)| window.clone())
            .collect();
        state.windows.retain(|(window, _)| !gone.contains(window));
        state.taken_at.retain(|(window, _)| !gone.contains(window));
        !gone.is_empty()
    }

    /// `take(event, at, takenAt, fromRun)`.
    fn take(state: &mut BackendState, event: &Value, at: f64, taken_at: u64, from_run: bool) {
        let window = event
            .get("window")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        if state.taken(&window) > taken_at {
            return;
        }
        if !refused(event) {
            Self::clear_unnamed_refusals(state, taken_at);
        }
        let previous = state.window(&window).cloned();
        let resets_at = reset_at(event.get("resetsAt"), at);
        let previous_resets = previous.as_ref().map(|p| p["resetsAt"].clone());
        let previous_stands = previous_resets
            .as_ref()
            .is_some_and(|resets| resets.is_null() || resets.as_f64().is_some_and(|r| r > at));
        let previous_refused = previous.as_ref().is_some_and(refused);
        let status = event.get("status").cloned().unwrap_or(Value::Null);
        let rejected = status.as_str() == Some("rejected");
        let carried = previous_stands && !(previous_refused && !rejected);
        let carried_share = if carried {
            previous
                .as_ref()
                .map_or(Value::Null, |p| p["utilization"].clone())
        } else {
            Value::Null
        };
        let share = if from_run {
            if rejected { Value::Null } else { carried_share }
        } else {
            match event.get("utilization") {
                Some(Value::Null) | None => carried_share,
                Some(value) => value.clone(),
            }
        };
        let resets = if resets_at.is_null() {
            if carried && event.get("resetsAt").is_none() {
                previous_resets.unwrap_or(Value::Null)
            } else {
                Value::Null
            }
        } else {
            resets_at
        };
        let mut reading = Map::new();
        reading.insert("window".into(), Value::String(window.clone()));
        reading.insert("utilization".into(), share);
        reading.insert("status".into(), status);
        reading.insert("resetsAt".into(), resets);
        reading.insert("readAt".into(), eo_js::number_value(at));
        state.set_window(&window, Value::Object(reading));
        state.set_taken(&window, taken_at);
    }

    fn changed(&self, provider: &str, taken_at: u64) {
        let listeners: Vec<Listener> = self
            .listeners
            .borrow()
            .iter()
            .map(|(_, listener)| Rc::clone(listener))
            .collect();
        for listener in listeners {
            // A listener is a doorbell; one that fails must not keep the reading from the others.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                listener(provider, taken_at);
            }));
        }
    }

    #[expect(clippy::cast_precision_loss, reason = "a wall time in milliseconds")]
    fn now(&self) -> f64 {
        self.clock.now_ms() as f64
    }

    /// One reading (a `QuotaEvent`), from a run or a side call: its status, never its share.
    pub fn record(&self, event: &Value) {
        let taken_at = self.mark();
        let at = self.now();
        let provider = event
            .get("provider")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        self.with_backend(&provider, |state| {
            Self::take(state, event, at, taken_at, true);
        });
        self.changed(&provider, taken_at);
    }

    /// One read's answer for a backend (`{ limitsApply, readings }`), asked at `asked_at` (a mark
    /// taken before the read was asked), or now.
    pub fn record_read(&self, provider: &str, answer: &Value, asked_at: Option<u64>) {
        let asked_at = asked_at.unwrap_or_else(|| self.mark());
        let at = self.now();
        let limits_apply = answer
            .get("limitsApply")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let readings = answer
            .get("readings")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        self.with_backend(provider, |state| {
            state.limits_apply = limits_apply;
            for event in readings {
                let mut event = event;
                if let Some(fields) = event.as_object_mut() {
                    fields.insert("provider".into(), Value::String(provider.to_owned()));
                }
                Self::take(state, &event, at, asked_at, false);
            }
        });
        self.changed(provider, asked_at);
    }

    /// The backend's plan-limit hold on this device has lifted (EO-920).
    pub fn limit_lifted(&self, provider: &str) {
        let taken_at = self.mark();
        let cleared = {
            let mut backends = self.backends.borrow_mut();
            backends
                .iter_mut()
                .find(|(name, _)| name == provider)
                .is_some_and(|(_, state)| Self::clear_unnamed_refusals(state, taken_at))
        };
        if cleared {
            self.changed(provider, taken_at);
        }
    }

    /// Whether every window held for the backend is allowed and below 100% at `at`.
    pub fn allowed(&self, provider: &str, at: f64) -> bool {
        let backends = self.backends.borrow();
        let Some((_, state)) = backends.iter().find(|(name, _)| name == provider) else {
            return false;
        };
        !state.windows.is_empty()
            && state.windows.iter().all(|(_, reading)| {
                let shown = core_planusage_rs::port::shown_plan_window(reading.clone(), at)
                    .unwrap_or(Value::Null);
                shown["refused"] != Value::Bool(true)
                    && (shown["percent"].is_null()
                        || shown["percent"].as_f64().is_some_and(|p| p < 100.0))
            })
    }

    /// `view()`: what `planUsage:get` answers.
    pub fn view(&self) -> Value {
        let backends = self.backends.borrow();
        json!({
            "backends": backends
                .iter()
                .map(|(provider, state)| json!({
                    "provider": provider,
                    "limitsApply": state.limits_apply,
                    "windows": state.windows.iter().map(|(_, reading)| reading.clone()).collect::<Vec<_>>(),
                }))
                .collect::<Vec<_>>(),
        })
    }

    /// Called after every change; returns what unsubscribes it (pass to [`Self::unsubscribe`]).
    pub fn on_change(&self, listener: Listener) -> u64 {
        let id = self.next_listener.get() + 1;
        self.next_listener.set(id);
        self.listeners.borrow_mut().push((id, listener));
        id
    }

    pub fn unsubscribe(&self, id: u64) -> bool {
        let mut listeners = self.listeners.borrow_mut();
        let before = listeners.len();
        listeners.retain(|(each, _)| *each != id);
        listeners.len() != before
    }

    /// This process's store rings `planUsage:changed` on every change, so an open rail asks again.
    pub fn push_changes(&self, push: Push) -> u64 {
        self.on_change(Rc::new(move |_, _| push("planUsage:changed", json!({}))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::clock::ManualClock;

    #[test]
    fn a_runs_refusal_is_drawn_full_and_a_read_sets_the_share() {
        let clock = Arc::new(ManualClock::new(1_000_000));
        let store = PlanUsageStore::new(Arc::clone(&clock) as Arc<dyn Clock>);
        store.record_read(
            "claude",
            &json!({ "limitsApply": true, "readings": [{ "type": "quota", "window": "five_hour", "utilization": 40, "status": "allowed" }] }),
            None,
        );
        assert!(store.allowed("claude", 1_000_000.0));
        store.record(&json!({ "type": "quota", "provider": "claude", "window": "five_hour", "utilization": 0.9, "status": "rejected" }));
        assert!(!store.allowed("claude", 1_000_000.0));
        assert_eq!(
            store.view()["backends"][0]["windows"][0]["utilization"],
            Value::Null
        );
    }
}
