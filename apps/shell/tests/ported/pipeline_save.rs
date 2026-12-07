//! W8 C4a: `pipeline:save` and `pipeline:validate`, replayed against what the TypeScript's real
//! handlers answered, wrote, pushed and asked of the engine
//! (`apps/desktop/src/main/shell/ported.pipelineSave.test.ts` →
//! `fixtures/ported-pipeline-save.json`). Ids either side minted are renamed in order of first
//! appearance, whole or inside a JSON column, as `pipeline_sections` renames them.

use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

use eo_shell::core::ManualClock;
use eo_shell::core::channels::Channels;
use eo_shell::core::channels::live::LiveSupervisor;
use eo_shell::core::channels::pipelines::{self, Answered};
use eo_shell::core::store::Recorder;
use eo_shell::ported::write::{Pusher, Writer};
use serde_json::{Value, json};

use super::common;
use super::core_channels::{Pushed, Table};
use super::pipeline_sections::{known_ids, minted, store};

#[test]
fn pipeline_save_and_validate_answer_and_write_as_the_typescript_does() {
    let recording = common::fixture("ported-pipeline-save.json");
    let channels: Vec<&str> = recording["channels"]
        .as_array()
        .expect("channels")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        channels
            .iter()
            .all(|channel| pipelines::CHANNELS.contains(channel)),
        "every channel recorded is one C4a answers"
    );
    let tables: Vec<String> = recording["tables"]
        .as_array()
        .expect("tables")
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("a runtime");
    let mut calls_made = 0;
    for case in recording["cases"].as_array().expect("cases") {
        let what = case["what"].as_str().unwrap_or_default();
        let replica = case.get("replica") == Some(&Value::Bool(true));
        let connection = common::migrated();
        common::load(&connection, &case["tables"]);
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
        let recorder = Rc::new(Recorder::default());
        let statements = store(&writer, &recorder, replica);
        let engine = Rc::new(Table::default());
        let handlers = Channels::new(
            store(&writer, &recorder, replica),
            Rc::clone(&engine) as Rc<dyn LiveSupervisor>,
        );

        let mut known = HashSet::new();
        known_ids(&case["tables"], &mut known);
        let mut ours = Vec::new();
        let mut theirs = Vec::new();
        for call in case["calls"].as_array().expect("calls") {
            known_ids(call.get("payload").unwrap_or(&Value::Null), &mut known);
            if let Some(statement) = call.get("sql").and_then(Value::as_str) {
                statements
                    .write(|connection| connection.execute_batch(statement))
                    .expect("the statement runs");
                continue;
            }
            clock.set(call["now"].as_i64().expect("now"));
            let channel = call["channel"].as_str().expect("channel");
            let result = runtime.block_on(
                handlers
                    .answer_later(channel, call.get("payload"))
                    .unwrap_or_else(|| panic!("{channel} is answered here")),
            );
            let fired = recorder.take();
            ours.push(json!({
                "result": result,
                "effects": fired
                    .iter()
                    .filter_map(|fired| fired.announcement())
                    .map(|announcement| announcement.to_effect())
                    .collect::<Vec<_>>(),
                "pushes": std::mem::take(&mut *pushed.0.lock().expect("pushes")),
                "engine": std::mem::take(&mut *engine.asked.borrow_mut()),
            }));
            theirs.push(json!({
                "result": call["result"],
                "effects": call["effects"],
                "pushes": call["pushes"],
                "engine": call["engine"],
            }));
            calls_made += 1;
        }
        let after = writer
            .read(|connection| Ok(common::snapshot(connection, &tables)))
            .expect("the rows after");
        let mut our_names = Vec::new();
        let mut their_names = Vec::new();
        let ours = minted(
            &json!({ "calls": ours, "after": after }),
            &known,
            &mut our_names,
        );
        let theirs = minted(
            &json!({ "calls": theirs, "after": case["after"] }),
            &known,
            &mut their_names,
        );
        let asked: Vec<&Value> = case["calls"]
            .as_array()
            .expect("calls")
            .iter()
            .filter(|call| call.get("sql").is_none())
            .collect();
        for (index, (mine, recorded)) in ours["calls"]
            .as_array()
            .expect("calls")
            .iter()
            .zip(theirs["calls"].as_array().expect("calls"))
            .enumerate()
        {
            let call = asked[index];
            assert_eq!(
                mine,
                recorded,
                "{what}, call {index} ({} {})",
                call["channel"],
                call.get("payload")
                    .map(Value::to_string)
                    .unwrap_or_default()
            );
        }
        for table in &tables {
            assert_eq!(
                ours["after"][table], theirs["after"][table],
                "{what}: the rows of {table}"
            );
        }
    }
    assert!(calls_made > 45, "a recording of {calls_made} calls");
}

/// A module entry rule naming a module this installation catalogues: whether it can run here is
/// the module host's to say, so the save is the backend's whole.
#[test]
fn a_save_whose_entry_rule_runs_a_catalogued_module_is_handed_back() {
    let connection = common::migrated();
    connection
        .execute_batch(
            "INSERT INTO projects (id, name, key_prefix, created_at, updated_at) VALUES ('p', 'Shop', 'SHOP', 1, 1);
             INSERT INTO pipelines (id, project_id, name, position, created_at, updated_at) VALUES ('pipe', 'p', 'Delivery', 1, 1, 1);
             INSERT INTO modules (id, slug, name, description, code, manifest, source, approved_at, created_at, updated_at)
               VALUES ('m', 'lint', 'Lint', 'Lints.', 'export default 1', '{\"name\":\"Lint\",\"description\":\"Lints.\",\"inputs\":{},\"results\":[\"done\"]}', 'user', 2, 1, 1);",
        )
        .expect("the rows");
    let writer = Arc::new(
        Writer::from_connection(
            connection,
            Arc::new(common::Frozen(1)) as _,
            Arc::new(Pushed::default()) as Arc<dyn Pusher>,
        )
        .expect("a writer"),
    );
    let store = store(&writer, &Rc::new(Recorder::default()), false);
    let engine = Table::default();
    let step = json!({
        "id": "s", "pipelineId": "pipe", "position": 0, "name": "Done", "type": "user",
        "entryAction": null, "instructionsSummary": null, "isTerminal": true, "planMode": false,
    });
    let payload = |module: &str| {
        json!({
            "pipelineId": "pipe", "steps": [step], "routes": [], "entryStepId": "s",
            "entryRules": [{ "kind": "module", "module": module }],
        })
    };
    let answered = pipelines::answer_with(&store, &engine, "pipeline:save", Some(&payload("m")));
    assert!(matches!(answered, Some(Answered::HandBack)));
    // A module nobody catalogues is the validator's to refuse, here.
    let answered =
        pipelines::answer_with(&store, &engine, "pipeline:save", Some(&payload("nowhere")));
    assert!(matches!(answered, Some(Answered::Envelope(answer)) if answer["ok"] == json!(true)));
}

/// Told whether this process runs modules (W8 LA-2), a save judges a module rule itself, as
/// `moduleRulesUnrunnableHere` does: no host refuses it, and so does a binary the module needs
/// that is not on the search path; a module whose binaries are all here is not refused for them.
#[test]
fn a_save_told_about_its_module_host_judges_a_module_rule_here() {
    let connection = common::migrated();
    connection
        .execute_batch(
            "INSERT INTO projects (id, name, key_prefix, created_at, updated_at) VALUES ('p', 'Shop', 'SHOP', 1, 1);
             INSERT INTO pipelines (id, project_id, name, position, created_at, updated_at) VALUES ('pipe', 'p', 'Delivery', 1, 1, 1);
             INSERT INTO modules (id, slug, name, description, code, manifest, source, approved_at, created_at, updated_at)
               VALUES ('gone', 'lint', 'Lint', 'Lints.', 'export default 1', '{\"name\":\"Lint\",\"description\":\"Lints.\",\"inputs\":{},\"results\":[\"pass\",\"refuse\"],\"entryCheck\":true,\"needs\":{\"bin\":[\"eo-surely-not-installed\",\"eo-nor-this\"]}}', 'user', 2, 1, 1),
                      ('here', 'shell', 'Shell', 'Shells.', 'export default 1', '{\"name\":\"Shell\",\"description\":\"Shells.\",\"inputs\":{},\"results\":[\"pass\",\"refuse\"],\"entryCheck\":true,\"needs\":{\"bin\":[\"sh\"]}}', 'user', 2, 1, 1);",
        )
        .expect("the rows");
    let writer = Arc::new(
        Writer::from_connection(
            connection,
            Arc::new(common::Frozen(1)) as _,
            Arc::new(Pushed::default()) as Arc<dyn Pusher>,
        )
        .expect("a writer"),
    );
    let store = store(&writer, &Rc::new(Recorder::default()), false);
    let engine = Table::default();
    let step = json!({
        "id": "s", "pipelineId": "pipe", "position": 0, "name": "Done", "type": "user",
        "entryAction": null, "instructionsSummary": null, "isTerminal": true, "planMode": false,
    });
    let problems = |module: &str, host: bool| -> Vec<String> {
        let payload = json!({
            "pipelineId": "pipe", "steps": [step], "routes": [], "entryStepId": "s",
            "entryRules": [{ "kind": "module", "module": module }],
        });
        match pipelines::answer_with_host(
            &store,
            &engine,
            "pipeline:save",
            Some(&payload),
            Some(host),
        ) {
            Some(Answered::Envelope(answer)) => answer["data"]["problems"]
                .as_array()
                .expect("problems")
                .iter()
                .filter_map(|problem| problem["message"].as_str().map(str::to_owned))
                .filter(|message| message.contains("which this record cannot run"))
                .collect(),
            _ => panic!("the save of {module} is answered here"),
        }
    };
    assert_eq!(
        problems("gone", false),
        [
            "The entry rule runs \"Lint\", which this record cannot run: EO here has no module host to run it on."
        ]
    );
    assert_eq!(
        problems("gone", true),
        [
            "The entry rule runs \"Lint\", which this record cannot run: eo-surely-not-installed, eo-nor-this are not installed here."
        ]
    );
    assert!(problems("here", true).is_empty());
}
