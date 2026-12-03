//! W7d S12c's published sections and project agents (rust/eo-core/src/core/record: `configuration`,
//! `replica_catalogues`, and the names `answers::RecordAnswers` answers for them) against the
//! TypeScript functions they port, recorded pull by pull by
//! `apps/desktop/src/main/shell/ported.sectionDocument.test.ts`: a publication written and its
//! document applied (agents, skills, modules), a record-held project's own agents, and the tools
//! each agent is given as they arrive, with the drain's own companions between them.
//!
//! Each case's rows are loaded into a database built from the backend's own migrations; each call
//! is asked of `RecordAnswers` by name, as the drain asks it, with the clock stopped where the
//! recording stopped it and this database a replica of a record it is linked to; it must return
//! or throw what the TypeScript did, and then every table must hold what the TypeScript's held.
//! Ids either side minted are renamed by order of first appearance.

use std::collections::{BTreeSet, HashSet};
use std::rc::Rc;

use eo_shell::core::record::answers::RecordAnswers;
use eo_shell::core::record::record_role::RecordRole;
use eo_shell::core::unported::Unported;
use serde_json::{Map, Value, json};

use super::common;
use super::memory::{answered, minted, store_for, strings};

#[test]
fn a_pull_carrying_a_published_section_or_a_projects_agents_writes_what_the_typescript_does() {
    let recorded = common::fixture("ported-section-document.json");
    let names: BTreeSet<&str> = recorded["functions"]
        .as_array()
        .expect("functions")
        .iter()
        .filter_map(Value::as_str)
        .collect();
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
        let (store, writer, clock, _pushed, _recorder) = store_for(&case["tables"]);
        let answers = RecordAnswers {
            db: &store,
            role: RecordRole {
                is_the_record: false,
                linked: Rc::new(|| true),
            },
        };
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
            let mut mine = Map::new();
            answered(&mut mine, answers.call(function, args));
            ours.push(Value::Object(mine));
            let mut recorded_out = Map::new();
            for key in ["returned", "undefined", "threw"] {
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
    assert!(calls_made >= 60, "a recording of {calls_made} calls");
}
