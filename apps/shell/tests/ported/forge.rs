//! The forge's pull requests in Rust (`rust/eo-pack-developer/src/forge`, rust/W8.md P2a), against
//! the TypeScript's (`ported-forge.json`, recorded by
//! apps/desktop/src/main/shell/ported.forge.test.ts): the `open_pull_request` and
//! `reply_on_pull_request` builtins as `builtins.run` answers them, told one story with real git in
//! a scratch repository and a scratch remote built by the recording's own commands, and with the
//! recording's stub `gh` and `glab` first on the PATH — each step's answer, the transcript's
//! lines, every call the stubs took (the CLI, its argv, its directory, the non-interactive
//! variables it was given and the body file it was handed) and what it left (the repository's and
//! the remote's branches, and the rows) held to the TypeScript's.
//!
//! The stubs answer each call with what the step scripted, so the Rust runner is held to the same
//! argv byte for byte and to what the same answers made of them, user-facing texts included.
//! Where the push is fingerprinted (EO-910) the fingerprint is of this run's checkout, so both
//! sides' are named `$FINGERPRINT` before they are compared, and each body file's temporary path
//! is named `$BODY`.

use std::rc::Rc;
use std::sync::Arc;

use eo_pack_developer::forge;
use eo_pack_developer::workspace::git;
use eo_shell::core::store::{Announce, Recorder, Store};
use eo_shell::ported::write::{Pusher, Writer};
use serde_json::{Value, json};

use super::common;

/// The scratch root, apart from the recording's and from the other replays'.
fn scratch_root() -> String {
    format!("/tmp/eo-ported-forge-r{:05}", std::process::id() % 100_000)
}

/// The core's store over a database holding `tables`, its foreign keys off as the recording's.
fn store_with(tables: &Value) -> (Rc<Store>, Arc<Writer>) {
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
    (Rc::new(store), writer)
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

fn read(path: &str) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|error| panic!("{path}: {error}"))
}

/// Every call the stub forges took during a step, as they kept it.
fn calls(state: &str) -> Value {
    let count: usize = std::fs::read_to_string(format!("{state}/count"))
        .map(|count| count.parse().expect("a count"))
        .unwrap_or(0);
    (1..=count)
        .map(|number| {
            let call = format!("{state}/calls/{number}");
            let argc: usize = read(&format!("{call}/argc")).parse().expect("argc");
            let argv: Vec<String> = (1..=argc)
                .map(|arg| read(&format!("{call}/arg.{arg}")))
                .map(|arg| {
                    // The body file's temporary path, as the recording names it.
                    if arg.ends_with("/body.md") && arg.contains("/eo-pr-") {
                        "$BODY".to_owned()
                    } else {
                        arg
                    }
                })
                .collect();
            let body = std::fs::read_to_string(format!("{call}/body")).ok();
            json!({
                "cli": read(&format!("{call}/cli")),
                "argv": argv,
                "cwd": read(&format!("{call}/cwd")),
                "env": read(&format!("{call}/env")),
                "body": body,
            })
        })
        .collect()
}

#[cfg(unix)]
#[test]
fn the_forges_pull_requests_are_the_typescripts() {
    use std::os::unix::fs::PermissionsExt;

    let root = scratch_root();
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("the scratch root");
    let recorded = common::fixture("ported-forge.json");
    let shop = format!("{root}/shop");
    let origin = format!("{root}/origin.git");
    let fingerprint = git::push_fingerprint(&shop, std::slice::from_ref(&origin));
    // What this run's answers name as the recording names it.
    let normalised = |value: &Value| -> Value {
        serde_json::from_str(
            &value
                .to_string()
                .replace(&fingerprint, "$FINGERPRINT")
                .replace(&root, "$ROOT"),
        )
        .expect("JSON")
    };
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
            if let Some(mode) = setup.get("mode") {
                let mode = u32::from_str_radix(text(mode), 8).expect("a mode");
                std::fs::set_permissions(text(path), std::fs::Permissions::from_mode(mode))
                    .expect("the mode");
            }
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
    let state = text(&recorded["forgeEnv"]["EO_STUB_FORGE"]).to_owned();
    let inherited = std::env::var("PATH").unwrap_or_default();
    forge::cli::set_environment(vec![
        (
            "PATH".to_owned(),
            format!("{}:{inherited}", text(&recorded["forgeEnv"]["PATH"])),
        ),
        ("EO_STUB_FORGE".to_owned(), state.clone()),
    ]);

    let (store, writer) = store_with(&recorded["tables"]);
    let worktree_root = text(&recorded["worktreeRoot"]).to_owned();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");

    let steps = recorded["steps"].as_array().expect("steps");
    assert!(steps.len() > 30, "{} steps", steps.len());
    for step in steps {
        let what = text(&step["what"]);
        let _ = std::fs::remove_dir_all(&state);
        std::fs::create_dir_all(format!("{state}/calls")).expect("the stub's calls");
        for (index, scripted) in step["forge"].as_array().expect("forge").iter().enumerate() {
            let directory = format!("{state}/answers/{}", index + 1);
            std::fs::create_dir_all(&directory).expect("an answer");
            for stream in ["stdout", "stderr"] {
                if let Some(said) = scripted.get(stream) {
                    std::fs::write(format!("{directory}/{stream}"), text(said)).expect("a stream");
                }
            }
            let code = scripted["code"].as_i64().unwrap_or(0);
            std::fs::write(format!("{directory}/code"), code.to_string()).expect("a code");
        }

        let call = &step["call"];
        let answer = runtime.block_on(async {
            if let Some(builtin) = call.get("builtin") {
                let mut args = builtin.clone();
                args["inputs"] = Value::Null;
                args["ensure"] = Value::Null;
                assert!(forge::builtins::answers(&args), "{what}: answered here");
                forge::builtins::run(&store, &args, None, Some(&worktree_root))
                    .await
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
            } else {
                std::fs::write(text(&call["write"]), text(&call["text"])).expect("a file");
                Value::Null
            }
        });
        let recorded_answer = normalised(&step["answer"]);
        assert_eq!(normalised(&answer), recorded_answer, "{what}: the answer");
        assert_eq!(
            normalised(&calls(&state)),
            normalised(&step["calls"]),
            "{what}: the forge's calls"
        );

        let left = &step["left"];
        if left.is_null() {
            continue;
        }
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
            assert_eq!(
                normalised(&query(&writer, text(sql))),
                normalised(&left[name]),
                "{what}: {name}"
            );
        }
    }
    git::set_environment(Vec::new());
    forge::cli::set_environment(Vec::new());
    let _ = std::fs::remove_dir_all(&root);
}
