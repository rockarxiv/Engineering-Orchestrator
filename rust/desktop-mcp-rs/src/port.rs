//! The Rust port of the pure part of `apps/desktop/src/main/mcp/serviceConfig.ts`.
//!
//! `agentMcpStdioConfig` is ported. `eoMcpStdioConfig` is not: its command is
//! `process.execPath`, which the bindings cannot read, so it stays in TypeScript at the
//! bridge, as does the rest of the directory (the servers, the secrets, the write bridge).

#![forbid(unsafe_code)]

use eo_js::{Js, Kind};
use serde_json::{Map, Value, json};

/// A key JS orders before the others: an array index, ascending.
/// (From `rust/core-itemextensions-rs`.)
fn array_index(key: &str) -> Option<u32> {
    let n = key.parse::<u32>().ok()?;
    (n != u32::MAX && n.to_string() == key).then_some(n)
}

/// A property defined on an object literal, in JS property order.
/// (From `rust/core-itemextensions-rs`.)
fn define(object: &mut Map<String, Value>, key: String, value: Value) {
    if let Some(slot) = object.get_mut(&key) {
        *slot = value;
        return;
    }
    let at = array_index(&key).map_or(object.len(), |n| {
        object
            .keys()
            .take_while(|k| array_index(k).is_some_and(|m| m < n))
            .count()
    });
    object.shift_insert(at, key, value);
}

/// A `Set` or `Map` as the bindings carry it: it has no own enumerable properties.
fn is_collection_marker(o: &Map<String, Value>) -> bool {
    o.len() == 1 && (o.contains_key("$set") || o.contains_key("$map"))
}

/// `{ ...value }`: own enumerable properties, a string's code units.
/// (After `rust/core-itemextensions-rs`.)
fn spread(value: &Js<'_>) -> Map<String, Value> {
    let mut object = Map::new();
    match value.kind() {
        Kind::Object(o) if !is_collection_marker(o) => o
            .iter()
            .for_each(|(k, v)| define(&mut object, k.clone(), v.clone())),
        Kind::Array(a) => a
            .iter()
            .enumerate()
            .for_each(|(i, v)| define(&mut object, i.to_string(), v.clone())),
        Kind::String(u) => u.iter().enumerate().for_each(|(i, unit)| {
            let s = String::from_utf16(&[*unit])
                .map_or_else(|_| json!({ "$utf16": [unit] }), Value::String);
            define(&mut object, i.to_string(), s);
        }),
        _ => {}
    }
    object
}

/// `[...value]`: an array's elements, a string's code points, a `Set`'s values.
/// (After `rust/core-schemas-mcpservers-rs`.)
fn spread_list(value: &Js<'_>, expr: &str) -> Result<Vec<Value>, String> {
    match value.kind() {
        Kind::Array(a) => Ok(a.to_vec()),
        Kind::String(u) => Ok(char::decode_utf16(u.iter().copied())
            .map(|c| {
                c.map_or_else(
                    |e| json!({ "$utf16": [e.unpaired_surrogate()] }),
                    |c| Value::String(c.to_string()),
                )
            })
            .collect()),
        Kind::Object(o) if o.len() == 1 && o.get("$set").is_some_and(Value::is_array) => {
            Ok(o["$set"].as_array().cloned().unwrap_or_default())
        }
        _ => Err(format!("TypeError: {expr} is not iterable")),
    }
}

/// Port of `agentMcpStdioConfig` (`apps/desktop/src/main/mcp/serviceConfig.ts:109`).
pub fn agent_mcp_stdio_config(server: Value) -> Result<Value, String> {
    let server = Js::of(&server);
    let own_env = server.get("env")?;
    let env = if own_env.is_nullish() {
        Map::new()
    } else {
        spread(&own_env)
    };
    let mut out = Map::new();
    out.insert("command".into(), server.get("command")?.to_value());
    let args = spread_list(&server.get("args")?, "server.args")?;
    out.insert("args".into(), Value::Array(args));
    if !env.is_empty() {
        out.insert("env".into(), Value::Object(env));
    }
    Ok(Value::Object(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_command_args_and_a_non_empty_env() {
        let server = json!({ "command": "x", "args": ["a"], "env": { "b": "1", "2": "2" } });
        let out = agent_mcp_stdio_config(server).unwrap_or_default();
        assert_eq!(out["args"], json!(["a"]));
        let keys: Vec<&String> = out["env"]
            .as_object()
            .map(|o| o.keys().collect())
            .unwrap_or_default();
        assert_eq!(keys, ["2", "b"]);
        let bare = agent_mcp_stdio_config(json!({ "command": "x", "args": [], "env": {} }));
        assert_eq!(bare, Ok(json!({ "command": "x", "args": [] })));
    }

    #[test]
    fn spreads_strings_and_sets_and_drops_maps() {
        let out = agent_mcp_stdio_config(json!({
            "command": "x", "args": { "$set": ["s"] }, "env": { "$map": [["k", "v"]] }
        }));
        assert_eq!(out, Ok(json!({ "command": "x", "args": ["s"] })));
        let out = agent_mcp_stdio_config(json!({ "args": "a😀", "env": "e" })).unwrap_or_default();
        assert_eq!(out["args"], json!(["a", "😀"]));
        assert_eq!(out["env"], json!({ "0": "e" }));
    }

    #[test]
    fn throws_where_v8_throws() {
        assert!(agent_mcp_stdio_config(json!(null)).is_err_and(|e| e.contains("reading 'env'")));
        assert_eq!(
            agent_mcp_stdio_config(json!({})),
            Err("TypeError: server.args is not iterable".into())
        );
    }
}
