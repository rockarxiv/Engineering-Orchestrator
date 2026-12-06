//! The repository index in Rust (`rust/eo-pack-developer/src/repository_intelligence`, rust/W8.md
//! P3a), against the TypeScript's (`ported-repository-index.json`, recorded by
//! apps/desktop/src/main/shell/ported.repositoryIndex.test.ts): one story told on a machine with
//! no CodeWiki binary in EO's cache — the switch fingerprinted, `repositoryIntelligence:getConfig/
//! setConfig`, what the git kind's `lend` and `syncIndex` decide about an index, the index step's
//! skips, and the indexer's half of a person's press — each step's answer and the rows it left
//! held to the TypeScript's, with the feature off, on where EO has fetched nothing, and on a
//! machine upstream publishes nothing for. With a binary in the cache: `index_for_agents.rs`.

use std::rc::Rc;
use std::sync::Arc;

use eo_pack_developer::answering::{require_agent, require_item};
use eo_pack_developer::repository_intelligence::{
    IndexStep, binary, channels, delivery, doors, fingerprint, index_step,
};
use eo_shell::core::store::{Announce, Recorder, Store};
use eo_shell::ported::write::{Pusher, Writer};
use serde_json::{Value, json};

use super::common;

/// The scratch root: `/tmp/eo-ported-index-` and six characters, as the recording's `mkdtemp`
/// makes it.
fn scratch_root() -> String {
    format!("/tmp/eo-ported-index-r{:05}", std::process::id() % 100_000)
}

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

fn text(value: &Value) -> &str {
    value.as_str().expect("text")
}

/// Every row a query reads, as `db.all` answers it.
fn query(writer: &Writer, sql: &str) -> Value {
    let rows = writer
        .read(|connection| {
            let mut statement = connection.prepare(sql)?;
            let names: Vec<String> = statement.column_names().map(str::to_owned).collect();
            let rows = statement.query_map([], |row| {
                let mut fields = serde_json::Map::new();
                for (index, name) in names.iter().enumerate() {
                    let value = match row.get::<_, rusqlite::types::Value>(index)? {
                        rusqlite::types::Value::Text(text) => json!(text),
                        rusqlite::types::Value::Integer(number) => json!(number),
                        rusqlite::types::Value::Real(number) => json!(number),
                        _ => Value::Null,
                    };
                    fields.insert(name.clone(), value);
                }
                Ok(Value::Object(fields))
            })?;
            rows.collect::<rusqlite::Result<Vec<Value>>>()
        })
        .expect("rows");
    Value::Array(rows)
}

/// The item and the agent's name a turn names.
fn turn_of(store: &Store, args: &Value) -> (Value, String) {
    store
        .read(|connection| {
            let item = require_item(connection, &args["itemId"]).expect("the item");
            let agent = require_agent(connection, &args["agentId"]).expect("the agent");
            Ok((item, text(&agent["name"]).to_owned()))
        })
        .expect("a read")
}

#[test]
fn the_repository_index_is_the_typescripts() {
    let root = scratch_root();
    let _ = std::fs::remove_dir_all(&root);
    let recorded = common::fixture("ported-repository-index.json");
    // Every `$ROOT` the recording names is this run's root.
    let recorded: Value =
        serde_json::from_str(&recorded.to_string().replace("$ROOT", &root)).expect("JSON");

    let (store, writer) = store_with(&recorded["tables"]);
    let worktree_root = text(&recorded["worktreeRoot"]).to_owned();
    let intelligence = std::path::PathBuf::from(text(&recorded["intelligenceRoot"]));
    // Every checkout but the second item's is on disk, as the recording made them.
    for key in ["SHOP-1", "SHOP-3", "SHOP-4", "SHOP-5"] {
        std::fs::create_dir_all(format!("{worktree_root}/{key}")).expect("a checkout");
    }
    binary::pretend_machine(Some(("linux", "x64")));

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");
    let now = || 1_750_000_000_000;
    let lender = delivery::Delivery {
        store: &store,
        root: &intelligence,
        supervise: None,
        signal: None,
        now: &now,
    };

    let steps = recorded["steps"].as_array().expect("steps");
    assert!(steps.len() > 40, "{} steps", steps.len());
    for step in steps {
        let what = text(&step["what"]);
        let call = &step["call"];
        let answer = if call.get("fingerprint").is_some() {
            fingerprint(&store).expect("the fingerprint")
        } else if let Some(channel) = call.get("channel") {
            channels::answer(
                &store,
                text(channel),
                call.get("payload"),
                Some(&worktree_root),
            )
            .unwrap_or_else(|| panic!("{what}: no {channel}"))
        } else if let Some(args) = call.get("lend") {
            let (item, agent_name) = turn_of(&store, args);
            runtime
                .block_on(lender.lend(&delivery::Turn {
                    item: &item,
                    agent_name: &agent_name,
                    worktree_path: text(&args["cwd"]),
                }))
                .expect("lend")
        } else if let Some(args) = call.get("syncIndex") {
            let (item, agent_name) = turn_of(&store, args);
            runtime
                .block_on(lender.sync_index(&delivery::Turn {
                    item: &item,
                    agent_name: &agent_name,
                    worktree_path: text(&args["cwd"]),
                }))
                .expect("syncIndex")
        } else if let Some(args) = call.get("indexStep") {
            let item = store
                .read(|connection| Ok(require_item(connection, &args["itemId"])))
                .expect("a read")
                .expect("the item");
            let step = IndexStep {
                root: &intelligence,
                worktree_root: Some(&worktree_root),
                signal: None,
                now: &now,
            };
            runtime
                .block_on(index_step(&store, &step, &json!({ "ensure": null }), &item))
                .expect("the index step")
                .unwrap_or_else(|| panic!("{what}: handed to Node"))
        } else if let Some(id) = call.get("prepare") {
            match doors::prepare(&store, &intelligence, Some(&worktree_root), text(id))
                .expect("prepare")
            {
                doors::Prepared::Answer(answer) => answer,
                doors::Prepared::Node => panic!("{what}: handed to Node"),
            }
        } else if let Some(args) = call.get("finish") {
            match doors::finish(text(&args["id"]), args["refused"].as_str()) {
                doors::Finished::Answer(Ok(answer)) => answer,
                doors::Finished::Answer(Err(thrown)) => json!({ "thrown": thrown }),
                doors::Finished::Node => panic!("{what}: handed to Node"),
                doors::Finished::Held(_) => panic!("{what}: held with no binary"),
            }
        } else if let Some(machine) = call.get("machine") {
            binary::pretend_machine(Some((text(&machine["platform"]), text(&machine["arch"]))));
            Value::Null
        } else {
            writer
                .read(|connection| connection.execute_batch(text(&call["sql"])))
                .expect("the statement");
            Value::Null
        };
        assert_eq!(answer, step["answer"], "{what}: the answer");
        for (name, sql) in recorded["queries"].as_object().expect("queries") {
            assert_eq!(
                query(&writer, text(sql)),
                step["left"][name],
                "{what}: {name}"
            );
        }
    }
    binary::pretend_machine(None);
    let _ = std::fs::remove_dir_all(&root);
}

/// A press that needs the binary is Node's whole, and in flight until its `finish`: a second
/// press is turned away here meanwhile, and the `finish` is handed on with it.
#[test]
fn a_press_that_needs_the_binary_is_nodes_whole() {
    let root = format!("{}-press", scratch_root());
    let _ = std::fs::remove_dir_all(&root);
    let recorded = common::fixture("ported-repository-index.json");
    let recorded: Value =
        serde_json::from_str(&recorded.to_string().replace("$ROOT", &root)).expect("JSON");
    let (store, _writer) = store_with(&recorded["tables"]);
    let worktree_root = text(&recorded["worktreeRoot"]).to_owned();
    std::fs::create_dir_all(format!("{worktree_root}/SHOP-1")).expect("a checkout");
    let intelligence = std::path::PathBuf::from(text(&recorded["intelligenceRoot"]));
    store
        .write(|connection| {
            connection.execute_batch(
                "INSERT INTO app_settings (key, value, updated_at) \
                 VALUES ('repositoryIntelligence.enabled', 'true', 1750000000000)",
            )
        })
        .expect("the switch on");
    let ready =
        text(&recorded["steps"][1]["answer"]["data"]["repositories"][0]["indexes"][0]["id"])
            .to_owned();
    binary::pretend_machine(Some(("linux", "x64")));

    // EO has fetched nothing yet: the download is Node's.
    let first = doors::prepare(&store, &intelligence, Some(&worktree_root), &ready);
    assert_eq!(first.expect("prepare"), doors::Prepared::Node);
    let again = doors::prepare(&store, &intelligence, Some(&worktree_root), &ready);
    assert_eq!(
        again.expect("prepare"),
        doors::Prepared::Answer(json!({
            "ok": false,
            "problem": "EO is already working on that index. It will say what happened when it has finished.",
        }))
    );
    assert_eq!(
        doors::finish(&ready, None),
        doors::Finished::Node,
        "Node holds the press"
    );
    // Finished, the press is no longer in flight, and a refusal from Node ends one too.
    assert_eq!(
        doors::prepare(&store, &intelligence, Some(&worktree_root), &ready).expect("prepare"),
        doors::Prepared::Node
    );
    doors::node_prepared(&ready, &Ok(json!({ "ok": false, "problem": "no" })));
    assert_eq!(
        doors::finish(&ready, Some("held")),
        doors::Finished::Answer(Ok(json!({ "ok": false, "index": null, "problem": "held" })))
    );

    // So is the index step where EO has fetched nothing: the download is Node's
    // (`binary/install.ts`). With the binary cached the step, the lend and the sync are the
    // Rust's whole (rust/W8.md P3b), which `index_for_agents.rs` replays.
    let item = store
        .read(|connection| {
            connection.query_row("SELECT id FROM items WHERE key = 'SHOP-1'", [], |row| {
                row.get::<_, String>(0)
            })
        })
        .expect("the item");
    let item = store
        .read(|connection| Ok(require_item(connection, &json!(item))))
        .expect("a read")
        .expect("the item");
    let now = || 1_750_000_000_000;
    let step = IndexStep {
        root: &intelligence,
        worktree_root: Some(&worktree_root),
        signal: None,
        now: &now,
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");
    assert_eq!(
        runtime
            .block_on(index_step(&store, &step, &json!({ "ensure": null }), &item))
            .expect("the step"),
        None
    );
    binary::pretend_machine(None);
    let _ = std::fs::remove_dir_all(&root);
}
