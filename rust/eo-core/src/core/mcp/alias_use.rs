//! `aliasUse.ts`: which of a tool's two names each outside client last called (KAN-178), kept in
//! the `mcp.aliasUse` setting for the Servers screen.
//!
//! The one file of the MCP host besides `mod.rs` that writes, on `invariants.test.ts`' grounds for
//! allowing `aliasUse.ts`: the row is the server's own note about the programs talking to it, which
//! no handler owns and no item, comment, run or pipeline is touched by (`tests.rs`).

use eo_js::is_js_whitespace;
use serde_json::{Map, Value, json};

use super::tools::canonical;
use desktop_mcphost_rs::port;

/// `MCP_ALIAS_USE_KEY`.
pub const ALIAS_USE_KEY: &str = "mcp.aliasUse";

/// `MAX_CLIENTS`.
const MAX_CLIENTS: usize = 8;

/// `readAll(db)`: the entries a reader can use, from what the setting holds.
pub(super) fn alias_entries(stored: Option<&Value>) -> Vec<Value> {
    let Some(Value::Array(entries)) = stored else {
        return Vec::new();
    };
    entries
        .iter()
        .filter(|entry| {
            entry["client"].is_string()
                && entry["lastToolName"].is_string()
                && entry["lastCalledAt"].is_string()
                && (entry["spellings"].is_object() || entry["spellings"].is_array())
        })
        .cloned()
        .collect()
}

/// `recordToolCall(db, client, toolName, now)`'s new value of the setting, from what it held.
pub fn after(stored: Option<&Value>, client: &str, tool: &str, now_ms: f64) -> Value {
    let trimmed = client.trim_matches(is_js_whitespace);
    let name = if trimmed.is_empty() {
        "an unnamed client"
    } else {
        trimmed
    };
    let existing = alias_entries(stored);
    let previous = existing.iter().find(|entry| entry["client"] == name);
    let canonical = canonical(tool);
    let deprecations = &port::deprecations::DEPRECATED_TOOL_NAMES;
    let aliased = deprecations
        .iter()
        .any(|(deprecated, replacement, _)| *deprecated == tool || *replacement == tool);
    let mut spellings = Map::new();
    match previous.map(|entry| &entry["spellings"]) {
        Some(Value::Object(fields)) => spellings.extend(fields.clone()),
        Some(Value::Array(items)) => {
            for (index, item) in items.iter().enumerate() {
                spellings.insert(index.to_string(), item.clone());
            }
        }
        _ => {}
    }
    if aliased {
        spellings.insert(canonical, Value::String(tool.to_owned()));
    }
    let updated = json!({
        "client": name,
        "lastToolName": tool,
        "lastCalledAt": crate::core::memory::js::iso_string(now_ms),
        "spellings": spellings,
    });
    let mut rest: Vec<Value> = existing
        .into_iter()
        .filter(|entry| entry["client"] != name)
        .collect();
    rest.sort_by(|left, right| {
        let at = |entry: &Value| entry["lastCalledAt"].as_str().unwrap_or("").to_owned();
        at(right).cmp(&at(left))
    });
    let mut next = vec![updated];
    next.extend(rest);
    next.truncate(MAX_CLIENTS);
    Value::Array(next)
}

/// `recordToolCall(db, client, toolName)`: the setting read and written in one transaction, now.
/// Never fails the call (KAN-178): a write that fails is reported and the call goes on.
pub fn record(writer: &crate::ported::write::Writer, client: &str, tool: &str) {
    #[expect(clippy::cast_precision_loss, reason = "a time in milliseconds")]
    let now = writer.now() as f64;
    let written = writer.write(|transaction| {
        let stored = crate::ported::store::setting_in(transaction, ALIAS_USE_KEY)?;
        let next = after(stored.as_ref(), client, tool, now);
        writer.set_setting(transaction, ALIAS_USE_KEY, &next)
    });
    if let Err(error) = written {
        eprintln!("[eo-core] could not note which name {client} called: {error}");
    }
}
