//! The forge, watching, in Rust (`rust/eo-pack-developer/src/forge`, rust/W8.md P2b), against the
//! TypeScript's (`ported-forge-watch.json`, recorded by
//! apps/desktop/src/main/shell/ported.forgeWatch.test.ts): the `watch_pull_request` builtin as
//! `builtins.run` answers it, with the recording's stub `gh` and `glab` first on the PATH — each
//! answer, every call the stubs took (the CLI, its argv, its directory and the non-interactive
//! variables it was given) and the comments and runs it left held to the TypeScript's — then the
//! comment-plan section texts, a review's framing, the branch a pull request targets,
//! `forge:detect`, the needs check's forge lines and a project's, each as the core asks it.

use std::rc::Rc;
use std::sync::Arc;

use eo_pack_developer::answering::Nothing;
use eo_pack_developer::forge;
use eo_pack_developer::sections;
use eo_pack_developer::workspace::git;
use eo_shell::core::repo::StoreUnported;
use eo_shell::core::store::{Announce, Recorder, Store};
use eo_shell::core::unported::Deps;
use eo_shell::ported::write::{Pusher, Writer};
use serde_json::{Value, json};

use super::common;

/// The scratch root, apart from the recording's and from the other replays'.
fn scratch_root() -> String {
    format!(
        "/tmp/eo-ported-forge-watch-r{:05}",
        std::process::id() % 100_000
    )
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

/// `work` given the store's ports; nothing beyond the database is asked of the supervisor here.
fn with_deps<T>(store: &Store, work: impl FnOnce(Deps<'_>) -> T) -> T {
    let unported = StoreUnported::new(store, &Nothing);
    work(Deps::new(store, &unported))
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
                .collect();
            json!({
                "cli": read(&format!("{call}/cli")),
                "argv": argv,
                "cwd": read(&format!("{call}/cwd")),
                "env": read(&format!("{call}/env")),
            })
        })
        .collect()
}

/// A pack call as the core asks it, answered by the Rust pack.
async fn pack(store: &Rc<Store>, what: &str, kind: &str, method: &str, args: &Value) -> Value {
    let answered = match (kind, method) {
        ("context", "sections") => with_deps(store, |deps| sections::section_texts(deps, args))
            .unwrap_or_else(|| panic!("{what}: handed to Node")),
        ("context", "taskAppendix") => {
            let prepared = with_deps(store, |deps| forge::review_appendix::prepare(deps, args))
                .unwrap_or_else(|thrown| panic!("{what}: {thrown}"))
                .unwrap_or_else(|| panic!("{what}: handed to Node"));
            match prepared {
                Ok(asking) => Ok(Value::String(asking.render().await)),
                Err(nothing) => Ok(nothing),
            }
        }
        ("forge", "targetBranch") => forge::target_branch(store, args).await,
        ("forge", "needs") => forge::channels::needs(store, args).await,
        other => panic!("{what}: no such pack call {other:?}"),
    };
    answered.unwrap_or_else(|thrown| panic!("{what}: {thrown}"))
}

#[cfg(unix)]
#[test]
fn the_forge_watching_is_the_typescripts() {
    use std::os::unix::fs::PermissionsExt;

    let root = scratch_root();
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("the scratch root");
    let recorded = common::fixture("ported-forge-watch.json");
    let normalised = |value: &Value| -> Value {
        serde_json::from_str(&value.to_string().replace(&root, "$ROOT")).expect("JSON")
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
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");

    let steps = recorded["steps"].as_array().expect("steps");
    assert!(steps.len() > 50, "{} steps", steps.len());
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
            if let Some(args) = call.get("builtin") {
                assert!(forge::builtins::answers(args), "{what}: answered here");
                forge::builtins::run(&store, args, None, None)
                    .await
                    .unwrap_or_else(|error| panic!("{what}: {error}"))
            } else if let Some(asked) = call.get("pack") {
                pack(
                    &store,
                    what,
                    text(&asked["kind"]),
                    text(&asked["method"]),
                    &asked["args"],
                )
                .await
            } else if let Some(asked) = call.get("detect") {
                forge::channels::detect(&store, text(&asked["repositoryId"]))
                    .await
                    .unwrap_or_else(|thrown| panic!("{what}: {thrown}"))
            } else if let Some(asked) = call.get("line") {
                forge::channels::forge_line(
                    text(&asked["repositoryId"]),
                    text(&asked["name"]),
                    &asked["found"],
                )
            } else {
                writer
                    .read(|connection| connection.execute_batch(text(&call["sql"])))
                    .expect("the statement");
                Value::Null
            }
        });
        assert_eq!(
            normalised(&answer),
            normalised(&step["answer"]),
            "{what}: the answer"
        );
        assert_eq!(
            normalised(&calls(&state)),
            normalised(&step["calls"]),
            "{what}: the forge's calls"
        );

        let left = &step["left"];
        if left.is_null() {
            continue;
        }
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
