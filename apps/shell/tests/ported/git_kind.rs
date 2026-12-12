//! The git kind's checkouts in Rust (`rust/eo-pack-developer/src/workspace`, rust/W8.md P1a),
//! against the TypeScript's kind (`ported-git-kind.json`, recorded by
//! apps/desktop/src/main/shell/ported.gitKind.test.ts): one story told with real git in a scratch
//! repository built by the recording's own commands — `prepare` in both modes, `attach` for three
//! roles and the sync at handover by attachment, `release` settled and collected, the stale sweep,
//! reference checkouts, `capacityKeyOf`, `items.heldWorktrees/removeWorktree/
//! releaseReferenceCheckouts` and `worktrees:list/release` — each step's answer and what it left
//! (the repository's worktrees and branches, its `info/exclude`, and the rows) held to the
//! TypeScript's. What the kind asks Node while those parts are Node's is answered as the
//! TypeScript's kind answered it, and the arguments it asks with are held to the recording's. The
//! story ends with the `create_worktree` step as the core asks it of the pack (`builtins.run`,
//! rust/W8.md LF-3).

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use eo_core::core::supervisor::side_call_slots::AbortSignal;
use eo_core::pack::Answered;
use eo_pack_developer::workspace::git_kind::{GitKind, capacity_key_of};
use eo_pack_developer::workspace::{Forward, channels, create_worktree_step, git, item_work};
use eo_shell::core::store::{Announce, Recorder, Store};
use eo_shell::ported::write::{Pusher, Writer};
use serde_json::{Value, json};

use super::common;

/// The scratch root: `/tmp/eo-ported-git-` and six characters, as the recording's `mkdtemp` makes
/// it, so a checkout's size (its `.git` file names the root) is the recording's number.
fn scratch_root() -> String {
    format!("/tmp/eo-ported-git-r{:05}", std::process::id() % 100_000)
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

/// What Node's kind answered during one step, for the parts the Rust kind asks it.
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

#[test]
fn the_git_kinds_checkouts_are_the_typescripts() {
    let root = scratch_root();
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("the scratch root");
    let recorded = common::fixture("ported-git-kind.json");
    // Every `$ROOT` the recording names is this run's root.
    let recorded: Value =
        serde_json::from_str(&recorded.to_string().replace("$ROOT", &root)).expect("JSON");

    let story_env: Vec<(String, String)> = recorded["env"]
        .as_object()
        .expect("env")
        .iter()
        .map(|(name, value)| (name.clone(), text(value).to_owned()))
        .collect();
    let mut commit_env = story_env.clone();
    commit_env.extend(
        recorded["commitEnv"]
            .as_object()
            .expect("commitEnv")
            .iter()
            .map(|(name, value)| (name.clone(), text(value).to_owned())),
    );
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
            git_in(text(&setup["cwd"]), &args, &commit_env);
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

    let steps = recorded["steps"].as_array().expect("steps");
    assert!(steps.len() > 30, "{} steps", steps.len());
    for step in steps {
        let what = text(&step["what"]);
        *forward.step.borrow_mut() = what.to_owned();
        *forward.forwards.borrow_mut() = step["forwards"].as_array().cloned().unwrap_or_default();
        let call = &step["call"];
        let answer = runtime.block_on(async {
            if let Some(method) = call.get("kinds") {
                kind.call(text(method), &call["args"], None)
                    .await
                    .unwrap_or_else(|| panic!("{what}: the kind has no kinds.{method}"))
                    .unwrap_or_else(|error| panic!("{what}: {error}"))
            } else if let Some(method) = call.get("items") {
                item_work::call(&store, text(method), &call["args"], Some(&worktree_root))
                    .await
                    .unwrap_or_else(|| panic!("{what}: no items.{method}"))
                    .unwrap_or_else(|error| panic!("{what}: {error}"))
            } else if let Some(channel) = call.get("channel") {
                channels::answer(
                    &store,
                    text(channel),
                    Some(&call["payload"]),
                    Some(&worktree_root),
                )
                .await
                .unwrap_or_else(|| panic!("{what}: no {channel}"))
            } else if let Some(args) = call.get("builtin") {
                create_worktree_step::run(&store, Some(&worktree_root), args, None)
                    .await
                    .unwrap_or_else(|thrown| json!({ "thrown": thrown }))
            } else if let Some(item) = call.get("capacityKeyOf") {
                capacity_key_of(&store, item).expect("capacityKeyOf")
            } else if let Some(statement) = call.get("sql") {
                writer
                    .read(|connection| connection.execute_batch(text(statement)))
                    .expect("the statement");
                Value::Null
            } else {
                std::fs::write(text(&call["write"]), text(&call["text"])).expect("a file");
                Value::Null
            }
        });
        assert_eq!(answer, step["answer"], "{what}: the answer");

        let left = &step["left"];
        assert_eq!(
            git_in(&shop, &["worktree", "list", "--porcelain"], &story_env),
            text(&left["worktrees"]),
            "{what}: the worktrees"
        );
        assert_eq!(
            git_in(
                &shop,
                &[
                    "for-each-ref",
                    "--format=%(refname) %(objectname)",
                    "refs/heads"
                ],
                &story_env
            ),
            text(&left["branches"]),
            "{what}: the branches"
        );
        assert_eq!(
            std::fs::read_to_string(format!("{shop}/.git/info/exclude")).expect("exclude"),
            text(&left["exclude"]),
            "{what}: info/exclude"
        );
        for (name, sql) in recorded["queries"].as_object().expect("queries") {
            assert_eq!(query(&writer, text(sql)), left[name], "{what}: {name}");
        }
    }
    git::set_environment(Vec::new());
    let _ = std::fs::remove_dir_all(&root);
}
