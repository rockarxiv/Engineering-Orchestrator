//! W7d S10d (rust/W7D.md): the skills repository — `skillsRepo.ts`, `setAgentAttachment`,
//! `skillProposalsRepo.ts`, `skills/heldSkills.ts`'s telling, `skills/archival.ts`'s pass and
//! `sectionLockFor` for the channels a skill write is asked under — against the core's port
//! (`core::repo::skills`), replaying `tests/fixtures/ported-skills-repo.json` (recorded by
//! `apps/desktop/src/main/shell/ported.skillsRepo.test.ts`) as `memory_consolidations_repo.rs`
//! replays its repository: each case's rows loaded into a migrated database (a replica's store
//! answering `isReplica` as the recording's `markReplica` did), each call made with the clock
//! stopped where the recording stopped it, its answer and then every table held to the
//! TypeScript's, ids either side minted renamed by order of first appearance.

use std::collections::{BTreeSet, HashSet};
use std::rc::Rc;

use eo_shell::core::repo;
use eo_shell::core::store::Thrown;
use serde_json::{Map, Value, json};

use super::common;
use super::memory::{answered, minted, store_for, strings};

#[test]
fn the_skills_repository_does_what_the_typescript_one_does() {
    let recorded = common::fixture("ported-skills-repo.json");
    let names: BTreeSet<&str> = recorded["functions"]
        .as_array()
        .expect("functions")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let mut ported: BTreeSet<&str> = repo::skills::PORTED.iter().copied().collect();
    ported.insert("sectionLockFor");
    assert_eq!(
        names, ported,
        "the recording and the port name the same functions"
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
        let (store, writer, clock, _pushed, _recorder) = store_for(&case["tables"]);
        let store = if case["replica"] == json!(true) {
            store.with_replicas(Rc::new(|_| true))
        } else {
            store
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
            let answer = if function == "sectionLockFor" {
                repo::skills::section_lock_for(&store, args[0].as_str().unwrap_or_default())
            } else {
                repo::answer(&store, function, &args)
            }
            .unwrap_or_else(|| Err(Thrown(format!("{function} is not answered"))));
            let mut mine = Map::new();
            answered(&mut mine, answer);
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
    assert_eq!(
        called,
        names.iter().map(|name| (*name).to_owned()).collect()
    );
    assert!(calls_made >= 80, "a recording of {calls_made} calls");
}
