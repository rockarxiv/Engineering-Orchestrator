//! W7d S10a (rust/W7D.md): `memory/duplicates.ts` against the core's port
//! (`eo_shell::core::memory::duplicates`), replaying `tests/fixtures/ported-memory-duplicates.json`
//! (recorded by `apps/desktop/src/main/shell/ported.memoryDuplicates.test.ts`) call by call.

use std::collections::HashMap;

use eo_shell::core::memory::duplicates;
use serde_json::{Value, json};

use super::common;

fn neighbours(marked: &Value) -> Option<HashMap<String, Vec<String>>> {
    marked["$map"].as_array().map(|pairs| {
        pairs
            .iter()
            .map(|pair| {
                (
                    pair[0].as_str().unwrap_or_default().to_owned(),
                    pair[1]
                        .as_array()
                        .map(|ids| {
                            ids.iter()
                                .filter_map(Value::as_str)
                                .map(str::to_owned)
                                .collect()
                        })
                        .unwrap_or_default(),
                )
            })
            .collect()
    })
}

fn entries(value: &Value) -> Vec<Value> {
    value.as_array().cloned().unwrap_or_default()
}

fn call(function: &str, args: &[Value]) -> Value {
    let text = |index: usize| args[index].as_str().unwrap_or_default();
    match function {
        "normalisedBody" => json!(duplicates::normalised_body(text(0))),
        "exactDuplicates" => json!(duplicates::exact_duplicates(&entries(&args[0]))),
        "exactDuplicateOperations" => duplicates::exact_duplicate_operations(&entries(&args[0])),
        "duplicateSimilarity" => json!(duplicates::duplicate_similarity(text(0), text(1))),
        "closestEntries" => json!(duplicates::closest_entries(text(0), &entries(&args[1]))),
        "nearDuplicateGroups" => {
            let map = neighbours(&args[1]);
            json!(duplicates::near_duplicate_groups(
                &entries(&args[0]),
                map.as_ref(),
                args[2]["maxEntries"].as_u64().unwrap_or(0) as usize,
                args[2]["maxChars"].as_u64().unwrap_or(0) as usize,
            ))
        }
        "likelyDuplicatesOf" => {
            let groups: Vec<Vec<Value>> = entries(&args[0]).iter().map(entries).collect();
            duplicates::likely_duplicates_of(&groups)
        }
        other => panic!("no function {other}"),
    }
}

fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(x, y)| same(x, y))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len()
                && x.iter()
                    .all(|(key, value)| y.get(key).is_some_and(|other| same(value, other)))
        }
        _ => a == b,
    }
}

#[test]
fn the_duplicate_finders_do_what_the_typescript_ones_do() {
    let recorded = common::fixture("ported-memory-duplicates.json");
    let calls = recorded["calls"].as_array().expect("calls");
    let mut failures = Vec::new();
    for recorded_call in calls {
        let function = recorded_call["fn"].as_str().expect("fn");
        let args = recorded_call["args"].as_array().expect("args");
        let mine = call(function, args);
        if !same(&mine, &recorded_call["returned"]) {
            failures.push(format!(
                "{function}({}):\n  ours   {mine}\n  theirs {}",
                Value::Array(args.clone()),
                recorded_call["returned"]
            ));
        }
    }
    assert!(calls.len() > 80, "the recording holds its calls");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
