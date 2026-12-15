//! Registering EO with a person's own MCP clients (rust/eo-core/src/core/mcp/clients.rs, W8 LF-1)
//! against `mcpHost/clients.ts` and `ipc/mcpCommands.ts`, recorded by
//! `apps/desktop/src/main/shell/ported.mcpClients.test.ts`:
//!
//! - every platform's path rules (Linux, macOS, Windows with and without `APPDATA`, and one Node
//!   names otherwise), and what each client's "do it by hand" says;
//! - each detection and registration with the same scripted runner, in a scratch home seeded
//!   with the same files: the answer, every call EO made in order, and the files after, byte for
//!   byte (Windows' Claude Desktop is the path rules' alone, as the recording says);
//! - the two channels' answers, with what the MCP host recorded of the clients' calls;
//! - the runner against the same stub CLIs (Unix only: they are shell scripts);
//! - `mcp:registerWith`'s request in zod's words.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use eo_shell::core::mcp::clients::{
    self, ClientContext, DiskFiles, Files, Registration, RunResult, Runner,
};
use eo_shell::core::supervisor::seams::LocalFuture;
use serde_json::{Map, Value, json};

use super::common;

/// The recording's scripted runner: the longest key the invocation is or starts with; nothing
/// scripted is a CLI that is not there.
struct Scripted {
    script: Map<String, Value>,
    calls: Rc<RefCell<Vec<Value>>>,
}

impl Runner for Scripted {
    fn run(&self, cli: &str, args: &[String]) -> LocalFuture<RunResult> {
        self.calls
            .borrow_mut()
            .push(json!({ "cli": cli, "args": args }));
        let invocation = std::iter::once(cli)
            .chain(args.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join(" ");
        let key = self
            .script
            .keys()
            .filter(|key| invocation == **key || invocation.starts_with(&format!("{key} ")))
            .max_by_key(|key| key.len());
        let answer = match key.map(|key| &self.script[key]) {
            Some(reply) => RunResult {
                ok: reply["ok"].as_bool().expect("ok"),
                stdout: reply["stdout"].as_str().expect("stdout").to_owned(),
                error: reply["error"].as_str().expect("error").to_owned(),
                not_found: reply["notFound"].as_bool().expect("notFound"),
            },
            None => RunResult {
                ok: false,
                stdout: String::new(),
                error: "spawn ENOENT".to_owned(),
                not_found: true,
            },
        };
        Box::pin(std::future::ready(answer))
    }
}

/// Windows' files, which are not on this machine.
struct Elsewhere;

impl Files for Elsewhere {
    fn exists(&self, _: &str) -> bool {
        false
    }
    fn read(&self, _: &str) -> Option<String> {
        None
    }
    fn write(&self, _: &str, _: &str, _: &str) -> Result<(), String> {
        Err("not on this machine".to_owned())
    }
}

fn scratch(name: &str) -> std::path::PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "eo-ported-mcp-clients-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a scratch directory");
    dir
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).expect("a mode");
}

#[cfg(not(unix))]
fn set_mode(_: &Path, _: u32) {}

fn seed(home: &Path, files: &Value) {
    for (relative, entry) in files.as_object().expect("the files before") {
        let path = home.join(relative);
        if entry["directory"] == true {
            std::fs::create_dir_all(&path).expect("a folder");
            continue;
        }
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("its folder");
        std::fs::write(&path, entry["text"].as_str().expect("text")).expect("a file");
        set_mode(
            &path,
            u32::try_from(entry["mode"].as_u64().expect("a mode")).expect("a mode"),
        );
    }
}

#[cfg(unix)]
fn mode_of(metadata: &std::fs::Metadata) -> Value {
    use std::os::unix::fs::PermissionsExt;
    json!(metadata.permissions().mode() & 0o777)
}

#[cfg(not(unix))]
fn mode_of(_: &std::fs::Metadata) -> Value {
    Value::Null
}

/// Every file and folder under `root`, by POSIX path, in name order.
fn tree(root: &Path, prefix: &str, out: &mut Map<String, Value>) {
    let mut names: Vec<String> = std::fs::read_dir(root.join(prefix))
        .expect("a folder")
        .map(|entry| {
            entry
                .expect("an entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    for name in names {
        let relative = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        let metadata = std::fs::symlink_metadata(root.join(&relative)).expect("its metadata");
        if metadata.is_dir() {
            out.insert(relative.clone(), json!({ "directory": true }));
            tree(root, &relative, out);
        } else {
            let text = std::fs::read_to_string(root.join(&relative)).expect("its text");
            out.insert(
                relative,
                json!({ "text": text, "mode": mode_of(&metadata) }),
            );
        }
    }
}

fn scrub(value: &Value, path: &str, label: &str) -> Value {
    match value {
        Value::String(text) if !path.is_empty() => Value::String(text.replace(path, label)),
        Value::Array(items) => {
            Value::Array(items.iter().map(|item| scrub(item, path, label)).collect())
        }
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(key, item)| (key.clone(), scrub(item, path, label)))
                .collect(),
        ),
        other => other.clone(),
    }
}

fn registration(value: &Value) -> Option<Registration> {
    value.as_object().map(|fields| Registration {
        url: fields["url"].as_str().expect("a url").to_owned(),
        token: fields["token"].as_str().expect("a token").to_owned(),
    })
}

#[test]
fn every_platform_puts_claude_desktop_where_the_typescript_says() {
    let recorded = common::fixture("ported-mcp-clients.json");
    let rules = recorded["pathRules"].as_array().expect("the path rules");
    assert!(rules.len() > 20, "every platform's rules are recorded");
    let given = [
        Some(Registration {
            url: "http://127.0.0.1:4319/mcp".to_owned(),
            token: "tok-123".to_owned(),
        }),
        Some(Registration {
            url: "http://[::1]:1/mcp".to_owned(),
            token: "a b'c\n".to_owned(),
        }),
        None,
    ];
    let mut wrong = Vec::new();
    for rule in rules {
        let platform = rule["platform"].as_str().expect("a platform");
        let home = rule["home"].as_str().expect("a home");
        let app_data = rule["appData"].as_str();
        let config = clients::claude_desktop_config(home, platform, app_data);
        if config != rule["config"] {
            wrong.push(format!(
                "{platform} {home:?} {app_data:?}: {config:?}, not {}",
                rule["config"]
            ));
        }
        for id in clients::CLIENT_IDS {
            for (index, registration) in given.iter().enumerate() {
                let manual =
                    clients::manual_for(id, registration.as_ref(), home, platform, app_data);
                if manual != rule["manual"][id][index] {
                    wrong.push(format!(
                        "{platform} {home:?} {app_data:?} {id} #{index}: {manual}, not {}",
                        rule["manual"][id][index]
                    ));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn each_client_is_found_and_registered_as_the_typescript_does() {
    let recorded = common::fixture("ported-mcp-clients.json");
    let cases = recorded["cases"].as_array().expect("the cases");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");
    let mut wrong = Vec::new();
    for case in cases {
        let what = case["what"].as_str().expect("what");
        let platform = case["platform"].as_str().expect("a platform");
        let kind = case["kind"].as_str().expect("a kind");
        let windows = platform == "win32";
        let root = scratch(kind);
        let home = if windows {
            "C:\\Users\\eo".to_owned()
        } else {
            root.to_string_lossy().into_owned()
        };
        if !windows {
            seed(&root, &case["before"]);
        }
        let calls = Rc::new(RefCell::new(Vec::new()));
        let context = ClientContext {
            run: Rc::new(Scripted {
                script: case["script"].as_object().expect("a script").clone(),
                calls: Rc::clone(&calls),
            }),
            files: if windows {
                Rc::new(Elsewhere)
            } else {
                Rc::new(DiskFiles)
            },
            home: home.clone(),
            platform: platform.to_owned(),
            app_data: None,
        };
        let given = registration(&case["registration"]);
        let id = case["id"].as_str().unwrap_or_default();
        let result = runtime.block_on(async {
            match kind {
                "detect" => {
                    let found = clients::detect_clients(&context, given.as_ref()).await;
                    Value::Array(
                        found
                            .into_iter()
                            .filter(|client| !windows || client["id"] != "claude-desktop")
                            .collect(),
                    )
                }
                "register" => {
                    clients::register_with(&context, id, given.as_ref().expect("a registration"))
                        .await
                }
                "detectChannel" => {
                    clients::detect_answer(&context, given.as_ref(), case.get("aliasUse")).await
                }
                "registerChannel" => clients::register_answer(&context, id, given.as_ref()).await,
                other => panic!("no kind {other}"),
            }
        });
        let mut after = Map::new();
        if !windows {
            tree(&root, "", &mut after);
        }
        let _ = std::fs::remove_dir_all(&root);
        let scrubbed = |value: &Value| {
            if windows {
                value.clone()
            } else {
                scrub(value, &home, "<home>")
            }
        };
        let calls = Value::Array(calls.borrow().clone());
        for (part, ours, theirs) in [
            ("result", scrubbed(&result), &case["result"]),
            ("calls", scrubbed(&calls), &case["calls"]),
            (
                "files after",
                scrubbed(&Value::Object(after)),
                &case["after"],
            ),
        ] {
            if ours != *theirs {
                wrong.push(format!(
                    "{platform} {what}: {part}\n  ours:   {ours}\n  theirs: {theirs}"
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn the_request_is_refused_in_zods_words() {
    let recorded = common::fixture("ported-mcp-clients.json");
    for request in recorded["requests"].as_array().expect("the requests") {
        let checked = clients::check_register_with(request.get("payload"));
        match (checked, request.get("data")) {
            (Ok(data), Some(expected)) => assert_eq!(&data, expected, "{request}"),
            (Err(issues), None) => assert_eq!(json!(issues), request["issues"], "{request}"),
            (answer, _) => panic!("{request}: {answer:?}"),
        }
    }
}

#[cfg(unix)]
#[test]
fn the_runner_reads_a_cli_as_exec_file_does() {
    let recorded = common::fixture("ported-mcp-clients.json");
    let bin = scratch("bin");
    let path = bin.to_string_lossy().into_owned();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");
    let mut wrong = Vec::new();
    for entry in recorded["runner"].as_array().expect("the runner's cases") {
        let stub = entry["stub"].as_str().expect("a stub");
        let file = bin.join(stub);
        match entry["body"].as_str() {
            Some(body) => {
                std::fs::write(&file, body).expect("a stub");
                set_mode(&file, 0o755);
            }
            None if stub == "not-executable" => {
                std::fs::write(&file, "#!/bin/sh\n").expect("a stub");
                set_mode(&file, 0o644);
            }
            None => {}
        }
        let args: Vec<String> = entry["args"]
            .as_array()
            .expect("args")
            .iter()
            .map(|arg| arg.as_str().expect("an arg").to_owned())
            .collect();
        let result = runtime.block_on(clients::run_cli(
            &file.to_string_lossy(),
            &args,
            "/usr/bin:/bin",
            10_000,
        ));
        let ours = scrub(
            &json!({
                "ok": result.ok,
                "stdout": result.stdout,
                "error": result.error,
                "notFound": result.not_found,
            }),
            &path,
            "<bin>",
        );
        if ours != entry["result"] {
            wrong.push(format!("{stub}: {ours}, not {}", entry["result"]));
        }
    }
    let _ = std::fs::remove_dir_all(&bin);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
