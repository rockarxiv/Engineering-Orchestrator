//! The git kind's verifying and stacking in Rust (`rust/eo-pack-developer/src/workspace`,
//! rust/W8.md P1b), against the TypeScript's kind (`ported-git-verify.json`, recorded by
//! apps/desktop/src/main/shell/ported.gitVerify.test.ts): one story told with real git in a
//! scratch repository and a scratch remote built by the recording's own commands — branches cut
//! from a dependency's, a tie escalated and answered in the thread, a stacked branch restacked as
//! its dependency moves and once it has merged, `verify` for `implement` (passing, a failing test
//! command, uncommitted work, a commit naming a key a Reference keeps out), `review` and
//! `plan_comment_response`, `artifacts`, what a sandboxed agent may write, and the warning a
//! `reached` edge gets — each step's answer and what it left (the repository's and the remote's
//! branches, and the rows) held to the TypeScript's.
//!
//! `verify` and `artifacts` carry the pack's meaning of the run's action as `coreLoop.ts` gave it
//! (`packAction`), which `kinds_call` works out from the core's `pack_meaning_in_force`: that
//! answer is held to the recording's too. What the kind asks Node while that part is Node's
//! (`kinds.lend`, the repository index) is answered as the TypeScript's kind answered it.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use eo_core::core::supervisor::registry_answers::pack_meaning_in_force;
use eo_core::core::supervisor::side_call_slots::AbortSignal;
use eo_core::pack::Answered;
use eo_pack_developer::workspace::git_kind::GitKind;
use eo_pack_developer::workspace::stack_gate_warning::reached_gate_warning;
use eo_pack_developer::workspace::state::get_item;
use eo_pack_developer::workspace::{Forward, git};
use eo_shell::core::store::{Announce, Recorder, Store};
use eo_shell::ported::write::{Pusher, Writer};
use serde_json::{Value, json};

use super::common;

/// The scratch root: `/tmp/eo-ported-git-` and six characters, as the recording's `mkdtemp` makes
/// it, apart from the checkouts' replay's (`git_kind.rs`).
fn scratch_root() -> String {
    format!("/tmp/eo-ported-git-v{:05}", std::process::id() % 100_000)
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

/// What Node's kind answered during one step, for the part the Rust kind asks it.
#[derive(Default)]
struct Recorded {
    step: RefCell<String>,
    forwards: RefCell<Vec<Value>>,
}

impl Forward for Recorded {
    fn ask(&self, method: &str, args: Value, _cancel: Option<AbortSignal>) -> Answered {
        let step = self.step.borrow().clone();
        let found = self
            .forwards
            .borrow()
            .iter()
            .find(|forward| forward["method"] == method)
            .cloned();
        let answer = match found {
            Some(forward) => {
                assert_eq!(args, forward["args"], "{step}: kinds.{method}'s arguments");
                Ok(forward["answer"].clone())
            }
            None => Err(format!("{step}: the recording has no kinds.{method}")),
        };
        Box::pin(std::future::ready(answer))
    }
}

fn text(value: &Value) -> &str {
    value.as_str().expect("text")
}

/// `git <args>` in `cwd` under `env`, its output.
fn git_in(cwd: &str, args: &[&str], env: &[(String, String)]) -> String {
    let output = std::process::Command::new("git")
        .args(args)
        .current_dir(cwd)
        .envs(
            env.iter()
                .map(|(name, value)| (name.as_str(), value.as_str())),
        )
        .output()
        .expect("git");
    assert!(
        output.status.success(),
        "git {args:?} in {cwd}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("utf-8")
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

/// The run's `packAction` as `kinds_call` works it out, held to what `coreLoop.ts` gave it.
fn pack_action(store: &Store, args: &Value, what: &str) {
    let meaning = store
        .read(|connection| {
            Ok(pack_meaning_in_force(
                connection,
                text(&args["itemId"]),
                args["role"].as_str(),
                text(&args["action"]),
            ))
        })
        .expect("the store")
        .expect("the pack's meaning");
    assert_eq!(
        meaning.map(Value::Bool),
        Some(args["packAction"].clone()),
        "{what}: packMeaningInForce"
    );
}

#[test]
fn the_git_kinds_verifying_and_stacking_are_the_typescripts() {
    let root = scratch_root();
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("the scratch root");
    let recorded = common::fixture("ported-git-verify.json");
    // Every `$ROOT` the recording names is this run's root.
    let recorded: Value =
        serde_json::from_str(&recorded.to_string().replace("$ROOT", &root)).expect("JSON");

    let story_env: Vec<(String, String)> = recorded["env"]
        .as_object()
        .expect("env")
        .iter()
        .map(|(name, value)| (name.clone(), text(value).to_owned()))
        .collect();
    for setup in recorded["setup"].as_array().expect("setup") {
        if let Some(directory) = setup.get("mkdir") {
            std::fs::create_dir_all(text(directory)).expect("a directory");
        } else if let Some(path) = setup.get("write") {
            std::fs::write(text(path), text(&setup["text"])).expect("a file");
        } else {
            let args: Vec<&str> = setup["git"]
                .as_array()
                .expect("git")
                .iter()
                .map(text)
                .collect();
            git_in(text(&setup["cwd"]), &args, &story_env);
        }
    }
    git::set_environment(story_env.clone());

    let (store, writer) = store_with(&recorded["tables"]);
    let worktree_root = text(&recorded["worktreeRoot"]).to_owned();
    let forward = Recorded::default();
    let kind = GitKind {
        store: &store,
        node: &forward,
        worktree_root: Some(&worktree_root),
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");
    let shop = format!("{root}/shop");
    let origin = format!("{root}/origin.git");

    let steps = recorded["steps"].as_array().expect("steps");
    assert!(steps.len() > 40, "{} steps", steps.len());
    for step in steps {
        let what = text(&step["what"]);
        *forward.step.borrow_mut() = what.to_owned();
        *forward.forwards.borrow_mut() = step["forwards"].as_array().cloned().unwrap_or_default();
        let call = &step["call"];
        let answer = runtime.block_on(async {
            if let Some(method) = call.get("kinds") {
                if matches!(text(method), "verify" | "artifacts") {
                    pack_action(&store, &call["args"], what);
                }
                kind.call(text(method), &call["args"], None)
                    .await
                    .unwrap_or_else(|| panic!("{what}: the kind has no kinds.{method}"))
                    .unwrap_or_else(|error| panic!("{what}: {error}"))
            } else if let Some(args) = call.get("git") {
                let args: Vec<&str> = args.as_array().expect("git").iter().map(text).collect();
                git_in(text(&call["cwd"]), &args, &story_env);
                Value::Null
            } else if let Some(statement) = call.get("sql") {
                writer
                    .read(|connection| connection.execute_batch(text(statement)))
                    .expect("the statement");
                Value::Null
            } else if let Some(warn) = call.get("warn") {
                let item = get_item(&store, text(&warn["itemId"]))
                    .expect("the item")
                    .expect("an item");
                let dependency = get_item(&store, text(&warn["dependencyId"]))
                    .expect("the dependency")
                    .expect("a dependency");
                json!(
                    reached_gate_warning(&store, &item, &dependency, text(&warn["stepId"]))
                        .expect("the warning")
                )
            } else {
                std::fs::write(text(&call["write"]), text(&call["text"])).expect("a file");
                Value::Null
            }
        });
        assert_eq!(answer, step["answer"], "{what}: the answer");

        let left = &step["left"];
        let branches = [
            "for-each-ref",
            "--format=%(refname) %(objectname)",
            "refs/heads",
        ];
        assert_eq!(
            git_in(&shop, &branches, &story_env),
            text(&left["branches"]),
            "{what}: the branches"
        );
        assert_eq!(
            git_in(&origin, &branches, &story_env),
            text(&left["remote"]),
            "{what}: the remote's branches"
        );
        for (name, sql) in recorded["queries"].as_object().expect("queries") {
            assert_eq!(query(&writer, text(sql)), left[name], "{what}: {name}");
        }
    }
    git::set_environment(Vec::new());
    let _ = std::fs::remove_dir_all(&root);
}
