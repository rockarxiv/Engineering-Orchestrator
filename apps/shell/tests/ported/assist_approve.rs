//! Approve and publish on a draft card and Publish on a trial's publish card
//! (rust/eo-core/src/core/channels/assist_approve.rs, rust/W8.md LC-1) against what the TypeScript
//! does, recorded by `apps/desktop/src/main/shell/ported.assistApprove.test.ts`.
//!
//! Each case's rows loaded into a migrated database and its steps taken in order: each assistant
//! turn's rows written as the recording wrote them, Approve design pressed through the core's view,
//! and each publish press answered with the module test runner and the trial's discard answered
//! from the press's own table, in one list with the engine's nudges, as the recording keeps them.
//! The answer, every question asked (with what it answered), the pushes and every table after
//! must be the TypeScript's.

use std::collections::{BTreeSet, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use eo_shell::core::ManualClock;
use eo_shell::core::channels::assist_approve::{self, Seams};
use eo_shell::core::channels::assist_view::{self, AssistView};
use eo_shell::core::channels::live::LiveSupervisor;
use eo_shell::core::roles::conversation_view::NoDrafts;
use eo_shell::core::roles::module_reads::{get_module, list_module_tests, module_test_fingerprint};
use eo_shell::core::store::{Announce, Outcome, Recorder, Store};
use eo_shell::core::supervisor::seams::LocalFuture;
use eo_shell::ported::write::{Pusher, Writer};
use serde_json::{Value, json};

use super::common;
use super::core_channels::{Pushed, Table, minted, strings};

/// The runner and the discard, asked of the same table as the engine's nudges.
struct Answered(Rc<Table>, Rc<Store>);

impl Seams for Answered {
    /// The recorded run, its fingerprint and its cases' ids restated over what this database saved:
    /// a trial copy's cases are minted anew, so a hash of the recording's ids would be of ids this
    /// replay never had (the recorder names it). The recorder takes both from what is saved too,
    /// so nothing the press checks is lost.
    fn run_tests(&self, module_id: &str) -> LocalFuture<Value> {
        let mut answer = self.0.ask("runTests", vec![json!(module_id)], true);
        if answer["fingerprint"].is_string()
            && let Some(module) = get_module(&self.1, module_id).expect("the module")
        {
            let cases = list_module_tests(&self.1, module_id).expect("the cases");
            for (ran, case) in answer["run"]["cases"]
                .as_array_mut()
                .into_iter()
                .flatten()
                .zip(&cases)
            {
                ran["id"] = case["id"].clone();
            }
            // What was asked keeps the recording's hash; the press is handed this database's.
            if let Some(asked) = self.0.asked.borrow_mut().last_mut() {
                asked["returned"] = answer.clone();
            }
            answer["fingerprint"] = json!(module_test_fingerprint(&module, &cases));
        }
        Box::pin(std::future::ready(answer))
    }
    /// The recorded discard, its deleted items restated as the recorder takes them: the trial's
    /// items in this database, which a replay mints anew.
    fn discard_trial(&self, trial_pipeline_id: &str) -> LocalFuture<Outcome<Option<Value>>> {
        let mut answer = self
            .0
            .ask("discardTrial", vec![json!(trial_pipeline_id)], true);
        if answer["deletedItemIds"].is_array() {
            let id = trial_pipeline_id.to_owned();
            let items: Vec<Value> = self
                .1
                .read(move |connection| {
                    let mut statement = connection
                        .prepare("SELECT id FROM items WHERE pipeline_id = ?1 ORDER BY rowid")?;
                    let rows = statement.query_map([&id], |row| row.get::<_, String>(0))?;
                    rows.map(|row| row.map(Value::String)).collect()
                })
                .expect("the trial's items");
            answer["deletedItemIds"] = Value::Array(items);
            if let Some(asked) = self.0.asked.borrow_mut().last_mut() {
                asked["returned"] = answer.clone();
            }
        }
        Box::pin(std::future::ready(Ok(Some(answer))))
    }
}

/// A trial copy's slug ends in the last eight of its own id (`forkModuleForTrial`): checked here,
/// and named by the id so the copy's minted name stands for both.
fn slugs_by_id(value: &Value) -> Value {
    match value {
        Value::Object(fields) => {
            let mut fields = fields.clone();
            if let (Some(Value::String(id)), Some(Value::String(slug))) =
                (fields.get("id").cloned(), fields.get("slug").cloned())
                && let Some((name, tail)) = slug.rsplit_once("-trial-")
            {
                assert!(
                    id.ends_with(tail),
                    "the trial copy {slug} is not named by its id {id}"
                );
                fields.insert("slug".into(), json!(format!("{name}-trial-{id}")));
            }
            for entry in fields.values_mut() {
                *entry = slugs_by_id(entry);
            }
            Value::Object(fields)
        }
        Value::Array(items) => Value::Array(items.iter().map(slugs_by_id).collect()),
        other => other.clone(),
    }
}

#[test]
fn approve_and_publish_and_a_trials_publish_answer_write_push_and_ask_as_the_typescript_does() {
    let recording = common::fixture("ported-assist-approve.json");
    let tables: Vec<String> = recording["tables"]
        .as_array()
        .expect("tables")
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    let mut seen = BTreeSet::new();
    for case in recording["cases"].as_array().expect("cases") {
        let what = case["what"].as_str().unwrap_or_default();
        let connection = common::migrated();
        common::load(&connection, &case["tables"]);
        connection
            .execute_batch("PRAGMA foreign_keys = ON;")
            .expect("foreign keys");
        let clock = Arc::new(ManualClock::new(0));
        let pushed = Arc::new(Pushed::default());
        let writer = Arc::new(
            Writer::from_connection(
                connection,
                Arc::clone(&clock) as _,
                Arc::clone(&pushed) as Arc<dyn Pusher>,
            )
            .expect("a writer"),
        );
        let store = Rc::new(Store::new(
            Arc::clone(&writer),
            Rc::new(Recorder::default()) as Rc<dyn Announce>,
        ));
        let table = Rc::new(Table::default());
        let view = Rc::new(AssistView::new(
            std::rc::Weak::new(),
            Arc::new(|| true),
            Rc::clone(&store),
            Rc::clone(&table) as Rc<dyn LiveSupervisor>,
            Rc::new(NoDrafts),
        ));
        assist_view::set_installed(Some(Rc::clone(&view)));
        let seams = Answered(Rc::clone(&table), Rc::clone(&store));
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("a runtime");
        let mut known = HashSet::new();
        strings(&case["tables"], &mut known);
        let mut ours = Vec::new();
        let mut theirs = Vec::new();
        for step in case["steps"].as_array().expect("steps") {
            match step["do"].as_str().expect("a step") {
                "turn" => {
                    strings(&step["rows"], &mut known);
                    writer
                        .write(|transaction| {
                            common::append(transaction, &step["rows"]);
                            Ok(())
                        })
                        .expect("the turn's rows");
                    continue;
                }
                "sql" => {
                    writer
                        .write(|transaction| {
                            for statement in step["statements"].as_array().expect("statements") {
                                transaction.execute_batch(statement.as_str().expect("sql"))?;
                            }
                            Ok(())
                        })
                        .expect("the statements");
                    continue;
                }
                _ => {}
            }
            strings(&step["payload"], &mut known);
            let channel = step["channel"].as_str().expect("channel");
            seen.insert(channel.to_owned());
            clock.set(step["now"].as_i64().expect("now"));
            table.load(&step["asked"]);
            let payload = Some(&step["payload"]);
            let result = if assist_approve::CHANNELS.contains(&channel) {
                runtime.block_on(assist_approve::answer_with(&view, &seams, channel, payload))
            } else {
                runtime.block_on(view.answer(channel, payload))
            };
            ours.push(json!({
                "result": result,
                "asked": table.asked.borrow().clone(),
                "pushes": std::mem::take(&mut *pushed.0.lock().expect("pushes")),
            }));
            theirs.push(json!({
                "result": step["result"],
                "asked": step["asked"],
                "pushes": step["pushes"],
            }));
        }
        assist_view::set_installed(None);
        let after = writer
            .read(|connection| Ok(common::snapshot(connection, &tables)))
            .expect("the rows after");
        let mut our_names = Vec::new();
        let mut their_names = Vec::new();
        let ours = minted(
            &slugs_by_id(&json!({ "steps": ours, "after": after })),
            &known,
            &mut our_names,
        );
        let theirs = minted(
            &slugs_by_id(&json!({ "steps": theirs, "after": case["after"] })),
            &known,
            &mut their_names,
        );
        for table in &tables {
            assert_eq!(
                ours["after"][table], theirs["after"][table],
                "{what}: the rows of {table}"
            );
        }
        for (index, (mine, recorded)) in ours["steps"]
            .as_array()
            .expect("steps")
            .iter()
            .zip(theirs["steps"].as_array().expect("steps"))
            .enumerate()
        {
            assert_eq!(mine, recorded, "{what}, press {index}");
        }
    }
    let mut expected: Vec<String> = recording["channels"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    expected.push("assist:approveDesign".into());
    expected.sort_unstable();
    assert_eq!(
        seen.into_iter().collect::<Vec<_>>(),
        expected,
        "every press this slice ports is recorded"
    );
}
