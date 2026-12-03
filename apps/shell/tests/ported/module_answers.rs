//! What a module step's run asked the backend until rust/W8.md R3, answered by the core
//! (`supervisor/module_answers.rs`), against what the TypeScript answered
//! (`ported-module-answers.json`, recorded by
//! apps/desktop/src/main/shell/ported.moduleAnswers.test.ts): what a trial grant leaves out, why
//! an unapproved module may not run on an item, and the comments a module posts and the files it
//! attaches, with the comment rows each left.

use std::rc::Rc;
use std::sync::Arc;

use eo_shell::core::store::{Announce, Recorder, Store};
use eo_shell::core::supervisor::module_answers::{
    ModuleVoice, needs_beyond_grant, post_module_attachment, post_module_comment,
    trial_grant_refusal,
};
use eo_shell::ported::write::{Pusher, Writer};
use serde_json::{Value, json};

use super::common;

/// The core's store over a database holding `tables`, its foreign keys off as the recording's.
fn store_with(tables: &Value) -> (Store, Arc<Writer>) {
    let connection = common::migrated();
    connection
        .execute_batch("PRAGMA foreign_keys = OFF")
        .expect("foreign keys off");
    common::load(&connection, tables);
    let writer = Arc::new(
        Writer::from_connection(
            connection,
            Arc::new(common::Frozen(1_750_000_000_000)) as _,
            Arc::new(common::Pushes::default()) as Arc<dyn Pusher>,
        )
        .expect("a writer"),
    );
    writer
        .read(|connection| connection.execute_batch("PRAGMA foreign_keys = OFF"))
        .expect("foreign keys off");
    let store = Store::new(
        Arc::clone(&writer),
        Rc::new(Recorder::default()) as Rc<dyn Announce>,
    );
    (store, writer)
}

#[test]
fn what_a_trial_grant_leaves_out_is_the_typescripts() {
    let recorded = common::fixture("ported-module-answers.json");
    for case in recorded["beyond"].as_array().expect("beyond") {
        assert_eq!(
            json!(needs_beyond_grant(&case["manifest"], &case["granted"])),
            case["beyond"],
            "{case}"
        );
    }
}

#[test]
fn an_unapproved_module_is_refused_as_the_typescript_refuses_it() {
    let recorded = common::fixture("ported-module-answers.json");
    let cases = recorded["refusals"].as_array().expect("refusals");
    assert!(cases.len() > 80, "{} cases", cases.len());
    for case in cases {
        let (store, _writer) = store_with(&json!({ "module_trial_grants": case["grants"] }));
        let refusal = trial_grant_refusal(&store, &case["module"], &case["item"]).expect("read");
        assert_eq!(json!(refusal), case["refusal"], "{case}");
    }
}

#[test]
fn a_modules_comments_and_files_are_written_as_the_typescript_writes_them() {
    let recorded = common::fixture("ported-module-answers.json");
    let written = &recorded["written"];
    let (store, writer) = store_with(&written["tables"]);
    let module_name = written["module"]["name"].as_str().expect("name");
    let voice = ModuleVoice {
        module_name,
        item: &written["item"],
        run_id: written["runId"].as_str().expect("runId"),
    };
    for case in written["comments"].as_array().expect("comments") {
        let said = post_module_comment(
            &store,
            &voice,
            case["key"].as_str().expect("key"),
            case["body"].as_str().expect("body"),
        )
        .expect("posted");
        assert_eq!(said, case["said"], "{case}");
    }
    let query = written["commentQuery"].as_str().expect("query").to_owned();
    let rows = writer
        .read(|connection| {
            let mut statement = connection.prepare(&query)?;
            let names: Vec<String> = statement.column_names().map(str::to_owned).collect();
            let rows = statement.query_map([], |row| {
                let mut fields = serde_json::Map::new();
                for (index, name) in names.iter().enumerate() {
                    let value = match row.get::<_, rusqlite::types::Value>(index)? {
                        rusqlite::types::Value::Text(text) => json!(text),
                        rusqlite::types::Value::Integer(number) => json!(number),
                        _ => Value::Null,
                    };
                    fields.insert(name.clone(), value);
                }
                Ok(Value::Object(fields))
            })?;
            rows.collect::<rusqlite::Result<Vec<Value>>>()
        })
        .expect("the comments");
    assert_eq!(json!(rows), written["commentRows"]);

    let directory =
        std::env::temp_dir().join(format!("eo-ported-module-files-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(directory.join("sub")).expect("a directory");
    let directory = std::fs::canonicalize(&directory).expect("a directory");
    std::fs::write(directory.join("a.txt"), "a\n").expect("a file");
    std::fs::write(directory.join("sub").join("b.md"), "b\n").expect("a file");
    std::os::unix::fs::symlink(directory.join("a.txt"), directory.join("linked.txt"))
        .expect("a link");
    let at = directory.to_string_lossy().into_owned();
    for case in written["attachments"].as_array().expect("attachments") {
        let paths: Vec<String> = case["paths"]
            .as_array()
            .expect("paths")
            .iter()
            .map(|path| path.as_str().expect("path").to_owned())
            .collect();
        let said = post_module_attachment(&store, None, &voice, &paths, "Files.", &at);
        let said = match said {
            Value::String(text) => json!(text.replace(&at, "$DIR")),
            other => other,
        };
        assert_eq!(said, case["said"], "{case}");
    }
    let _ = std::fs::remove_dir_all(&directory);
}
