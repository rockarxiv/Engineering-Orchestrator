//! Helpers shared by the `eo_messages_*` tests.
#![allow(dead_code)]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use claude_agent_sdk_rs::Message;
use serde_json::Value;

/// The directory of EO's message fixtures: one JSON line per message kind.
pub fn eo_fixture_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/eo")
}

/// Every EO fixture, by name (the file stem), sorted.
pub fn eo_fixtures() -> Vec<(String, Value)> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(eo_fixture_dir()).expect("fixtures/eo exists") {
        let path = entry.unwrap().path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let name = path.file_stem().unwrap().to_string_lossy().to_string();
        out.push((name, read_json_line(&path)));
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// One EO fixture's JSON.
pub fn eo_fixture(name: &str) -> Value {
    read_json_line(&eo_fixture_dir().join(format!("{name}.json")))
}

/// One EO fixture, parsed.
pub fn eo_message(name: &str) -> Message {
    Message::from_value(eo_fixture(name))
}

fn read_json_line(path: &Path) -> Value {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    assert_eq!(
        lines.len(),
        1,
        "{} must hold exactly one JSON line",
        path.display()
    );
    serde_json::from_str(lines[0]).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The first place two JSON values differ, treating an absent field as `null` and comparing
/// numbers by value (so `3` and `3.0` are the same number). `None` when they are the same.
pub fn json_difference(a: &Value, b: &Value) -> Option<String> {
    diff_at("$", a, b)
}

fn diff_at(path: &str, a: &Value, b: &Value) -> Option<String> {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            (x.as_f64() != y.as_f64()).then(|| format!("{path}: {x} != {y}"))
        }
        (Value::Object(x), Value::Object(y)) => {
            let keys: BTreeSet<&String> = x.keys().chain(y.keys()).collect();
            keys.into_iter().find_map(|k| {
                diff_at(
                    &format!("{path}.{k}"),
                    x.get(k).unwrap_or(&Value::Null),
                    y.get(k).unwrap_or(&Value::Null),
                )
            })
        }
        (Value::Array(x), Value::Array(y)) => {
            if x.len() != y.len() {
                return Some(format!("{path}: {} items != {} items", x.len(), y.len()));
            }
            x.iter()
                .zip(y)
                .enumerate()
                .find_map(|(i, (x, y))| diff_at(&format!("{path}[{i}]"), x, y))
        }
        _ => (a != b).then(|| format!("{path}: {a} != {b}")),
    }
}

/// Parse `value`, serialize the message back, and assert nothing was lost or changed; then
/// assert that parsing the output gives the same message again.
pub fn assert_round_trip(name: &str, value: &Value) -> Message {
    let message = Message::from_value(value.clone());
    let back = serde_json::to_value(&message).expect("a message serializes");
    if let Some(diff) = json_difference(value, &back) {
        panic!("{name} did not round-trip: {diff}\n  in:  {value}\n  out: {back}");
    }
    let again = Message::from_value(back);
    assert_eq!(
        again, message,
        "{name}: parsing the serialized message changed it"
    );
    message
}
