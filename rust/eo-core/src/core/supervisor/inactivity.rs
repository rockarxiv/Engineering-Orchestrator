//! The inactivity guard (`runSupervisor.ts:11920-12029`, rust/W7D.md S9): what a run's events
//! say about whether its backend is still there (`noteActivity`), the watchdog's pass over the
//! runs in flight (`watchLiveRuns`), and the computer waking (`noteWake`).
//!
//! Silence is measured on the core's wall clock (`Clock`, through the store), from the later of a
//! run's last word and the last wake: time the computer spent asleep is nobody's. A pass that
//! comes later than the interval allows is itself a wake. A run with a call open is at work
//! however quiet it is. A run that goes on being silent after a wake is carried on in its own
//! thread (a restart on resume, interrupted by `sleep`); any other is stopped as the wall clock
//! stops one, parked with an escalation (invariant 8), but for the system agent's (EO-616).
//!
//! `runActivity` is the supervisor's (`State::run_activity`), one JSON object per run:
//! `{ lastAt, events, seenEvents, openCalls, lastWord, agentName, systemAgent,
//! callsSinceReminder }`, the fields the run's start did not write read as their defaults.

use serde_json::{Value, json};

use super::guards::SupervisorGuards;
use super::run_supervisor::{Cancellation, Supervisor, text};

/// `LATE_PASS_MS`: how much later than its interval a watchdog pass may come before it is read as
/// the computer having slept.
pub const LATE_PASS_MS: i64 = 90_000;

fn count(activity: &Value, key: &str) -> u64 {
    activity.get(key).and_then(Value::as_u64).unwrap_or(0)
}

fn last_at(activity: &Value) -> i64 {
    activity.get("lastAt").and_then(Value::as_i64).unwrap_or(0)
}

fn open_calls(activity: &mut Value) -> &mut Vec<Value> {
    if !activity.get("openCalls").is_some_and(Value::is_array) {
        activity["openCalls"] = json!([]);
    }
    match activity.get_mut("openCalls") {
        Some(Value::Array(calls)) => calls,
        _ => unreachable!("openCalls was just made an array"),
    }
}

/// `${event.type.replace(/_/g, " ")}`'s sentence for the last thing a backend said.
fn last_word(event: &Value) -> String {
    match text(event, "type") {
        "tool_call" => format!("a call to {}", text(event, "name")),
        "retrying" => "a retry".to_owned(),
        "compacted" => "a compaction of its conversation".to_owned(),
        other => format!("its {}", other.replace('_', " ")),
    }
}

impl Supervisor {
    /// `noteActivity(runId, event)`: what the inactivity guard reads off one event.
    pub(crate) fn note_run_activity(&self, run_id: &str, event: &Value) {
        let mut state = self.state.borrow_mut();
        let Some(activity) = state.run_activity.get_mut(run_id) else {
            return;
        };
        activity["events"] = json!(count(activity, "events") + 1);
        let kind = text(event, "type");
        if kind == "heartbeat" {
            if let Some(started) = event
                .get("callStarted")
                .filter(|call| crate::ported::js::truthy(call))
            {
                let calls = open_calls(activity);
                if !calls.contains(started) {
                    calls.push(started.clone());
                }
            }
            return;
        }
        activity["lastWord"] = json!(last_word(event));
        if kind == "tool_call" {
            activity["callsSinceReminder"] = json!(count(activity, "callsSinceReminder") + 1);
        }
        let call_id = event
            .get("callId")
            .filter(|call| crate::ported::js::truthy(call))
            .cloned();
        match (kind, call_id) {
            ("tool_call", Some(call)) => {
                let calls = open_calls(activity);
                if !calls.contains(&call) {
                    calls.push(call);
                }
            }
            ("tool_result", Some(call)) => open_calls(activity).retain(|open| *open != call),
            ("result", _) => open_calls(activity).clear(),
            _ => {}
        }
    }
}

/// What one pass decided for a run.
enum Verdict {
    /// Silent after a wake: carried on in its own thread.
    CarryOn(String),
    /// Silent with no tool running: stopped, with this reason.
    Stop(super::side_call_slots::AbortController),
}

impl SupervisorGuards {
    /// `watchLiveRuns()`: one pass of the inactivity guard over the runs in flight.
    pub(crate) fn watch_live_runs_now(&self, supervisor: &Supervisor) {
        let at = supervisor.now();
        let interval = i64::try_from(supervisor.options.watchdog_interval_ms).unwrap_or(i64::MAX);
        let late = self
            .watchdog
            .borrow()
            .last_pass_at
            .is_some_and(|last| at - last > interval.saturating_add(LATE_PASS_MS));
        if late {
            self.note_wake(supervisor, at);
        }
        self.watchdog.borrow_mut().last_pass_at = Some(at);
        let limit = match supervisor.read_guards() {
            Ok(guards) => guards
                .get("inactivityTimeoutMs")
                .and_then(Value::as_f64)
                .unwrap_or(0.0),
            Err(error) => {
                supervisor.warn("the inactivity guard could not read the guards", &error);
                return;
            }
        };
        if limit.is_nan() || limit <= 0.0 {
            return;
        }
        let last_wake_at = self.watchdog.borrow().last_wake_at;
        let mut verdicts = Vec::new();
        {
            let mut state = supervisor.state.borrow_mut();
            let state = &mut *state;
            let mut run_ids: Vec<String> = state.run_activity.keys().cloned().collect();
            // The `Map`'s order is the order the runs started; the runs in flight are kept in it.
            run_ids.sort_by_key(|run_id| {
                state
                    .active
                    .iter()
                    .position(|(id, _)| id == run_id)
                    .unwrap_or(usize::MAX)
            });
            for run_id in run_ids {
                let Some(activity) = state.run_activity.get_mut(&run_id) else {
                    continue;
                };
                let events = count(activity, "events");
                if events != count(activity, "seenEvents") {
                    activity["seenEvents"] = json!(events);
                    activity["lastAt"] = json!(at);
                }
                let Some(controller) = state
                    .active
                    .iter()
                    .find(|(id, _)| *id == run_id)
                    .map(|(_, active)| active.controller.clone())
                else {
                    continue;
                };
                if state.guard_trip_reasons.contains_key(&run_id) {
                    continue;
                }
                if activity["openCalls"]
                    .as_array()
                    .is_some_and(|calls| !calls.is_empty())
                {
                    continue;
                }
                let spoke = last_at(activity);
                let quiet_since = spoke.max(last_wake_at.unwrap_or(0));
                #[expect(clippy::cast_precision_loss, reason = "milliseconds of silence")]
                if ((at - quiet_since) as f64) < limit {
                    continue;
                }
                if last_wake_at.is_some_and(|woke| spoke < woke) {
                    verdicts.push(Verdict::CarryOn(run_id));
                    continue;
                }
                if activity.get("systemAgent").and_then(Value::as_bool) == Some(true) {
                    continue;
                }
                #[expect(clippy::cast_precision_loss, reason = "minutes of silence")]
                let minutes =
                    crate::ported::js::math_round((at - spoke) as f64 / 60_000.0).max(1.0);
                let word = activity
                    .get("lastWord")
                    .and_then(Value::as_str)
                    .unwrap_or("nothing at all")
                    .to_owned();
                let reason = format!(
                    "No word from {}'s backend for {} minute(s) while no tool was running — the last thing it said was {word} — so EO stopped the run rather than wait on a process that may have stopped responding. Reply to carry on in the same thread.",
                    text(activity, "agentName"),
                    crate::ported::js::number(minutes)
                );
                state
                    .guard_trip_reasons
                    .insert(run_id.clone(), reason.clone());
                verdicts.push(Verdict::Stop(controller));
            }
        }
        for verdict in verdicts {
            match verdict {
                Verdict::CarryOn(run_id) => {
                    supervisor.cancel_active_run(
                        &run_id,
                        Cancellation::RestartOnResume,
                        Some("sleep"),
                    );
                    supervisor.notify_state_change(false);
                }
                Verdict::Stop(controller) => controller.abort(),
            }
        }
    }

    /// `noteWake(at)`: the computer has woken, so silence before now is not any run's. What a run
    /// said since the last pass is credited to before the sleep, which is when it said it.
    pub(crate) fn note_wake(&self, supervisor: &Supervisor, at: i64) {
        let before = self
            .watchdog
            .borrow()
            .last_pass_at
            .unwrap_or(at)
            .min(at - 1);
        for activity in supervisor.state.borrow_mut().run_activity.values_mut() {
            let events = count(activity, "events");
            if events == count(activity, "seenEvents") {
                continue;
            }
            activity["seenEvents"] = json!(events);
            activity["lastAt"] = json!(last_at(activity).max(before));
        }
        let mut watchdog = self.watchdog.borrow_mut();
        watchdog.last_wake_at = Some(at);
        watchdog.last_pass_at = Some(at);
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::last_word;

    #[test]
    fn the_last_word_is_said_as_the_guard_says_it() {
        assert_eq!(
            last_word(&json!({ "type": "tool_call", "name": "Bash" })),
            "a call to Bash"
        );
        assert_eq!(last_word(&json!({ "type": "retrying" })), "a retry");
        assert_eq!(
            last_word(&json!({ "type": "compacted" })),
            "a compaction of its conversation"
        );
        assert_eq!(
            last_word(&json!({ "type": "output_delta" })),
            "its output delta"
        );
    }
}
