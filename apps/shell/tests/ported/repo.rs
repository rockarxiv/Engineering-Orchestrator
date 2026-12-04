//! W7d S3's repo (rust/eo-core/src/core/repo) against the TypeScript functions it ports, recorded function by
//! function, edge cases included, by `apps/desktop/src/main/shell/ported.repo.test.ts`.
//!
//! Each case's rows are loaded into a database built from the backend's own migrations; each call
//! is made through `core::repo::answer` with the clock stopped where the recording stopped it,
//! and must return or throw what the TypeScript did and announce what it announced; then every
//! table must hold what the TypeScript's held. Ids either side minted are renamed by order of
//! first appearance, inside strings too.
//!
//! The ports are also held by every W7c and W7d recording, replayed a second time with their
//! questions answered from the rows (`repo_parity.rs`); this recording holds them directly, and
//! holds the ones those recordings' cases answered themselves.

use std::collections::{BTreeSet, HashSet};

use eo_shell::core::repo;
use eo_shell::core::store::{Fired, Thrown};
use serde_json::{Map, Value, json};

use super::common;
use super::memory::{answered, minted, store_for, strings};

#[test]
fn the_repo_does_what_the_typescript_repo_functions_do() {
    let recorded = common::fixture("ported-repo.json");
    let names: BTreeSet<&str> = recorded["functions"]
        .as_array()
        .expect("functions")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    // Every name the recording calls is ported, and every ported name but the transaction's
    // boundaries (held by `core::repo`'s own tests), the skills repository's (recorded on its
    // own, `skills_repo.rs`) and the registry's (no repo function: held by the roles' recordings
    // that ask them, `roles_architect.rs` and `roles_assist_reply.rs`) is recorded.
    let ported: BTreeSet<&str> = repo::PORTED
        .iter()
        .copied()
        .filter(|name| {
            !name.starts_with("transaction")
                && !repo::skills::PORTED.contains(name)
                && !repo::REGISTRY.contains(name)
        })
        .collect();
    assert_eq!(
        names, ported,
        "the recording and the repo name the same functions"
    );
    let tables: Vec<String> = recorded["tables"]
        .as_array()
        .expect("tables")
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    let mut calls_made = 0;
    let mut called = BTreeSet::new();
    for case in recorded["cases"].as_array().expect("cases") {
        let what = case["what"].as_str().unwrap_or_default();
        let (store, writer, clock, _pushed, recorder) = store_for(&case["tables"]);
        let mut known = HashSet::new();
        strings(&case["tables"], &mut known);
        let mut ours = Vec::new();
        let mut theirs = Vec::new();
        for recorded_call in case["calls"].as_array().expect("calls") {
            strings(&recorded_call["args"], &mut known);
            let function = recorded_call["fn"].as_str().expect("fn");
            called.insert(function.to_owned());
            clock.set(recorded_call["now"].as_i64().expect("now"));
            let args = recorded_call["args"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            let answer = repo::answer(&store, function, &args)
                .unwrap_or_else(|| Err(Thrown(format!("{function} is not answered by the repo"))));
            let mut mine = Map::new();
            answered(&mut mine, answer);
            mine.insert(
                "fired".into(),
                Value::Array(recorder.take().iter().map(Fired::recorded).collect()),
            );
            ours.push(Value::Object(mine));
            let mut recorded_out = Map::new();
            for key in ["returned", "undefined", "threw", "fired"] {
                if let Some(value) = recorded_call.get(key) {
                    recorded_out.insert(key.into(), value.clone());
                }
            }
            theirs.push(Value::Object(recorded_out));
            calls_made += 1;
        }
        let after = writer
            .read(|connection| Ok(common::snapshot(connection, &tables)))
            .expect("the rows after");
        let ours = minted(
            &json!({ "calls": ours, "after": after }),
            &known,
            &mut Vec::new(),
        );
        let theirs = minted(
            &json!({ "calls": theirs, "after": case["after"] }),
            &known,
            &mut Vec::new(),
        );
        for (index, (mine, recorded_call)) in ours["calls"]
            .as_array()
            .expect("calls")
            .iter()
            .zip(theirs["calls"].as_array().expect("calls"))
            .enumerate()
        {
            assert_eq!(
                mine, recorded_call,
                "{what}, call {index} ({})",
                case["calls"][index]["fn"]
            );
        }
        for table in &tables {
            assert_eq!(
                ours["after"][table], theirs["after"][table],
                "{what}: the rows of {table}"
            );
        }
    }
    assert_eq!(called.len(), names.len(), "every function is called");
    assert!(calls_made > 200, "a recording of {calls_made} calls");
}
