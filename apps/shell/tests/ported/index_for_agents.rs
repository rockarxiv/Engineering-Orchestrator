//! The repository index as agents are given it, in Rust (`rust/eo-pack-developer/src/
//! repository_intelligence`, rust/W8.md P3b), against the TypeScript's
//! (`ported-index-for-agents.json`, recorded by
//! apps/desktop/src/main/shell/ported.indexForAgents.test.ts): one story told on a machine whose
//! cache holds an indexer — the index step, what a dispatch lends an agent of an index (the query
//! server wrapped in EO's supervisor, its argv and environment byte for byte, or the sentence
//! saying why there is none), the repair a dispatch makes before it explains, the sync where work
//! changes hands, the broad-search nudge in each backend's own spelling, and a person's press on
//! an index before its claim and once it is held — each step's answer and what it left held to
//! the TypeScript's: the rows, the runs' working directories, which checkouts hold an index, and
//! the repository's own hooks directory.
//!
//! The indexer is the recording's (`apps/desktop/src/main/testing/fakeCodeWiki.mjs`), planted
//! where EO caches the real one and run by Node: nothing is downloaded and no real indexer runs.
//! Git is real.

use std::rc::Rc;
use std::sync::Arc;

use eo_pack_developer::answering::{require_agent, require_item};
use eo_pack_developer::repository_intelligence::{IndexStep, delivery, doors, index_step, nudge};
use eo_pack_developer::workspace::{dispatch_workspace, git};
use eo_shell::core::store::{Announce, Recorder, Store};
use eo_shell::ported::write::{Pusher, Writer};
use serde_json::{Value, json};

use super::common;

/// The scratch root: `/tmp/eo-ported-agents-` and six characters, as the recording's `mkdtemp`
/// makes it.
fn scratch_root() -> String {
    format!("/tmp/eo-ported-agents-r{:05}", std::process::id() % 100_000)
}

/// The Node the supervisor's script is run by, where the recording said `$NODE`.
const NODE: &str = "/opt/eo/node/bin/node";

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

/// `git <args>` in `cwd` under `env`.
fn git_in(cwd: &str, args: &[&str], env: &[(String, String)]) {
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

/// Each index's row id beside the name the recording knows it by (`$INDEX:<item key>`): the
/// rows are made by whichever side runs the story, so their ids are each side's own.
fn index_names(writer: &Writer) -> Vec<(String, String)> {
    query(
        writer,
        "SELECT i.key AS key, r.id AS id FROM repository_indexes r JOIN items i ON i.id = r.item_id",
    )
    .as_array()
    .expect("rows")
    .iter()
    .map(|row| (format!("$INDEX:{}", text(&row["key"])), text(&row["id"]).to_owned()))
    .collect()
}

/// `value` with each index's name where its id was (`named`), or its id where its name was.
fn renamed(value: &Value, names: &[(String, String)], named: bool) -> Value {
    let mut written = value.to_string();
    for (name, id) in names {
        written = if named {
            written.replace(id, name)
        } else {
            written.replace(name, id)
        };
    }
    serde_json::from_str(&written).expect("JSON")
}

/// The recording's indexer as the cached binary: a wrapper that has Node run it.
fn plant_indexer(cached: &str) {
    let fake = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../desktop/src/main/testing/fakeCodeWiki.mjs"
    );
    let cached = std::path::Path::new(cached);
    std::fs::create_dir_all(cached.parent().expect("a directory")).expect("the cache");
    std::fs::write(cached, format!("#!/bin/sh\nexec node \"{fake}\" \"$@\"\n")).expect("a binary");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(cached, std::fs::Permissions::from_mode(0o755))
            .expect("executable");
    }
}

/// The repository's own hooks: what is there besides git's samples.
fn hooks(shop: &str) -> Value {
    let mut names: Vec<String> = std::fs::read_dir(format!("{shop}/.git/hooks"))
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .filter(|name| !name.ends_with(".sample"))
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    json!(names)
}

#[test]
fn the_index_agents_are_given_is_the_typescripts() {
    let root = scratch_root();
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("the scratch root");
    let recorded = common::fixture("ported-index-for-agents.json");
    // Every `$ROOT` the recording names is this run's root, and every `$NODE` this replay's.
    let recorded: Value = serde_json::from_str(
        &recorded
            .to_string()
            .replace("$ROOT", &root)
            .replace("$NODE", NODE),
    )
    .expect("JSON");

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
    git::set_environment(story_env);
    plant_indexer(text(&recorded["cachedBinary"]));

    let (store, writer) = store_with(&recorded["tables"]);
    let worktree_root = text(&recorded["worktreeRoot"]).to_owned();
    let intelligence = std::path::PathBuf::from(text(&recorded["intelligenceRoot"]));
    let shop = format!("{root}/shop");
    let supervise = delivery::Supervise {
        exec_path: NODE.to_owned(),
        script: text(&recorded["supervisor"]).to_owned(),
        binary: None,
    };
    let now = || 1_750_000_000_000;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");
    let item_of = |id: &Value| {
        store
            .read(|connection| Ok(require_item(connection, id)))
            .expect("a read")
            .expect("the item")
    };
    let agent_name = |id: &Value| {
        let agent = store
            .read(|connection| Ok(require_agent(connection, id)))
            .expect("a read")
            .expect("the agent");
        text(&agent["name"]).to_owned()
    };

    let steps = recorded["steps"].as_array().expect("steps");
    assert!(steps.len() > 85, "{} steps", steps.len());
    let mut lent = 0;
    let mut nudged = 0;
    let mut pressed = 0;
    for step in steps {
        let what = text(&step["what"]);
        let call = &step["call"];
        let args = &renamed(&call["args"], &index_names(&writer), false);
        let answer = match call.get("pack").map(text) {
            Some("builtins.run") => {
                let item = item_of(&args["itemId"]);
                let asked = IndexStep {
                    root: &intelligence,
                    worktree_root: Some(&worktree_root),
                    signal: None,
                    now: &now,
                };
                runtime
                    .block_on(index_step(&store, &asked, args, &item))
                    .unwrap_or_else(|thrown| panic!("{what}: {}", thrown.0))
                    .unwrap_or_else(|| panic!("{what}: handed to Node"))
            }
            Some("kinds.lend") => {
                let item = item_of(&args["itemId"]);
                let name = agent_name(&args["agentId"]);
                let answer = runtime
                    .block_on(
                        delivery::Delivery {
                            store: &store,
                            root: &intelligence,
                            supervise: Some(&supervise),
                            signal: None,
                            now: &now,
                        }
                        .lend(&delivery::Turn {
                            item: &item,
                            agent_name: &name,
                            worktree_path: text(&args["workspace"]["cwd"]),
                        }),
                    )
                    .unwrap_or_else(|thrown| panic!("{what}: {}", thrown.0));
                lent += answer["mcpServers"].as_array().map_or(0, Vec::len);
                answer
            }
            Some("kinds.syncIndex") => {
                let item = item_of(&args["itemId"]);
                let name = agent_name(&args["agentId"]);
                runtime
                    .block_on(
                        delivery::Delivery {
                            store: &store,
                            root: &intelligence,
                            supervise: None,
                            signal: None,
                            now: &now,
                        }
                        .sync_index(&delivery::Turn {
                            item: &item,
                            agent_name: &name,
                            worktree_path: text(&args["cwd"]),
                        }),
                    )
                    .unwrap_or_else(|thrown| panic!("{what}: {}", thrown.0))
            }
            Some("kinds.prepare") => {
                let item = item_of(&args["itemId"]);
                runtime
                    .block_on(dispatch_workspace::prepare(
                        &store,
                        Some(&worktree_root),
                        &item,
                        text(&args["action"]),
                        None,
                    ))
                    .unwrap_or_else(|thrown| panic!("{what}: {thrown}"))
            }
            Some("search.nudge") => {
                let answer = runtime
                    .block_on(nudge::search_nudge(nudge::bound(&args["server"]), args))
                    .unwrap_or_else(|thrown| panic!("{what}: {thrown}"));
                nudged += usize::from(!answer.is_null());
                answer
            }
            Some("repositoryIndex.prepare") => {
                match doors::prepare(
                    &store,
                    &intelligence,
                    Some(&worktree_root),
                    text(&args["id"]),
                )
                .unwrap_or_else(|thrown| panic!("{what}: {}", thrown.0))
                {
                    doors::Prepared::Answer(answer) => answer,
                    doors::Prepared::Node => panic!("{what}: handed to Node"),
                    doors::Prepared::Fetch(_) => panic!("{what}: fetched"),
                }
            }
            Some("repositoryIndex.finish") => {
                let id = text(&args["id"]);
                let finished = match doors::finish(id, args["refused"].as_str()) {
                    doors::Finished::Answer(answer) => answer,
                    doors::Finished::Node => panic!("{what}: handed to Node"),
                    doors::Finished::Held(held) => {
                        pressed += 1;
                        runtime.block_on(doors::work(
                            &store,
                            Some(&worktree_root),
                            held,
                            id,
                            text(&args["verb"]),
                        ))
                    }
                };
                finished.unwrap_or_else(|thrown| json!({ "thrown": thrown }))
            }
            Some(other) => panic!("{what}: the replay has no {other}"),
            None => {
                if let Some(path) = call.get("write") {
                    std::fs::write(text(path), text(&call["text"])).expect("a file");
                } else if let Some(path) = call.get("remove") {
                    let path = std::path::Path::new(text(path));
                    if path.is_dir() {
                        std::fs::remove_dir_all(path).expect("removed");
                    } else {
                        std::fs::remove_file(path).expect("removed");
                    }
                } else if let Some(path) = call.get("mkdir") {
                    std::fs::create_dir_all(text(path)).expect("a directory");
                } else {
                    writer
                        .read(|connection| connection.execute_batch(text(&call["sql"])))
                        .expect("the statement");
                }
                Value::Null
            }
        };
        let answer = renamed(&answer, &index_names(&writer), true);
        assert_eq!(answer, step["answer"], "{what}: the answer");

        let left = &step["left"];
        for (name, sql) in recorded["queries"].as_object().expect("queries") {
            assert_eq!(query(&writer, text(sql)), left[name], "{what}: {name}");
        }
        let indexed: Vec<&str> = recorded["checkouts"]
            .as_array()
            .expect("checkouts")
            .iter()
            .map(text)
            .filter(|key| {
                std::path::Path::new(&format!("{worktree_root}/{key}/.codewiki/codewiki.db"))
                    .exists()
            })
            .collect();
        assert_eq!(
            json!(indexed),
            left["indexed"],
            "{what}: the checkouts indexed"
        );
        assert_eq!(
            hooks(&shop),
            left["hooks"],
            "{what}: the repository's hooks"
        );
    }
    // The story is not one of refusals only: servers were lent, nudges given and presses worked.
    assert!(lent >= 7, "{lent} servers lent");
    assert!(nudged >= 10, "{nudged} nudges given");
    assert!(pressed >= 8, "{pressed} presses worked here");
    git::set_environment(Vec::new());
    let _ = std::fs::remove_dir_all(&root);
}

/// The launch an adapter makes of a lent server is the supervisor binary's wherever one was
/// chosen (`agentMcpLaunch`), never Node told to be Node: the wrapper's shape is what lets the
/// provider host recognise it — the command is the Node the host was told of, and the first
/// argument is the supervisor's script.
#[test]
fn a_lent_server_is_in_the_shape_the_adapters_swap_for_the_supervisor_binary() {
    let supervise = delivery::Supervise {
        exec_path: NODE.to_owned(),
        script: "/app/mcp/superviseStdioServer.mjs".to_owned(),
        binary: None,
    };
    let server = json!({
        "name": "repo",
        "command": "/cache/indexer",
        "args": ["serve", "--mcp", "--path", "/work/shop", "--no-watch"],
        "env": {},
        "knows": true,
    });
    let wrapped = delivery::supervised(server, Some(&supervise));
    assert_eq!(wrapped["command"], NODE);
    assert_eq!(wrapped["args"][0], supervise.script);
    assert_eq!(
        wrapped["args"]
            .as_array()
            .map(|args| args.iter().skip(1).cloned().collect::<Vec<_>>()),
        Some(vec![
            json!("/cache/indexer"),
            json!("serve"),
            json!("--mcp"),
            json!("--path"),
            json!("/work/shop"),
            json!("--no-watch"),
        ])
    );
}
