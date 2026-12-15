//! How the pack's contributions answer the core (rust/W8.md P5): natively, on the store the core's
//! supervisor writes through, where everything an answer needs is ported; and otherwise by asking
//! Node's pack the same question with the same arguments, which is what the trait's defaults did
//! before. Each contribution decides per call: a method whose answer needs the git kind's
//! checkouts (P1a/P1b), the forge (P2a/P2b) or the repository index (P3) is handed to Node whole,
//! and says so where it is decided.

use std::future::ready;

use eo_core::core::repo::StoreUnported;
use eo_core::core::store::{Outcome, Store, Thrown};
use eo_core::core::supervisor::seams::Pack as Link;
use eo_core::core::unported::{Deps, Unported};
use eo_core::pack::Answered;
use serde_json::Value;

/// What a contribution answers with: its own answer, or Node's.
pub type Native = Option<Result<Value, String>>;

/// The answer to a contribution the core asked: `native`'s where it has one, given what the
/// supervisor answers its own ports with, else the same `call pack.<kind>.<method>` the core
/// asked before, of Node's pack.
pub fn native_or_node(
    node: &dyn Link,
    kind: &str,
    method: &str,
    args: Value,
    native: impl FnOnce(Deps<'_>, &Value) -> Native,
) -> Answered {
    if let Some(Some(answer)) = eo_core::pack::with_supervisor_deps(|deps| native(deps, &args)) {
        return Box::pin(ready(answer));
    }
    node.call(kind, method, args, None)
}

/// What the pack's ports ask through [`Unported`] that nothing answers where no supervisor is
/// installed (a replay): refused, naming the function, so a gap is loud rather than an answer
/// made up.
pub struct Nothing;

impl Unported for Nothing {
    fn call(&self, function: &str, _: Vec<Value>) -> Outcome<Value> {
        Err(Thrown(format!(
            "the developer pack in Rust has no answer to {function}"
        )))
    }
}

/// `work` with the store's ports answering every repo function they port and refusing the rest
/// ([`Nothing`]): what a replay gives the pack's functions where no supervisor is installed.
pub fn with_store<T>(store: &Store, work: impl FnOnce(Deps<'_>) -> T) -> T {
    let nothing = Nothing;
    let unported = StoreUnported::new(store, &nothing);
    work(Deps::new(store, &unported))
}

/// A thrown message as the link carries it.
pub fn thrown(thrown: Thrown) -> String {
    thrown.0
}

/// A read on the store whose own logic may refuse with a message: both failures as one.
pub fn read<T>(
    store: &Store,
    work: impl FnOnce(&rusqlite::Connection) -> Result<T, String>,
) -> Result<T, String> {
    store
        .read(|connection| Ok(work(connection)))
        .map_err(|thrown| thrown.0)?
}

/// A value as it reaches Node over the link, where `undefined` is no key at all: what a port
/// marks `undefined` (eo-js's `{"$undefined": true}`) dropped from every object and read as
/// `null` in an array, as `JSON.stringify` writes it.
pub fn as_sent(value: Value) -> Value {
    match value {
        Value::Object(fields) => Value::Object(
            fields
                .into_iter()
                .filter(|(_, field)| !eo_core::core::unported::is_undefined(field))
                .map(|(key, field)| (key, as_sent(field)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(
            items
                .into_iter()
                .map(|item| {
                    if eo_core::core::unported::is_undefined(&item) {
                        Value::Null
                    } else {
                        as_sent(item)
                    }
                })
                .collect(),
        ),
        other => other,
    }
}

/// `String(value)` for a string the core sends: the text, or JavaScript's spelling of anything
/// else.
pub fn js_string(value: &Value) -> String {
    eo_js::Js::of(value).to_js_string()
}

/// A string field, where it is one.
pub fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

/// Whether a field is set: present and not `null`.
pub fn set(value: &Value, key: &str) -> bool {
    value.get(key).is_some_and(|field| !field.is_null())
}

/// `requireItem(db, itemId)`: the item, or what the TypeScript throws.
pub fn require_item(connection: &rusqlite::Connection, id: &Value) -> Result<Value, String> {
    let named = js_string(id);
    eo_core::core::store::items::get_item(connection, &named)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| format!("item {named} not found"))
}

/// `requireAgent(db, agentId)`: the agent, or what the TypeScript throws.
pub fn require_agent(connection: &rusqlite::Connection, id: &Value) -> Result<Value, String> {
    let named = js_string(id);
    eo_core::core::repo::agents::get_agent(connection, &named)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| format!("agent {named} not found"))
}

/// `listRunsForItem(db, itemId)`: oldest first.
pub fn runs_of(connection: &rusqlite::Connection, item_id: &str) -> Result<Vec<Value>, String> {
    eo_core::core::repo::runs::list_runs_for_item(connection, item_id, None)
        .map_err(|error| error.to_string())
}

/// Every payload one event type recorded on these runs, `(runId, payload)` in the order `order`
/// sorts them (`runEventPayloadsOfType` by `seq`, `reviewVerdictsOfRuns` by `ts` then `seq`);
/// the caller keeps the last per run, as a `Map` set in that order does.
pub fn run_event_payloads(
    connection: &rusqlite::Connection,
    run_ids: &[&str],
    kind: &str,
    order: &str,
) -> Result<Vec<(String, Value)>, String> {
    if run_ids.is_empty() {
        return Ok(Vec::new());
    }
    let marks = (0..run_ids.len())
        .map(|at| format!("?{}", at + 2))
        .collect::<Vec<_>>()
        .join(", ");
    let statement = format!(
        "SELECT run_id, payload FROM run_events WHERE type = ?1 AND run_id IN ({marks}) ORDER BY {order}"
    );
    let mut parameters: Vec<rusqlite::types::Value> = vec![kind.to_owned().into()];
    parameters.extend(run_ids.iter().map(|id| (*id).to_owned().into()));
    let mut prepared = connection
        .prepare(&statement)
        .map_err(|error| error.to_string())?;
    let rows = prepared
        .query_map(rusqlite::params_from_iter(parameters), |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, rusqlite::types::Value>(1)?,
            ))
        })
        .map_err(|error| error.to_string())?;
    let mut payloads = Vec::new();
    for row in rows {
        let (run_id, payload) = row.map_err(|error| error.to_string())?;
        let payload = match payload {
            rusqlite::types::Value::Text(text) => serde_json::from_str(&text)
                .map_err(|error| format!("a run event's payload does not parse: {error}"))?,
            _ => Value::Null,
        };
        payloads.push((run_id, payload));
    }
    Ok(payloads)
}

/// `map.set(runId, value)` for each row in order: the last value per run, in the order each run
/// was first set.
pub fn last_per_run(rows: impl IntoIterator<Item = (String, Value)>) -> Vec<(String, Value)> {
    let mut held: Vec<(String, Value)> = Vec::new();
    for (run_id, value) in rows {
        match held.iter_mut().find(|(held, _)| *held == run_id) {
            Some((_, kept)) => *kept = value,
            None => held.push((run_id, value)),
        }
    }
    held
}

/// `postComment(db, input)`, on the core's store.
pub fn post_comment(store: &Store, input: &Value) -> Result<(), String> {
    eo_core::core::store::comments::post_comment(store, input)
        .map(drop)
        .map_err(|thrown| thrown.0)
}
