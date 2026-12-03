//! `createQuotaRefusals()` (`packages/core/src/quota.ts`, EO-172, EO-920): the refusals standing
//! against one run, one per backend and window, and the one that holds the work longest.
//!
//! `isQuotaRefusal`, `isUnnamedWindow` and `quotaResetAt` are the gated port's (`core-quota-rs`,
//! CORE.md rule 6). The windows keep the order a JavaScript `Map` gives them: where each was first
//! set, and at the end once it has been deleted and set again.

use serde_json::{Value, json};

/// `QuotaRefusals`.
#[derive(Default)]
pub struct QuotaRefusals {
    /// `allowanceKey(event) → event`, in the `Map`'s order.
    outstanding: Vec<(String, Value)>,
}

/// `allowanceKey(event)`: `JSON.stringify([event.provider, event.window])`.
fn allowance_key(event: &Value) -> String {
    let part = |key: &str| event.get(key).cloned().unwrap_or(Value::Null);
    json!([part("provider"), part("window")]).to_string()
}

fn is_unnamed(event: &Value) -> bool {
    let window = event.get("window").and_then(Value::as_str).unwrap_or("");
    core_quota_rs::port::is_unnamed_window(window.to_owned()).unwrap_or(false)
}

/// `quotaResetAt(event.resetsAt, now)`, or `None` where EO cannot believe it.
pub fn reset_at(event: &Value, now: f64) -> Option<f64> {
    let resets_at = event.get("resetsAt").and_then(Value::as_f64);
    core_quota_rs::port::quota_reset_at(resets_at, now)
        .ok()
        .and_then(|at| at.as_f64())
}

impl QuotaRefusals {
    /// `record(event)`: a refusal is remembered against its window; any other reading clears it.
    pub fn record(&mut self, event: &Value) {
        let key = allowance_key(event);
        let refused = core_quota_rs::port::is_quota_refusal(event.clone()).unwrap_or(false);
        let at = self.outstanding.iter().position(|(known, _)| *known == key);
        match (refused, at) {
            (true, Some(at)) => self.outstanding[at].1 = event.clone(),
            (true, None) => self.outstanding.push((key, event.clone())),
            (false, Some(at)) => {
                self.outstanding.remove(at);
            }
            (false, None) => {}
        }
    }

    /// `blocking(now)`: the refusal that holds the work longest — an unreadable reset outranks
    /// every known one — or `None`. An unnamed window beside a named refusal from the same
    /// backend is that backend's account of the same refusal (EO-920).
    pub fn blocking(&self, now: f64) -> Option<Value> {
        let named: Vec<&Value> = self
            .outstanding
            .iter()
            .filter(|(_, event)| !is_unnamed(event))
            .filter_map(|(_, event)| event.get("provider"))
            .collect();
        let mut worst: Option<(&Value, Option<f64>)> = None;
        for (_, event) in &self.outstanding {
            if is_unnamed(event) && event.get("provider").is_some_and(|p| named.contains(&p)) {
                continue;
            }
            let at = reset_at(event, now);
            match worst {
                None => worst = Some((event, at)),
                Some((_, None)) => {}
                Some((_, Some(worst_at))) => {
                    if at.is_none_or(|at| at > worst_at) {
                        worst = Some((event, at));
                    }
                }
            }
        }
        worst.map(|(event, _)| event.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: f64 = 1_800_000_000_000.0;

    fn window(refusals: &QuotaRefusals) -> Value {
        refusals
            .blocking(NOW)
            .map_or(Value::Null, |event| event["window"].clone())
    }

    fn refusal(window: &str, resets_at: Option<f64>) -> Value {
        let mut event = json!({ "type": "quota", "provider": "claude", "window": window, "status": "rejected" });
        if let Some(at) = resets_at {
            event["resetsAt"] = json!(at);
        }
        event
    }

    #[test]
    fn the_refusal_that_holds_longest_is_the_one_named() {
        let mut refusals = QuotaRefusals::default();
        assert_eq!(refusals.blocking(NOW), None);
        refusals.record(&refusal("five_hour", Some((NOW + 60_000.0) / 1000.0)));
        refusals.record(&refusal("seven_day", Some((NOW + 600_000.0) / 1000.0)));
        assert_eq!(window(&refusals), "seven_day");
        // A window that stops refusing no longer counts.
        refusals.record(&json!({ "type": "quota", "provider": "claude", "window": "seven_day", "status": "allowed" }));
        assert_eq!(window(&refusals), "five_hour");
    }

    #[test]
    fn an_unreadable_reset_outranks_a_known_one_but_an_unnamed_window_beside_a_named_does_not() {
        let mut refusals = QuotaRefusals::default();
        refusals.record(&refusal("five_hour", Some((NOW + 60_000.0) / 1000.0)));
        refusals.record(&refusal("unknown", None));
        assert_eq!(window(&refusals), "five_hour");
        refusals.record(&refusal("seven_day", None));
        assert_eq!(window(&refusals), "seven_day");
    }
}
