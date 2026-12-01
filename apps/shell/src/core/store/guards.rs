//! `readGuards` (`ipc/configCommands.ts`): the guardrails (ARCHITECTURE.md, "Guardrails") as the
//! tick reads them on every pass, so an edit takes effect at once.

use serde_json::{Map, Value, json};

use super::{Outcome, Store};

/// `GUARDS_KEY`.
const GUARDS_KEY: &str = "engine.guards";

/// Keys an older EO saved that no guardrail reads any more (`RETIRED_GUARD_KEYS`).
const RETIRED_GUARD_KEYS: [&str; 2] = ["memoryScopeMaxEntries", "memoryScopeMaxChars"];

/// `DEFAULT_GUARD_CONFIG`, in its order. // recorded-literal: DEFAULT_MEMORY_DELIVERY_CHARS, DEFAULT_SKILL_STALE_AFTER_RUNS, DEFAULT_SKILL_ARCHIVE_AFTER_RUNS and DEFAULT_SKILL_MAX_BODY_CHARS from @eo/core
fn defaults() -> Map<String, Value> {
    let mut defaults = Map::new();
    for (key, value) in [
        ("globalConcurrency", json!(1)),
        ("perAgentConcurrency", json!(1)),
        ("perRepositoryConcurrency", json!(1)),
        ("perItemAttemptLimit", json!(3)),
        ("wallClockTimeoutMs", json!(2 * 60 * 60 * 1000)),
        ("inactivityTimeoutMs", json!(10 * 60 * 1000)),
        ("perItemBudgetCents", Value::Null),
        ("dailyBudgetCents", json!(5_000)),
        ("interpretReplies", json!(true)),
        ("agentMentionDepth", json!(3)),
        ("watchRoundTripsPerItem", json!(5)),
        ("memoryDeliveryChars", json!(4_000)),
        ("skillStaleAfterRuns", json!(20)),
        ("skillArchiveAfterRuns", json!(50)),
        ("skillMaxBodyChars", json!(8_000)),
        ("trialsFirst", json!(true)),
        ("trialRoundsPerDraft", json!(8)),
        ("trialBudgetCentsPerDraft", Value::Null),
        ("trialStopOnRepeatedFailure", json!(true)),
        ("runMemoryMaxMb", Value::Null),
    ] {
        defaults.insert(key.to_owned(), value);
    }
    defaults
}

/// `{ ...value }`: an object's own keys, an array's or a string's indices, and nothing of
/// anything else.
fn spread(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(fields) => fields,
        Value::Array(items) => items
            .into_iter()
            .enumerate()
            .map(|(index, item)| (index.to_string(), item))
            .collect(),
        Value::String(text) => text
            .encode_utf16()
            .enumerate()
            .map(|(index, unit)| {
                (
                    index.to_string(),
                    Value::String(String::from_utf16_lossy(&[unit])),
                )
            })
            .collect(),
        _ => Map::new(),
    }
}

/// `readGuards(db)`: what is saved, less the retired keys, over the defaults.
pub fn read_guards(store: &Store) -> Outcome<Value> {
    let saved =
        store.read(|connection| crate::ported::store::setting_in(connection, GUARDS_KEY))?;
    let mut saved = spread(saved.unwrap_or_else(|| json!({})));
    for retired in RETIRED_GUARD_KEYS {
        saved.remove(retired);
    }
    let mut guards = defaults();
    for (key, value) in saved {
        guards.insert(key, value);
    }
    Ok(Value::Object(guards))
}
