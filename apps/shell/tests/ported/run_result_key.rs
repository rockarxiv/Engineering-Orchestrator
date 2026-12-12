//! Which declared result a finished run produced, as a module reads it (rust/W8.md LE-2), against
//! what the TypeScript's `moduleItemReader(db, { resultKey: createRunResultKey(db) })` answered
//! (`ported-run-result-key.json`, recorded by
//! apps/desktop/src/main/shell/ported.runResultKey.test.ts): every item's `ctx.runs()` through
//! the core's `StoreReads`, each run's `resultKey` read by the developer pack in Rust where it
//! claims the action (`Pack::run_result_key`) and as the run reported it everywhere else. The
//! same reading is `ctx.run.cameFrom.result` (`module_answers::module_run_context`).

use std::sync::Arc;

use super::common;
use eo_shell::core::jobs::reads::StoreReads;
use eo_shell::core::jobs::run_module::ItemReads;

#[test]
fn a_modules_reading_of_each_runs_result_is_the_typescripts() {
    let recorded = common::fixture("ported-run-result-key.json");
    let connection = common::migrated();
    connection
        .execute_batch("PRAGMA foreign_keys = OFF")
        .expect("foreign keys off");
    common::load(&connection, &recorded["tables"]);
    let store = eo_shell::ported::store::Store::from_connection(connection).expect("a store");
    store
        .read(|connection| connection.execute_batch("PRAGMA foreign_keys = OFF"))
        .expect("foreign keys off");
    let reads = StoreReads::new(Arc::new(store), None);
    let mut failures = Vec::new();
    let mut read = 0;
    for item in recorded["items"].as_array().expect("items") {
        let key = item["key"].as_str().expect("a key");
        let runs = reads.runs(key).expect("the runs");
        read += runs.as_array().map_or(0, Vec::len);
        if runs != item["runs"] {
            let differ: Vec<String> = match (runs.as_array(), item["runs"].as_array()) {
                (Some(got), Some(held)) if got.len() == held.len() => got
                    .iter()
                    .zip(held)
                    .filter(|(got, held)| got != held)
                    .map(|(got, held)| format!("  {got}\n    recorded {held}"))
                    .collect(),
                _ => vec![format!("  {runs}\n    recorded {}", item["runs"])],
            };
            failures.push(format!("{key}:\n{}", differ.join("\n")));
        }
    }
    assert!(read > 20, "{read} runs read");
    assert!(
        failures.is_empty(),
        "ctx.runs() differs:\n{}",
        failures.join("\n")
    );
}
